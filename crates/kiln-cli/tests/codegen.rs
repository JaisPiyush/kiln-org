//! Programs that type-check but that the C backend rejects: `tests/codegen/fail/*.kn`. Each
//! `//~ ERROR E0xxx` marker names the line and code of one expected error.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cli::{compile_to_c, read_source};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn backend_errors_match_their_markers() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/codegen/fail");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "kn"))
        .collect();
    files.sort();
    assert!(
        files.len() >= 5,
        "expected at least 5 backend failure tests"
    );
    for path in files {
        let file = read_source(path.to_str().unwrap()).unwrap();
        let mut want: BTreeSet<(usize, String)> = BTreeSet::new();
        for (i, l) in file.text.lines().enumerate() {
            if let Some(rest) = l.split("//~ ERROR ").nth(1) {
                want.insert((i + 1, rest.trim().to_string()));
            }
        }
        let got: BTreeSet<(usize, String)> = match compile_to_c(&file, true) {
            Ok(_) => BTreeSet::new(),
            Err(d) => d
                .iter()
                .map(|d| (file.line_col(d.span.start).0, d.code.to_string()))
                .collect(),
        };
        assert_eq!(got, want, "{}", path.display());
    }
}
