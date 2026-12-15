//! The formatter over every Kiln program in the repository: it must succeed, be idempotent, and
//! leave the syntax tree exactly as it was.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_fmt::{FmtError, format};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kn_files() -> Vec<PathBuf> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "kn") {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    for d in ["tests", "examples"] {
        walk(&root().join(d), &mut v);
    }
    v.sort();
    v
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")
}

#[test]
fn every_program_formats_idempotently_and_keeps_its_tree() {
    let files = kn_files();
    assert!(files.len() > 100, "found only {} programs", files.len());
    let mut failures = Vec::new();
    let mut formatted = 0;
    for p in &files {
        let src = read(p);
        let once = match format(&src) {
            Ok(o) => o,
            Err(FmtError::Syntax(_)) => continue, // programs that exist to fail parsing
            Err(FmtError::Internal(m)) => {
                failures.push(format!("{}: {m}", p.display()));
                continue;
            }
        };
        formatted += 1;
        match format(&once) {
            Ok(twice) if twice == once => {}
            Ok(twice) => {
                let (n, (a, b)) = once
                    .lines()
                    .zip(twice.lines())
                    .enumerate()
                    .find(|(_, (a, b))| a != b)
                    .unwrap_or((0, ("", "")));
                failures.push(format!(
                    "{}: not idempotent at line {}:\n  once : {a:?}\n  twice: {b:?}",
                    p.display(),
                    n + 1
                ));
            }
            Err(e) => failures.push(format!("{}: second pass failed: {e:?}", p.display())),
        }
        let before = kiln_syntax::dump::dump(&kiln_syntax::parse(&src));
        let after = kiln_syntax::dump::dump(&kiln_syntax::parse(&once));
        if before != after {
            failures.push(format!("{}: the syntax tree changed", p.display()));
        }
    }
    assert!(formatted > 100, "only {formatted} programs were formatted");
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
