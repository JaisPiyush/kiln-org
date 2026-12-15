#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Keeps `docs/errors/` honest: every error code the compiler can emit has a
//! page, every page names a live code, and every code has a test that expects it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `E` followed by four digits in `text`.
fn codes_in(text: &str) -> BTreeSet<String> {
    let b = text.as_bytes();
    let mut out = BTreeSet::new();
    for i in 0..b.len().saturating_sub(4) {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let after = b.get(i + 5).is_none_or(|c| !c.is_ascii_alphanumeric());
        if b[i] == b'E' && b[i + 1..i + 5].iter().all(u8::is_ascii_digit) && boundary && after {
            out.insert(text[i..i + 5].to_string());
        }
    }
    out
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

fn codes_under(dir: &Path, ext: &str) -> BTreeSet<String> {
    let mut files = Vec::new();
    walk(dir, ext, &mut files);
    let mut all = BTreeSet::new();
    for f in files {
        all.extend(codes_in(&fs::read_to_string(f).unwrap_or_default()));
    }
    all
}

/// Codes emitted by the compiler: those in non-test source, i.e. everything in
/// `crates/*/src` that is not in a `tests` module or a test-only file.
fn source_codes() -> BTreeSet<String> {
    let mut files = Vec::new();
    walk(&root().join("crates"), "rs", &mut files);
    let mut all = BTreeSet::new();
    for f in files {
        let s = f.to_string_lossy();
        if !s.contains("/src/") {
            continue;
        }
        let text = fs::read_to_string(&f).unwrap_or_default();
        let live = text.split("#[cfg(test)]").next().unwrap_or("");
        all.extend(codes_in(live));
    }
    all
}

fn page_codes() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let rd = fs::read_dir(root().join("docs/errors")).expect("docs/errors exists");
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(code) = name.strip_suffix(".md")
            && code != "README"
        {
            out.insert(code.to_string());
        }
    }
    out
}

#[test]
fn every_code_in_the_compiler_has_a_page() {
    let pages = page_codes();
    let missing: Vec<_> = source_codes().difference(&pages).cloned().collect();
    assert!(missing.is_empty(), "no docs/errors page for: {missing:?}");
}

#[test]
fn every_page_names_a_code_the_compiler_uses() {
    let src = source_codes();
    let stale: Vec<_> = page_codes().difference(&src).cloned().collect();
    assert!(
        stale.is_empty(),
        "pages for codes not in the compiler: {stale:?}"
    );
}

#[test]
fn pages_start_with_their_code_and_have_the_sections() {
    for code in page_codes() {
        let text = fs::read_to_string(root().join(format!("docs/errors/{code}.md"))).unwrap();
        assert!(
            text.starts_with(&format!("# {code}: ")),
            "{code}: bad title line"
        );
        for section in ["## Example", "## Fix"] {
            assert!(text.contains(section), "{code}: missing `{section}`");
        }
        assert!(text.len() > 200, "{code}: page is too thin");
    }
}

#[test]
fn every_code_has_a_test_that_expects_it() {
    // Codes only covered by unit tests inside the parser.
    let unit_only = ["E0100", "E0102"];
    let mut tested = BTreeSet::new();
    for dir in ["tests/ui", "tests/check/fail", "tests/codegen/fail"] {
        tested.extend(codes_under(&root().join(dir), "kn"));
    }
    let untested: Vec<_> = source_codes()
        .difference(&tested)
        .filter(|c| !unit_only.contains(&c.as_str()))
        .cloned()
        .collect();
    assert!(untested.is_empty(), "no .kn test expects: {untested:?}");
}

#[test]
fn every_adr_is_in_the_index() {
    let dir = root().join("docs/decisions");
    let index = fs::read_to_string(dir.join("README.md")).expect("decisions index");
    for e in fs::read_dir(&dir).expect("decisions dir").flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".md") && name != "README.md" {
            assert!(
                index.contains(&name),
                "{name} is not listed in docs/decisions/README.md"
            );
        }
    }
}
