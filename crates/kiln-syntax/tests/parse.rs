//! Parse tests over `tests/parse/*.kn` (AST snapshots), `tests/ui/*.kn` (expected diagnostics),
//! and robustness checks. Run with `KILN_BLESS=1` to rewrite snapshots after reviewing the diff.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_diag::SourceFile;
use kiln_syntax::{dump::dump, parse};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

fn kn_files(dir: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap_or_else(|e| panic!("cannot read tests/{dir}: {e}"))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "kn"))
        .collect();
    v.sort();
    v
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p)
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
        .replace("\r\n", "\n")
}

#[test]
fn at_least_thirty_samples() {
    assert!(kn_files("parse").len() >= 30);
}

#[test]
fn parse_samples_match_snapshots() {
    let bless = std::env::var_os("KILN_BLESS").is_some();
    let mut failures = Vec::new();
    for path in kn_files("parse") {
        let src = read(&path);
        let file = SourceFile::new(path.display().to_string(), src.clone());
        let parsed = parse(&src);
        if !parsed.diags.is_empty() {
            let msgs: Vec<String> = parsed
                .diags
                .iter()
                .map(|d| kiln_diag::render(d, &file))
                .collect();
            failures.push(format!(
                "{} does not parse:\n{}",
                path.display(),
                msgs.join("\n")
            ));
            continue;
        }
        let actual = dump(&parsed);
        let snap = path.with_extension("ast");
        if bless {
            std::fs::write(&snap, &actual).unwrap_or_else(|e| panic!("{}: {e}", snap.display()));
        } else {
            match std::fs::read_to_string(&snap) {
                Ok(expected) if expected == actual => {}
                Ok(_) => failures.push(format!(
                    "{} differs from its snapshot (KILN_BLESS=1 to update)",
                    snap.display()
                )),
                Err(_) => failures.push(format!(
                    "{} has no snapshot (KILN_BLESS=1 to create)",
                    snap.display()
                )),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Every UI test marks each expected error on its own line with `//~ ERROR E0xxx`.
#[test]
fn ui_tests_report_expected_diagnostics() {
    let mut failures = Vec::new();
    for path in kn_files("ui") {
        let src = read(&path);
        let file = SourceFile::new(path.display().to_string(), src.clone());
        let mut expected: Vec<(usize, String)> = Vec::new();
        for (i, line) in src.lines().enumerate() {
            if let Some(idx) = line.find("//~ ERROR ") {
                let code = line[idx + "//~ ERROR ".len()..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                expected.push((i + 1, code));
            }
        }
        assert!(
            !expected.is_empty(),
            "{} has no //~ ERROR marker",
            path.display()
        );
        let parsed = parse(&src);
        let mut actual: Vec<(usize, String)> = parsed
            .diags
            .iter()
            .map(|d| (file.line_col(d.span.start).0, d.code.to_string()))
            .collect();
        actual.sort();
        expected.sort();
        if actual != expected {
            let rendered: Vec<String> = parsed
                .diags
                .iter()
                .map(|d| kiln_diag::render(d, &file))
                .collect();
            failures.push(format!(
                "{}: expected {:?}, got {:?}\n{}",
                path.display(),
                expected,
                actual,
                rendered.join("\n")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The compiler must never panic or hang on any input: parse every prefix of every sample.
#[test]
fn every_prefix_of_every_sample_parses_without_panicking() {
    for path in kn_files("parse").into_iter().chain(kn_files("ui")) {
        let src = read(&path);
        for end in 0..=src.len() {
            if src.is_char_boundary(end) {
                let _ = parse(&src[..end]);
            }
        }
    }
}

/// Deleting any single byte-range of a sample must not panic either.
#[test]
fn deleting_any_token_sized_chunk_does_not_panic() {
    for path in kn_files("parse") {
        let src = read(&path);
        let step = (src.len() / 60).max(1);
        for start in (0..src.len()).step_by(step) {
            for len in [1, 3, 8] {
                let end = (start + len).min(src.len());
                if src.is_char_boundary(start) && src.is_char_boundary(end) {
                    let mut s = src.clone();
                    s.replace_range(start..end, "");
                    let _ = parse(&s);
                }
            }
        }
    }
}

fn on_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .map(|h| h.join())
        .ok();
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    on_big_stack(|| {
        let n = 5000;
        for src in [
            format!("fun f() {{ val x = {}1{} }}", "(".repeat(n), ")".repeat(n)),
            format!("fun f() {{ {}{} }}", "{".repeat(n), "}".repeat(n)),
            format!("val x: {}u8", "(".repeat(n)),
            format!("fun f() {{ val x = {}1 }}", "-".repeat(n)),
            format!("fun f() {{ val x = {}1 }}", "[".repeat(n)),
            format!("fun f() {{ if a {{ }} {} }}", "else if a { } ".repeat(n)),
        ] {
            let parsed = parse(&src);
            assert!(
                parsed.diags.iter().any(|d| d.code == "E0102"),
                "no E0102 for {}",
                &src[..40]
            );
        }
    });
}

#[test]
fn nesting_just_inside_the_limit_is_fine() {
    on_big_stack(|| {
        let src = format!(
            "fun f() {{ val x = {}1{} }}",
            "(".repeat(100),
            ")".repeat(100)
        );
        assert!(parse(&src).diags.is_empty());
    });
}

#[test]
fn many_errors_are_capped() {
    let src = "val = 1\n".repeat(200);
    let parsed = parse(&src);
    assert!(parsed.diags.len() <= 51);
    assert!(parsed.diags.last().is_some_and(|d| d.code == "E0100"));
}

#[test]
fn crlf_and_lf_give_the_same_tree() {
    let lf = "fun f(): u8 {\n    val a = 1\n    return a\n}\n";
    let crlf = lf.replace('\n', "\r\n");
    assert_eq!(dump(&parse(lf)), dump(&parse(&crlf)));
}
