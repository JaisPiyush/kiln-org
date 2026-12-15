//! Reading the board's log from the debug probe's USB serial port (ADR 0026).
//!
//! The Pico debugprobe forwards the target's UART0 as a serial device. The `serialport` crate is
//! MPL-2.0, which the project does not allow, so the device file is opened directly and the baud
//! rate is set with termios. Windows (`COMn`) needs Win32 calls and is not done.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The device a debugprobe shows up as, if one is plugged in. `KILN_SERIAL` names one directly.
pub fn find_port() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("KILN_SERIAL") {
        return Some(PathBuf::from(p));
    }
    let mut found = Vec::new();
    for (dir, prefix) in [("/dev", "cu.usbmodem"), ("/dev", "ttyACM")] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            found.extend(
                rd.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
                    .map(|e| e.path()),
            );
        }
    }
    found.sort();
    found.into_iter().next()
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    /// Opens `path` as a raw 115200 8N1 line: no echo, no translation, reads time out after a
    /// tenth of a second so the caller can look at its stop condition.
    pub fn open(path: &Path) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let fd = file.as_raw_fd();
        // SAFETY: `fd` is open for the whole block, and `t` is a plain C struct that
        // `tcgetattr` fills in before it is read.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut t) != 0 {
                return Err(format!("{} is not a serial port", path.display()));
            }
            libc::cfmakeraw(&mut t);
            t.c_cflag |= libc::CLOCAL | libc::CREAD;
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 1;
            if libc::cfsetspeed(&mut t, libc::B115200) != 0
                || libc::tcsetattr(fd, libc::TCSANOW, &t) != 0
            {
                return Err(format!("cannot set 115200 baud on {}", path.display()));
            }
        }
        Ok(file)
    }

    /// Copies what the port sends to `out` until `stop` returns true or `limit` passes.
    pub fn stream(
        mut port: File,
        out: &mut dyn Write,
        limit: Option<Duration>,
        stop: &dyn Fn() -> bool,
    ) -> std::io::Result<()> {
        let start = Instant::now();
        let mut buf = [0u8; 256];
        while !stop() && limit.is_none_or(|l| start.elapsed() < l) {
            match port.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => {
                    out.write_all(&buf[..n])?;
                    out.flush()?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
pub use imp::{open, stream};

/// Shows the board's log until interrupted. Returns what to tell the user if there is no port.
#[cfg(unix)]
pub fn monitor(wait: std::time::Duration) -> Result<(), String> {
    let start = std::time::Instant::now();
    let port = loop {
        if let Some(p) = find_port() {
            break p;
        }
        if start.elapsed() >= wait {
            return Err("no debug probe serial port found, so there is no log to show: wire GP0/GP1 to a debugprobe (see docs/hardware.md), or set KILN_SERIAL".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let file = open(&port)?;
    eprintln!("log from {} (Ctrl-C to stop)", port.display());
    stream(file, &mut std::io::stdout(), None, &|| false).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
pub fn monitor(_wait: std::time::Duration) -> Result<(), String> {
    Err("reading the board's log from a COM port is not built on Windows yet; use a serial terminal on the debugprobe's port".into())
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::os::fd::FromRawFd;
    use std::time::Duration;

    /// A pseudo-terminal pair: what the "board" writes to the master, the slave path reads.
    fn pty() -> (std::fs::File, PathBuf) {
        let (mut m, mut s) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: the out-pointers are valid, `name` is long enough for a device path, and the
        // slave descriptor is closed (the test opens the path itself).
        let master = unsafe {
            assert_eq!(
                libc::openpty(
                    &mut m,
                    &mut s,
                    name.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut()
                ),
                0
            );
            let path = std::ffi::CStr::from_ptr(name.as_ptr())
                .to_string_lossy()
                .into_owned();
            // Keep the slave open so the master's writes are buffered, not lost.
            std::mem::forget(std::fs::File::from_raw_fd(s));
            (std::fs::File::from_raw_fd(m), PathBuf::from(path))
        };
        master
    }

    #[test]
    fn the_log_arrives_through_a_serial_port() {
        let (mut board, path) = pty();
        // Opening sets the line raw, so it must come before the board writes.
        let port = open(&path).unwrap();
        board.write_all(b"hello from the pico\r\n").unwrap();
        let mut got = Vec::new();
        stream(port, &mut got, Some(Duration::from_millis(500)), &|| false).unwrap();
        assert_eq!(String::from_utf8_lossy(&got), "hello from the pico\r\n");
    }

    #[test]
    fn a_file_that_is_not_a_serial_port_is_refused() {
        let e = open(Path::new("/dev/null")).unwrap_err();
        assert!(e.contains("not a serial port"), "{e}");
    }
}
