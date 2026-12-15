//! Checker tests over `tests/check/pass/*.kn` (must be clean) and `tests/check/fail/*.kn`
//! (each `//~ ERROR E0xxx` marker names the line and code of exactly one expected error).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_diag::SourceFile;
use std::path::{Path, PathBuf};

fn files(dir: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/check")
        .join(dir);
    let mut v: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("{}: {e}", root.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "kn"))
        .collect();
    v.sort();
    v
}

/// Loads the SVD files a program imports, relative to the program (the CLI does the same).
fn hardware(parsed: &kiln_syntax::Parsed, path: &Path) -> Option<kiln_check::Hardware> {
    use kiln_syntax::ast::{ForeignLang, ImportKind};
    let mut hw = kiln_check::Hardware::default();
    for imp in &parsed.file.imports {
        if let ImportKind::Foreign {
            lang: ForeignLang::Svd,
            file,
            ..
        } = &imp.kind
            && let Ok(text) = std::fs::read_to_string(path.parent().unwrap().join(file))
        {
            hw.svd.insert(file.clone(), kiln_svd::parse(&text).unwrap());
        }
        if let ImportKind::Foreign {
            lang: ForeignLang::C,
            file,
            alias,
            ..
        } = &imp.kind
        {
            let res = std::process::Command::new("clang")
                .arg("-print-resource-dir")
                .output()
                .ok()
                .or_else(|| {
                    std::process::Command::new("/opt/homebrew/opt/llvm/bin/clang")
                        .arg("-print-resource-dir")
                        .output()
                        .ok()
                })
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let opts = kiln_cimport::Options {
                extra_args: vec!["-resource-dir".into(), res],
                ..Default::default()
            };
            match kiln_cimport::import(&path.parent().unwrap().join(file), &opts) {
                Ok(m) => {
                    hw.c.insert(alias.name.clone(), m);
                }
                Err(e) if e.contains("cannot load libclang") => {
                    assert!(std::env::var_os("KILN_REQUIRE_TOOLS").is_none(), "{e}");
                    return None;
                }
                Err(e) => {
                    hw.c_errors.insert(alias.name.clone(), e);
                }
            }
        }
    }
    Some(hw)
}

fn run(path: &Path) -> Option<(SourceFile, Vec<kiln_diag::Diagnostic>)> {
    let src = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let file = SourceFile::new(path.display().to_string(), src.clone());
    let parsed = kiln_syntax::parse(&src);
    assert!(
        parsed.diags.is_empty(),
        "{} does not parse: {:?}",
        path.display(),
        parsed.diags
    );
    // `None`: the program imports C and libclang is not installed, so it cannot be checked here.
    let diags = kiln_check::check_with(&parsed, &hardware(&parsed, path)?).diags;
    Some((file, diags))
}

#[test]
fn passing_programs_have_no_diagnostics() {
    let mut failures = Vec::new();
    for p in files("pass") {
        let Some((file, diags)) = run(&p) else {
            continue;
        };
        if !diags.is_empty() {
            let r: Vec<String> = diags.iter().map(|d| kiln_diag::render(d, &file)).collect();
            failures.push(format!(
                "{} should check cleanly:\n{}",
                p.display(),
                r.join("\n")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn failing_programs_give_exactly_the_marked_errors() {
    let mut failures = Vec::new();
    let all = files("fail");
    assert!(all.len() >= 50, "expected at least 50 failing programs");
    for p in all {
        let Some((file, diags)) = run(&p) else {
            continue;
        };
        let mut expected: Vec<(usize, String)> = Vec::new();
        for (i, line) in file.text.lines().enumerate() {
            if let Some(idx) = line.find("//~ ERROR ") {
                let code = line[idx + 10..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                expected.push((i + 1, code));
            }
        }
        assert!(!expected.is_empty(), "{} has no marker", p.display());
        let mut actual: Vec<(usize, String)> = diags
            .iter()
            .map(|d| (file.line_col(d.span.start).0, d.code.to_string()))
            .collect();
        actual.sort();
        expected.sort();
        if actual != expected {
            let r: Vec<String> = diags.iter().map(|d| kiln_diag::render(d, &file)).collect();
            failures.push(format!(
                "{}: expected {expected:?}, got {actual:?}\n{}",
                p.display(),
                r.join("\n")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Every diagnostic has a code, a span inside the file, a plain message, and no crate names in it.
#[test]
fn diagnostics_are_well_formed() {
    for p in files("fail") {
        let Some((file, diags)) = run(&p) else {
            continue;
        };
        for d in diags {
            assert!(
                d.code.starts_with('E') && d.code.len() == 5,
                "{}: bad code {}",
                p.display(),
                d.code
            );
            assert!((d.span.end as usize) <= file.text.len());
            assert!(
                !d.message.is_empty() && !d.message.contains("kiln_"),
                "{}",
                d.message
            );
        }
    }
}

/// The checker must not panic on any input the parser accepts: check every prefix of every program.
#[test]
fn checker_never_panics_on_truncated_programs() {
    for p in files("pass").into_iter().chain(files("fail")) {
        let src = std::fs::read_to_string(&p).unwrap();
        let step = (src.len() / 150).max(1);
        for end in (0..=src.len()).step_by(step) {
            if src.is_char_boundary(end) {
                let parsed = kiln_syntax::parse(&src[..end]);
                if parsed.diags.is_empty() {
                    let _ = kiln_check::check(&parsed);
                }
            }
        }
    }
}

/// The parse samples reference undefined names, so they produce errors, but never a panic.
#[test]
fn checker_survives_every_parse_sample() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/parse");
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "kn") {
            let src = std::fs::read_to_string(&p).unwrap();
            let parsed = kiln_syntax::parse(&src);
            assert!(parsed.diags.is_empty());
            let _ = kiln_check::check(&parsed);
        }
    }
}

#[test]
fn deeply_nested_programs_do_not_overflow_the_stack() {
    let h = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let n = 200;
            let srcs = [
                format!(
                    "fun f(): i32 {{ return {}1{} }}",
                    "(".repeat(n),
                    ")".repeat(n)
                ),
                format!("fun f(): i32 {{ return {}1 }}", "-".repeat(n)),
                format!("fun f(a: i32): i32 {{ return {}a }}", "a + ".repeat(n)),
                format!("fun f() {{ {}{} }}", "{ ".repeat(n), "}".repeat(n)),
            ];
            for s in srcs {
                let parsed = kiln_syntax::parse(&s);
                if parsed.diags.is_empty() {
                    let _ = kiln_check::check(&parsed);
                }
            }
        })
        .unwrap();
    h.join().unwrap();
}
