//! The `kiln` binary. Only this crate reads files and prints to the terminal.

use kiln_cli::project::{self, Failure};
use kiln_cli::{compile_to_c, read_source, render_all, toolchain};
use kiln_diag::render;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage: kiln new <name> [--board rp2040|qemu]
                                        make a project in a new folder
       kiln build [dir]                 build the project (kiln.toml) in dir or above it
       kiln run [dir]                   build it, then flash the board or run it in QEMU
       kiln fmt [--check] [file.kn...]  format files, or every file in the project's src/
       kiln parse [--ast] <file.kn>...
       kiln check [file.kn...]          type check files, or the project when none are given
       kiln emit-c <file.kn>            print the generated C
       kiln build <file.kn> [-o out] [--emit-header]
                                        build an ELF for the emulated Cortex-M0;
                                        --emit-header writes file.h for the @export functions
       kiln build --target rp2040 <file.kn> [-o out]
                                        build out.elf and out.uf2 for a Raspberry Pi Pico
       kiln run <file.kn>               build it and run it in QEMU
       kiln test [--sim] [file.kn]      run the `@test` functions on this computer, or with --sim in QEMU
       kiln explain <E0xxx>             print the page for an error code";

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        eprintln!("this is a bug in Kiln, not in your program");
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("parse") => parse_command(&args[1..], false),
        Some("check") => parse_command(&args[1..], true),
        Some("emit-c") => emit_c_command(&args[1..]),
        Some("build") => build_command(&args[1..], false),
        Some("run") => build_command(&args[1..], true),
        Some("explain") => explain_command(&args[1..]),
        Some("new") => new_command(&args[1..]),
        Some("fmt") => fmt_command(&args[1..]),
        Some("test") => test_command(&args[1..]),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Parses each file, printing diagnostics (and with `--ast`, the tree).
