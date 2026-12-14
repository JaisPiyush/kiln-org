//! The `kiln` binary. Only this crate reads files and prints to the terminal.

use kiln_diag::{SourceFile, render};
use std::process::ExitCode;

const USAGE: &str = "usage: kiln parse [--ast] <file.kn>...\n       kiln check <file.kn>...";

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        eprintln!("this is a bug in Kiln, not in your program");
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("parse") => parse_command(&args[1..], false),
        Some("check") => parse_command(&args[1..], true),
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
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t.replace("\r\n", "\n"),
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(3);
            }
        };
        let file = SourceFile::new(path.as_str(), text);
        let parsed = kiln_syntax::parse(&file.text);
        let mut diags = parsed.diags.clone();
        if check && diags.is_empty() {
            diags = kiln_check::check(&parsed).diags;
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
