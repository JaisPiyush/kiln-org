//! The `kiln` binary. Only this crate reads files and prints to the terminal.

use kiln_cli::{compile_to_c, read_source, render_all, toolchain};
use kiln_diag::render;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage: kiln parse [--ast] <file.kn>...
       kiln check <file.kn>...
       kiln emit-c <file.kn>            print the generated C
       kiln build <file.kn> [-o out]    build an ELF for the emulated Cortex-M0
       kiln run <file.kn>               build it and run it in QEMU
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
            diags = kiln_check::check_with(&parsed, &kiln_cli::load_hardware(&parsed, path)).diags;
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
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-o" {
            out = it.next();
        } else {
            path = Some(a);
        }
    }
    let Some(path) = path else {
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
    let c = match compile_to_c(&file, true) {
        Ok(c) => c,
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
    let stem = std::path::Path::new(path).file_stem().map_or_else(
        || "program".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let dir = std::env::temp_dir().join(format!("kiln-{}-{stem}", std::process::id()));
    let elf = match toolchain::build_elf(&tools, &c, &dir, &stem) {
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