fn parse_command(args: &[String], check: bool) -> ExitCode {
    let show_ast = args.iter().any(|a| a == "--ast");
    let files: Vec<&String> = args.iter().filter(|a| *a != "--ast").collect();
    if files.is_empty() && check {
        return project_command(Path::new("."), Action::Check);
    }
    if files.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut failed = false;
    for path in files {
        let file = match read_source(path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(3);
            }
        };
        let parsed = kiln_syntax::parse(&file.text);
        let mut diags = parsed.diags.clone();
        if check && diags.is_empty() {
            diags = kiln_check::check_with(
                &parsed,
                &kiln_cli::load_hardware(
                    &parsed,
                    std::path::Path::new(path)
                        .parent()
                        .unwrap_or(std::path::Path::new("")),
                    &toolchain::CBuild::default(),
                ),
            )
            .diags;
        }
        if check && diags.is_empty() {
            // Run the `comptime` code too, so `kiln check` reports what `kiln build` would.
            let checked = kiln_check::check_with(
                &parsed,
                &kiln_cli::load_hardware(
                    &parsed,
                    std::path::Path::new(path)
                        .parent()
                        .unwrap_or(std::path::Path::new("")),
                    &toolchain::CBuild::default(),
                ),
            );
            diags = kiln_comptime::evaluate(&parsed, &checked).diags;
        }
        for d in &diags {
            eprint!("{}", render(d, &file));
            eprintln!();
        }
        if !diags.is_empty() {
            failed = true;
        } else if show_ast {
            print!("{}", kiln_syntax::dump::dump(&parsed));
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn emit_c_command(args: &[String]) -> ExitCode {
    let [path] = args else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let file = match read_source(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    match compile_to_c(&file, true) {
        Ok(c) => {
            print!("{c}");
            ExitCode::SUCCESS
        }
        Err(diags) => {
            eprint!("{}", render_all(&diags, &file));
            ExitCode::from(1)
        }
    }
}

/// `kiln build` and `kiln run`.
fn build_command(args: &[String], run: bool) -> ExitCode {
    let mut path: Option<&String> = None;
    let mut out: Option<&String> = None;
    let mut target: Option<&String> = None;
    let mut emit_header = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--emit-header" {
            emit_header = true;
        } else if a == "-o" {
            out = it.next();
        } else if a == "--target" {
            target = it.next();
        } else {
            path = Some(a);
        }
    }
    // No file, or a folder: build the project.
    let action = if run { Action::Run } else { Action::Build };
    let Some(path) = path else {
        return project_command(Path::new("."), action);
    };
    if Path::new(path).is_dir() {
        return project_command(Path::new(path), action);
    }
    let file = match read_source(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let file_dir = Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let c = match kiln_cli::compile_exports(&file, &file_dir, &toolchain::CBuild::default()) {
        Ok((c, exports)) => {
            if emit_header {
                let stem = Path::new(path)
                    .file_stem()
                    .map_or_else(|| "program".into(), |s| s.to_string_lossy().into_owned());
                let dest = file_dir.join(format!("{stem}.h"));
                if let Err(e) = std::fs::write(&dest, kiln_cli::export_header(&stem, &exports)) {
                    eprintln!("cannot write {}: {e}", dest.display());
                    return ExitCode::from(3);
                }
                eprintln!("wrote {}", dest.display());
            }
            c
        }
        Err(diags) => {
            eprint!("{}", render_all(&diags, &file));
            return ExitCode::from(1);
        }
    };
    let tools = match toolchain::find_tools() {
        Ok(t) => t,
        Err(missing) => {
            eprintln!("kiln needs these tools to build, and cannot find them:");
            for m in missing {
                eprintln!("  - {m}");
            }
            return ExitCode::from(3);
        }
    };
    let rp2040 = match target.map(String::as_str) {
        None | Some("qemu") => false,
        Some("rp2040") => true,
        Some(other) => {
            eprintln!("unknown target `{other}`; the targets are `qemu` and `rp2040`");
            return ExitCode::from(2);
        }
    };
    if rp2040 && run {
        eprintln!("`kiln run` needs the emulator; an RP2040 program is flashed to a board");
        return ExitCode::from(2);
    }
    let stem = std::path::Path::new(path).file_stem().map_or_else(
        || "program".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    // `#include "…"` lines for `import c` resolve against the folder of the `.kn` file.
    let includes = toolchain::CBuild {
        includes: vec![
            std::path::Path::new(path)
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default(),
        ],
        ..toolchain::CBuild::default()
    };
    let dir = std::env::temp_dir().join(format!("kiln-{}-{stem}", std::process::id()));
    if rp2040 {
        return match kiln_cli::rp2040::build(&tools, &c, &dir, &stem, &includes) {
            Ok(b) => {
                let base = out.map_or_else(|| stem.clone(), |o| o.trim_end_matches(".elf").into());
                for (from, ext) in [(&b.elf, "elf"), (&b.uf2, "uf2")] {
                    let dest = format!("{base}.{ext}");
                    if let Err(e) = std::fs::copy(from, &dest) {
                        eprintln!("cannot write {dest}: {e}");
                        return ExitCode::from(3);
                    }
                    eprintln!("built {dest}");
                }
                let _ = std::fs::remove_dir_all(&dir);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(3)
            }
        };
    }
    let elf = match toolchain::build_elf_with(&tools, &c, &dir, &stem, &includes) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    if !run {
        let dest = out.map_or_else(|| format!("{stem}.elf"), Clone::clone);
        if let Err(e) = std::fs::copy(&elf, &dest) {
            eprintln!("cannot write {dest}: {e}");
            return ExitCode::from(3);
        }
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("built {dest}");
        return ExitCode::SUCCESS;
    }
    let result = toolchain::run_qemu(&tools, &elf, Duration::from_secs(30));
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(r) => {
            print!("{}", r.stdout);
            match r.code {
                Some(0) => ExitCode::SUCCESS,
                Some(c) => ExitCode::from(u8::try_from(c).unwrap_or(1)),
                None => {
                    eprintln!("the program did not finish within 30 seconds");
                    ExitCode::from(124)
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(3)
        }
    }
}

fn explain_command(args: &[String]) -> ExitCode {
    let [code] = args else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match kiln_cli::explain(code) {
        Some(page) => {
            print!("{page}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!(
                "no error has the code `{code}`; the codes are listed in docs/errors/README.md"
            );
            ExitCode::from(1)
        }
    }
}

/// `kiln new <name> [--board rp2040|qemu]`.
fn new_command(args: &[String]) -> ExitCode {
    let mut name: Option<&String> = None;
    let mut board = "rp2040".to_string();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--board" {
            match it.next() {
                Some(b) => board = b.clone(),
                None => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        } else {
            name = Some(a);
        }
    }
    let Some(name) = name else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match project::create(Path::new("."), name, &board) {
        Ok(root) => {
            eprintln!("created {}", root.display());
            eprintln!("next: cd {name} && kiln run");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Build,
    Run,
}

/// `kiln check`, `kiln build` and `kiln run` on the project at or above `start`.
fn project_command(start: &Path, action: Action) -> ExitCode {
    let failed = |f: Failure| -> ExitCode {
        match f {
            Failure::Usage(m) => {
                eprintln!("{m}");
                ExitCode::from(2)
            }
            Failure::Program(diags, file) => {
                eprint!("{}", render_all(&diags, &file));
                ExitCode::from(1)
            }
            Failure::Budget(m) => {
                eprintln!("error: {m}");
                ExitCode::from(1)
            }
            Failure::Env(m) => {
                eprintln!("{m}");
                ExitCode::from(3)
            }
        }
    };
    let proj = match project::find(start) {
        Ok(p) => p,
        Err(f) => return failed(f),
    };
    if action == Action::Check {
        return match project::check(&proj) {
            Ok(()) => ExitCode::SUCCESS,
            Err(f) => failed(f),
        };
    }
    let tools = match toolchain::find_tools() {
        Ok(t) => t,
        Err(missing) => {
            eprintln!("kiln needs these tools to build, and cannot find them:");
            for m in missing {
                eprintln!("  - {m}");
            }
            return ExitCode::from(3);
        }
    };
    let built = match project::build(&proj, &tools) {
        Ok(b) => b,
        Err(f) => return failed(f),
    };
    let shown = built.elf.strip_prefix(&proj.root).unwrap_or(&built.elf);
    eprintln!("built {}", shown.display());
    if let Some(u) = &built.uf2 {
        eprintln!(
            "built {}",
            u.strip_prefix(&proj.root).unwrap_or(u).display()
        );
    }
    if action == Action::Build {
        return ExitCode::SUCCESS;
    }
    match proj.chip.as_str() {
        "rp2040" => flash_rp2040(&built),
        _ => match toolchain::run_qemu(&tools, &built.elf, Duration::from_secs(30)) {
            Ok(r) => {
                print!("{}", r.stdout);
                match r.code {
                    Some(0) => ExitCode::SUCCESS,
                    Some(c) => ExitCode::from(u8::try_from(c).unwrap_or(1)),
                    None => {
                        eprintln!("the program did not finish within 30 seconds");
                        ExitCode::from(124)
                    }
                }
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(3)
            }
        },
    }
}

/// Flashes a Pico. With `probe-rs` installed it flashes over the debug probe and streams the
/// board's log. Without it, the UF2 goes onto the boot drive if the board is in BOOTSEL mode.
fn flash_rp2040(built: &project::Built) -> ExitCode {
    if let Some(probe_rs) = toolchain::find_probe_rs() {
        return match std::process::Command::new(probe_rs)
            .args(["run", "--chip", "RP2040"])
            .arg(&built.elf)
            .status()
        {
            Ok(s) if s.success() => ExitCode::SUCCESS,
            Ok(s) => {
                eprintln!("probe-rs stopped with {s}; is the probe connected and the board powered?");
                ExitCode::from(3)
            }
            Err(e) => {
                eprintln!("cannot start probe-rs: {e}");
                ExitCode::from(3)
            }
        };
    }
    let Some(uf2) = &built.uf2 else {
        eprintln!("no UF2 image was built, so there is nothing to copy to a board");
        return ExitCode::from(3);
    };
    match kiln_cli::bootsel::find_drive() {
        Some(drive) => match kiln_cli::bootsel::flash(uf2, &drive) {
            Ok(dest) => {
                eprintln!("flashed {}; the board restarts by itself", dest.display());
                // The board's `println` goes out of UART0; a debugprobe wired to it shows up as
                // a serial port, and its text is the program's log.
                match kiln_cli::serial::monitor(Duration::from_secs(3)) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(m) => {
                        eprintln!("{m}");
                        ExitCode::SUCCESS
                    }
                }
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(3)
            }
        },
        None => {
            eprintln!("no board found. To flash a Pico without a probe:");
            eprintln!("  - hold BOOTSEL while plugging it in, then run `kiln run` again");
            eprintln!("  - or copy {} to the RPI-RP2 drive yourself", uf2.display());
            eprintln!("  - or install `probe-rs` (https://probe.rs) to flash over a debug probe");
            ExitCode::from(3)
        }
    }
}

/// `kiln fmt [--check] [file.kn...]`: rewrites files in the one canonical format. A file that
/// does not parse is left alone and reported. With `--check` nothing is written, and the exit
/// status is 1 if any file would change.
fn fmt_command(args: &[String]) -> ExitCode {
    let check = args.iter().any(|a| a == "--check");
    let mut paths: Vec<std::path::PathBuf> = args
        .iter()
        .filter(|a| *a != "--check")
        .map(std::path::PathBuf::from)
        .collect();
    if paths.is_empty() {
        match project::find(Path::new(".")) {
            Ok(p) => paths = project::source_files(&p),
            Err(Failure::Usage(m)) => {
                eprintln!("{m}");
                return ExitCode::from(2);
            }
            Err(_) => return ExitCode::from(3),
        }
    }
    let mut status = 0u8;
    for path in &paths {
        let name = path.to_string_lossy();
        let file = match read_source(&name) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(3);
            }
        };
        match kiln_fmt::format(&file.text) {
            Ok(out) if out == file.text => {}
            Ok(out) if check => {
                eprintln!("would format {name}");
                status = status.max(1);
                drop(out);
            }
            Ok(out) => {
                if let Err(e) = std::fs::write(path, out) {
                    eprintln!("cannot write {name}: {e}");
                    return ExitCode::from(3);
                }
                eprintln!("formatted {name}");
            }
            Err(kiln_fmt::FmtError::Syntax(diags)) => {
                eprint!("{}", render_all(&diags, &file));
                eprintln!("{name} was not formatted: it has errors");
                status = status.max(1);
            }
            Err(kiln_fmt::FmtError::Internal(m)) => {
                eprintln!("{name}: {m}");
                return ExitCode::from(101);
            }
        }
    }
    ExitCode::from(status)
}

/// `kiln test`: the `@test` functions of a file, or of the project's `src/main.kn`.
fn test_command(args: &[String]) -> ExitCode {
    let sim = args.iter().any(|a| a == "--sim");
    let args: Vec<String> = args.iter().filter(|a| *a != "--sim").cloned().collect();
    let (file, base, cb) = match args.as_slice() {
        [] => {
            let proj = match project::find(Path::new(".")) {
                Ok(p) => p,
                Err(Failure::Usage(m) | Failure::Env(m)) => {
                    eprintln!("{m}");
                    return ExitCode::from(2);
                }
                Err(Failure::Program(..) | Failure::Budget(_)) => return ExitCode::from(1),
            };
            let main = proj.root.join("src").join("main.kn");
            let file = match read_source(&main.to_string_lossy()) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(3);
                }
            };
            let cb = match project::c_build(&proj) {
                Ok(c) => c,
                Err(Failure::Usage(m) | Failure::Env(m)) => {
                    eprintln!("{m}");
                    return ExitCode::from(2);
                }
                Err(Failure::Program(..) | Failure::Budget(_)) => return ExitCode::from(1),
            };
            (file, proj.root.join("src"), cb)
        }
        [path] => {
            let file = match read_source(path) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(3);
                }
            };
            let base = Path::new(path)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let cb = toolchain::CBuild {
                includes: vec![base.clone()],
                ..toolchain::CBuild::default()
            };
            (file, base, cb)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let dir = std::env::temp_dir().join(format!("kiln-test-{}", std::process::id()));
    let outcomes = if sim {
        kiln_cli::host_test::run_sim(&file, &base, &cb, &dir)
    } else {
        kiln_cli::host_test::build(&file, &base, &cb, &dir).and_then(|exe| {
            kiln_cli::host_test::run_all(&exe).map_err(kiln_cli::host_test::HostError::Env)
        })
    };
    let _ = std::fs::remove_dir_all(&dir);
    let outcomes = match outcomes {
        Ok(o) => o,
        Err(kiln_cli::host_test::HostError::Program(diags)) => {
            eprint!("{}", render_all(&diags, &file));
            return ExitCode::from(1);
        }
        Err(kiln_cli::host_test::HostError::Env(m)) => {
            eprintln!("{m}");
            return ExitCode::from(3);
        }
    };
    let mut failed = 0;
    for o in &outcomes {
        match &o.failure {
            None => println!("test {} ... ok", o.name),
            Some(why) => {
                failed += 1;
                println!("test {} ... FAILED", o.name);
                for line in why.lines() {
                    println!("    {line}");
                }
            }
        }
    }
    println!("{} passed, {failed} failed", outcomes.len() - failed);
    if failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
