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

fn have_sim_tools() -> bool {
    let ok = kiln_cli::toolchain::find_tools().is_ok_and(|t| t.qemu.is_some());
    if !ok {
        assert!(
            std::env::var("KILN_REQUIRE_TOOLS").is_err(),
            "clang, lld and qemu are required"
        );
    }
    ok
}

#[test]
fn sim_runs_the_tests_in_the_emulator() {
    if !have_sim_tools() {
        return;
    }
    let out = kiln()
        .args(["test", "--sim", "tests/sim/passing.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("3 passed, 0 failed"), "{text}");
}

#[test]
fn sim_names_the_failing_test() {
    if !have_sim_tools() {
        return;
    }
    let out = kiln()
        .args(["test", "--sim", "tests/sim/failing.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("test first_passes ... ok"), "{text}");
    assert!(text.contains("test second_fails ... FAILED"), "{text}");
    assert!(text.contains("about to fail"), "{text}");
    assert!(!text.contains("third_never_runs"), "{text}");
}

#[test]
fn sim_outcomes_blames_the_last_test_started() {
    let o = kiln_cli::host_test::sim_outcomes("test a\ntest b\npanic: no\n", Some(101));
    assert!(o[0].failure.is_none());
    assert_eq!(o[1].failure.as_deref(), Some("panic: no"));
}

#[test]
fn into_alt_sets_the_function_select() {
    if !have_clang() {
        return;
    }
    let out = kiln()
        .args(["test", "tests/host/alt_pin.kn"])
        .current_dir(root())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("3 passed, 0 failed"), "{text}");
}
