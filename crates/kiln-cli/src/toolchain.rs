//! Finding clang, lld and QEMU, and using them to build and run a program on an emulated
//! Cortex-M0 (QEMU's `microbit` machine).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RUNTIME_C: &str = include_str!("../../../runtime/qemu_m0/runtime.c");
const LINK_LD: &str = include_str!("../../../runtime/qemu_m0/link.ld");

/// The flags every generated and runtime C file is compiled with (developer guide, "The generated C").
pub const CFLAGS: &[&str] = &[
    "--target=thumbv6m-none-eabi",
    "-mcpu=cortex-m0plus",
    "-mthumb",
    "-ffreestanding",
    "-fno-builtin",
    "-nostdlib",
    "-ffunction-sections",
    "-Os",
    "-std=c11",
    "-Wall",
    "-Wextra",
    "-Wconversion",
    "-Werror",
];

pub struct Tools {
    pub clang: PathBuf,
    pub lld: PathBuf,
    pub qemu: Option<PathBuf>,
}

/// Looks `name` up in `$PATH`, then in the given extra folders (Homebrew keeps LLVM off `$PATH`).
fn find(name: &str, env: &str, extra: &[&str]) -> Option<PathBuf> {
    if let Ok(p) = std::env::var(env) {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path).chain(extra.iter().map(PathBuf::from)) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Finds the build tools. QEMU is only needed to run, so its absence is not an error here.
pub fn find_tools() -> Result<Tools, Vec<String>> {
    let clang = find(
        "clang",
        "KILN_CLANG",
        &[
            "/opt/homebrew/opt/llvm/bin",
            "/usr/local/opt/llvm/bin",
            "/usr/lib/llvm-18/bin",
        ],
    );
    let lld = find(
        "ld.lld",
        "KILN_LLD",
        &[
            "/opt/homebrew/opt/lld/bin",
            "/opt/homebrew/opt/llvm/bin",
            "/usr/local/opt/lld/bin",
            "/usr/lib/llvm-18/bin",
        ],
    );
    let qemu = find(
        "qemu-system-arm",
        "KILN_QEMU",
        &["/opt/homebrew/bin", "/usr/local/bin"],
    );
    let mut missing = Vec::new();
    if clang.is_none() {
        missing.push(
            "clang (version 17 or newer): `brew install llvm` or `apt install clang`".to_string(),
        );
    }
    if lld.is_none() {
        missing.push("lld: `brew install lld` or `apt install lld`".to_string());
    }
    match (clang, lld) {
        (Some(clang), Some(lld)) => Ok(Tools { clang, lld, qemu }),
        _ => Err(missing),
    }
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd
        .output()
        .map_err(|e| format!("cannot run {what}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{what} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// Compiles `c_source` and the runtime and links them into `dir/name.elf`.
pub fn build_elf(tools: &Tools, c_source: &str, dir: &Path, name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let write = |file: &str, text: &str| -> Result<PathBuf, String> {
        let p = dir.join(file);
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Ok(p)
    };
    let prog_c = write(&format!("{name}.c"), c_source)?;
    let rt_c = write("runtime.c", RUNTIME_C)?;
    let ld = write("link.ld", LINK_LD)?;
    let prog_o = dir.join(format!("{name}.o"));
    let rt_o = dir.join("runtime.o");
    run(
        Command::new(&tools.clang)
            .args(CFLAGS)
            .arg("-c")
            .arg(&prog_c)
            .arg("-o")
            .arg(&prog_o),
        "clang (the generated C; this is a compiler bug)",
    )?;
    run(
        Command::new(&tools.clang)
            .args(CFLAGS)
            .arg("-c")
            .arg(&rt_c)
            .arg("-o")
            .arg(&rt_o),
        "clang (the runtime)",
    )?;
    let elf = dir.join(format!("{name}.elf"));
    run(
        Command::new(&tools.lld)
            .arg("-T")
            .arg(&ld)
            .arg("--gc-sections")
            .arg(&rt_o)
            .arg(&prog_o)
            .arg("-o")
            .arg(&elf),
        "lld",
    )?;
    Ok(elf)
}

/// What an emulated run produced.
pub struct RunResult {
    pub stdout: String,
    /// The program's exit status; `None` if it was killed for running too long.
    pub code: Option<i32>,
}

/// Runs an ELF in QEMU with semihosting, giving it `timeout` to finish.
pub fn run_qemu(tools: &Tools, elf: &Path, timeout: Duration) -> Result<RunResult, String> {
    let Some(qemu) = &tools.qemu else {
        return Err("qemu-system-arm is not installed: `brew install qemu` or `apt install qemu-system-arm`".into());
    };
    let mut child = Command::new(qemu)
        .args([
            "-machine",
            "microbit",
            "-display",
            "none",
            "-serial",
            "none",
            // Semihosting output goes to stderr unless it is given a channel of its own.
            "-chardev",
            "stdio,id=kiln,signal=off",
            "-semihosting-config",
            "enable=on,chardev=kiln",
            "-kernel",
        ])
        .arg(elf)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start qemu: {e}"))?;
    // Read output on a thread so a chatty program cannot fill the pipe and stall.
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(out) = stdout.as_mut() {
            let _ = std::io::Read::read_to_end(out, &mut text);
        }
        text
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(format!("cannot wait for qemu: {e}")),
        }
    };
    let text = reader.join().unwrap_or_default();
    Ok(RunResult {
        stdout: String::from_utf8_lossy(&text).replace("\r\n", "\n"),
        code: status.and_then(|s| s.code()),
    })
}
