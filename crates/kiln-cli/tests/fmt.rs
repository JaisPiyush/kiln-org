//! `kiln fmt` through the real binary: what it writes, what it refuses, and its exit codes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn kiln(dir: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kiln-fmt-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(
        d.join("kiln.toml"),
        "[package]\nname = \"p\"\n[target]\nchip = \"qemu-m0\"\n",
    )
    .unwrap();
    d
}

#[test]
fn check_reports_without_writing_and_fmt_then_fixes() {
    let d = project("fix");
    let messy = "fun main(){\nval x=1+2\n}\n";
    std::fs::write(d.join("src/main.kn"), messy).unwrap();

    let (code, err) = kiln(&d, &["fmt", "--check"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("would format"), "{err}");
    assert_eq!(
        std::fs::read_to_string(d.join("src/main.kn")).unwrap(),
        messy
    );

    let (code, err) = kiln(&d, &["fmt"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        std::fs::read_to_string(d.join("src/main.kn")).unwrap(),
        "fun main() {\n    val x = 1 + 2\n}\n"
    );
    assert_eq!(kiln(&d, &["fmt", "--check"]).0, 0);
    // Running it again changes nothing and says nothing.
    let (code, err) = kiln(&d, &["fmt"]);
    assert_eq!((code, err.as_str()), (0, ""));
}

#[test]
fn a_file_with_errors_is_left_alone_and_the_rest_are_still_formatted() {
    let d = project("bad");
    let broken = "fun main( {\n";
    std::fs::write(d.join("src/main.kn"), broken).unwrap();
    std::fs::write(d.join("src/other.kn"), "val   a=1\n").unwrap();
    let (code, err) = kiln(&d, &["fmt"]);
    assert_eq!(code, 1);
    assert!(err.contains("main.kn was not formatted"), "{err}");
    assert_eq!(
        std::fs::read_to_string(d.join("src/main.kn")).unwrap(),
        broken
    );
    assert_eq!(
        std::fs::read_to_string(d.join("src/other.kn")).unwrap(),
        "val a = 1\n"
    );
}

#[test]
fn files_can_be_named_and_crlf_becomes_lf() {
    let d = project("named");
    std::fs::write(d.join("a.kn"), "val   a=1\r\n").unwrap();
    let (code, _) = kiln(&d, &["fmt", "a.kn"]);
    assert_eq!(code, 0);
    assert_eq!(std::fs::read(d.join("a.kn")).unwrap(), b"val a = 1\n");
    assert_eq!(kiln(&d, &["fmt", "missing.kn"]).0, 3);
}

#[test]
fn outside_a_project_with_no_files_it_is_a_usage_error() {
    let d = std::env::temp_dir().join(format!("kiln-fmt-{}-none", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(kiln(&d, &["fmt"]).0, 2);
}

/// What `kiln new` writes must already be what `kiln fmt` produces.
#[test]
fn new_projects_are_already_formatted() {
    for board in ["rp2040", "qemu"] {
        for (path, text) in kiln_cli::project::scaffold("p", board).unwrap() {
            if path.ends_with(".kn") {
                assert_eq!(
                    kiln_fmt::format(&text).ok().as_deref(),
                    Some(text.as_str()),
                    "{board} {path}"
                );
            }
        }
    }
}
