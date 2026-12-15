//! Specific behaviours of `kiln fmt`. The corpus test (`corpus.rs`) covers breadth; these show
//! what the format is, and what it refuses.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_fmt::{FmtError, format};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fmt(src: &str) -> String {
    match format(src) {
        Ok(s) => s,
        Err(e) => panic!("{e:?}"),
    }
}

/// Formats, checks the result is stable, and returns it.
fn stable(src: &str) -> String {
    let once = fmt(src);
    assert_eq!(fmt(&once), once, "formatting is not idempotent");
    once
}

#[test]
fn a_messy_file_becomes_the_canonical_one() {
    let input = std::fs::read_to_string(root().join("tests/fmt/messy.in.kn")).unwrap();
    let want = std::fs::read_to_string(root().join("tests/fmt/messy.out.kn")).unwrap();
    assert_eq!(stable(&input), want);
}

#[test]
fn indentation_follows_the_braces_and_ignores_the_input() {
    let out = stable("fun f() {\nif a {\n\t\tb()\n   }\n}\n");
    assert_eq!(out, "fun f() {\n    if a {\n        b()\n    }\n}\n");
}

#[test]
fn spaces_around_operators_and_after_commas() {
    let body = |s: &str| stable(&format!("fun t() {{\n{s}\n}}\n"));
    let want = |s: &str| format!("fun t() {{\n    {s}\n}}\n");
    assert_eq!(body("val x=a+b*c-d"), want("val x = a + b * c - d"));
    assert_eq!(body("f( a ,b )"), want("f(a, b)"));
    assert_eq!(body("val x = -a"), want("val x = -a"));
    assert_eq!(body("val y = !b"), want("val y = !b"));
    assert_eq!(body("val z = a - -b"), want("val z = a - -b"));
    assert_eq!(body("val z = p.q.r"), want("val z = p.q.r"));
    assert_eq!(body("val z = 500.ms"), want("val z = 500.ms"));
}

#[test]
fn what_is_ambiguous_keeps_the_authors_spacing() {
    // `<` and `>` are generics or comparison; only the parser knows, so spacing is kept.
    assert_eq!(
        stable("val a: Array<u8, 4> = x\n"),
        "val a: Array<u8, 4> = x\n"
    );
    assert_eq!(stable("val b = x < y\n"), "val b = x < y\n");
    assert_eq!(stable("val b = x<y\n"), "val b = x<y\n");
}

#[test]
fn blank_lines_collapse_and_edges_are_trimmed() {
    assert_eq!(
        stable("\n\nval a = 1\n\n\n\nval b = 2\n\n\n"),
        "val a = 1\n\nval b = 2\n"
    );
    assert_eq!(
        stable("fun f() {\n\n  a()\n\n}\n"),
        "fun f() {\n    a()\n}\n"
    );
    assert_eq!(
        stable("val a = 1"),
        "val a = 1\n",
        "a final newline is added"
    );
}

#[test]
fn comments_are_kept_and_trailing_ones_line_up() {
    let out = stable("val a = 1 // one\nval bbb = 2 // two\nval c = 3\nval d = 4   //  four\n");
    assert_eq!(
        out,
        "val a = 1    // one\nval bbb = 2  // two\nval c = 3\nval d = 4  //  four\n"
    );
    let out = stable("fun f() {\n  a()\n// before b\n  b()\n}\n");
    assert_eq!(out, "fun f() {\n    a()\n    // before b\n    b()\n}\n");
    // A comment before the closing brace belongs to the block.
    let out = stable("fun f() {\n  a()\n// last\n}\n");
    assert_eq!(out, "fun f() {\n    a()\n    // last\n}\n");
    assert_eq!(
        stable("val x = 1 /* mid */ + 2\n"),
        "val x = 1 /* mid */ + 2\n"
    );
    assert_eq!(stable("/* lead */ val x = 1\n"), "/* lead */ val x = 1\n");
}

#[test]
fn line_breaks_are_never_moved() {
    // A newline can end a statement, so joining or splitting lines could change the program.
    for body in [
        "val a = foo\n        .bar()\n        .baz()",
        "if a {\n        b()\n    }\n    else {\n        c()\n    }",
        "val x = f(a,\n        b)",
    ] {
        let src = format!("fun t() {{\n    {body}\n}}\n");
        assert_eq!(stable(&src), src);
    }
}

#[test]
fn a_file_with_syntax_errors_is_refused() {
    match format("fun main( {\n") {
        Err(FmtError::Syntax(d)) => assert!(!d.is_empty()),
        other => panic!("expected a syntax error, got {other:?}"),
    }
    assert!(matches!(
        format("val s = \"never closed\n"),
        Err(FmtError::Syntax(_))
    ));
}

#[test]
fn already_canonical_files_do_not_change() {
    let src = std::fs::read_to_string(root().join("examples/blinky.kn")).unwrap();
    assert_eq!(fmt(&src), src, "examples/blinky.kn is not formatted");
}

/// No input may make the formatter panic: every prefix of every program either formats or is
/// refused.
#[test]
fn truncated_programs_never_panic() {
    let dir = root().join("tests/parse");
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "kn") {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        let ends: Vec<usize> = src.char_indices().map(|(i, _)| i).collect();
        for &end in ends.iter().step_by(7) {
            let _ = format(&src[..end]);
            n += 1;
        }
    }
    assert!(n > 500, "only {n} prefixes were tried");
}
