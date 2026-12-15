//! `kiln test`: the `@test` functions run on the host against a register model.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

fn kiln() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn have_clang() -> bool {
    if kiln_cli::toolchain::find_clang().is_some() {
        return true;
    }
    assert!(
        std::env::var("KILN_REQUIRE_TOOLS").is_err(),
        "clang is required"
    );
    false
}

#[test]
fn passing_tests_exit_zero() {
    if !have_clang() {
        return;
    }
    let out = kiln()
        .args(["test", "tests/host/gpio.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("4 passed, 0 failed"), "{text}");
}

#[test]
fn the_register_log_checks_order_counts_and_reset_values() {
    if !have_clang() {
        return;
    }
    let run = |file: &str| {
        kiln()
            .args(["test", file])
            .current_dir(root())
            .output()
            .unwrap()
    };
    let ok = run("tests/host/register_log.kn");
    let text = String::from_utf8_lossy(&ok.stdout);
    assert!(ok.status.success(), "{text}");
    assert!(text.contains("3 passed, 0 failed"), "{text}");
    let bad = run("tests/host/wrong_order.kn");
    assert_eq!(bad.status.code(), Some(1));
}

#[test]
fn a_failing_test_is_named_and_the_exit_code_is_one() {
    if !have_clang() {
        return;
    }
    let out = kiln()
        .args(["test", "tests/host/failing.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("test a_failing_test_is_reported ... FAILED"));
    assert!(text.contains("about to fail"));
    assert!(text.contains("panic: assertion failed"));
}

#[test]
fn the_blinky_example_has_a_passing_test_and_still_builds_without_it() {
    if !have_clang() {
        return;
    }
    let out = kiln()
        .args(["test", "examples/blinky.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    // The test is not part of the firmware: `peek` only works under `kiln test`.
    let out = kiln()
        .args(["check", "examples/blinky.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn a_project_from_kiln_new_tests_its_own_template() {
    if !have_clang() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("kiln-host-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let made = kiln()
        .args(["new", "demo", "--board", "rp2040"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(made.status.success());
    let out = kiln()
        .arg("test")
        .current_dir(dir.join("demo"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("2 passed"), "{text}");
}
