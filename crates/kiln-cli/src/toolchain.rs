//! Finding clang, lld and QEMU, and using them to build and run a program on an emulated
//! Cortex-M0 (QEMU's `microbit` machine).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RUNTIME_C: &str = include_str!("../../../runtime/qemu_m0/runtime.c");
const SUPPORT_C: &str = include_str!("../../../runtime/common/support.c");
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

/// What a project adds to the build: C sources and what C code (and `import c`) sees.
#[derive(Clone, Debug, Default)]
pub struct CBuild {
    /// Folders for `#include "…"`: the importing file's folder and the project's `[c] include`.
    pub includes: Vec<PathBuf>,
    /// C files compiled and linked with the program.
    pub sources: Vec<PathBuf>,
    pub defines: Vec<(String, Option<String>)>,
    /// The selected board's names for pins (`LED` is 25); `None` if the project has no board.
    pub board: Option<std::collections::BTreeMap<String, u8>>,
}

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

/// Finds `probe-rs`, the tool that flashes a board and streams its log (ADR 0013).
pub fn find_probe_rs() -> Option<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let cargo_bin = format!("{home}/.cargo/bin");
    find(
        "probe-rs",
        "KILN_PROBE_RS",
        &[&cargo_bin, "/opt/homebrew/bin", "/usr/local/bin"],
    )
}

/// Finds clang alone, which is all the host tests need.
pub fn find_clang() -> Option<PathBuf> {
    find(
        "clang",
        "KILN_CLANG",
        &[
            "/opt/homebrew/opt/llvm/bin",
            "/usr/local/opt/llvm/bin",
            "/usr/lib/llvm-18/bin",
        ],
    )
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

pub(crate) fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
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

/// Where clang keeps its own headers (`stdint.h`), which libclang needs when it reads a header.
pub fn resource_dir(tools: &Tools) -> Option<String> {
    let out = Command::new(&tools.clang)
        .arg("-print-resource-dir")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn define_args(defines: &[(String, Option<String>)]) -> Vec<String> {
    defines
        .iter()
        .map(|(n, v)| match v {
            Some(v) => format!("-D{n}={v}"),
            None => format!("-D{n}"),
        })
        .collect()
}

/// Compiles the project's own C files. They are someone else's code, so they get the target
/// flags but not `-Werror` or `-Wconversion`. Objects go in `dir`, never next to the source.
pub(crate) fn compile_vendor(
    tools: &Tools,
    cb: &CBuild,
    dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut objs = Vec::new();
    for (i, src) in cb.sources.iter().enumerate() {
        let stem = src
            .file_stem()
            .map_or_else(|| "src".to_string(), |s| s.to_string_lossy().into_owned());
        let o = dir.join(format!("c{i}_{stem}.o"));
        run(
            Command::new(&tools.clang)
                .args([
                    "--target=thumbv6m-none-eabi",
                    "-mcpu=cortex-m0plus",
                    "-mthumb",
                    "-ffreestanding",
                    "-ffunction-sections",
                    "-fdata-sections",
                    "-Os",
                    "-std=gnu11",
                ])
                .args(cb.includes.iter().map(|d| format!("-I{}", d.display())))
                .args(define_args(&cb.defines))
                .arg("-c")
                .arg(src)
                .arg("-o")
                .arg(&o),
            &format!("clang ({})", src.display()),
        )?;
        objs.push(o);
    }
    Ok(objs)
}

/// Writes `text` to `dir/file`.
pub(crate) fn write_file(dir: &Path, file: &str, text: &str) -> Result<PathBuf, String> {
    let p = dir.join(file);
    std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    Ok(p)
}

/// Compiles one C file of the program or runtime with the standard flags, returning the object.
pub(crate) fn compile_c(
    tools: &Tools,
    c: &Path,
    what: &str,
    cb: &CBuild,
) -> Result<PathBuf, String> {
    let o = c.with_extension("o");
    run(
        Command::new(&tools.clang)
            .args(CFLAGS)
            .args(cb.includes.iter().map(|d| format!("-I{}", d.display())))
            .args(define_args(&cb.defines))
            .arg("-c")
            .arg(c)
            .arg("-o")
            .arg(&o),
        what,
    )?;
    Ok(o)
}

/// Compiles `c_source` and the runtime and links them into `dir/name.elf`.
pub fn build_elf(tools: &Tools, c_source: &str, dir: &Path, name: &str) -> Result<PathBuf, String> {
    build_elf_with(tools, c_source, dir, name, &CBuild::default())
}

/// Like [`build_elf`], with folders for the program's `#include "…"` lines (the folders of the
/// `.kn` files that import C headers).
pub fn build_elf_with(
    tools: &Tools,
    c_source: &str,
    dir: &Path,
    name: &str,
    cb: &CBuild,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let prog_c = write_file(dir, &format!("{name}.c"), c_source)?;
    let rt_c = write_file(dir, "runtime.c", RUNTIME_C)?;
    let support_c = write_file(dir, "support.c", SUPPORT_C)?;
    let ld = write_file(dir, "link.ld", LINK_LD)?;
    let prog_o = compile_c(
        tools,
        &prog_c,
        "clang (the generated C; this is a compiler bug)",
        cb,
    )?;
    let none = CBuild::default();
    let rt_o = compile_c(tools, &rt_c, "clang (the runtime)", &none)?;
    let support_o = compile_c(tools, &support_c, "clang (the runtime support)", &none)?;
    let vendor = compile_vendor(tools, cb, dir)?;
    let elf = dir.join(format!("{name}.elf"));
    run(
        Command::new(&tools.lld)
            .arg("-T")
            .arg(&ld)
            .arg("--gc-sections")
            .arg(&rt_o)
            .arg(&support_o)
            .arg(&prog_o)
            .args(&vendor)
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
