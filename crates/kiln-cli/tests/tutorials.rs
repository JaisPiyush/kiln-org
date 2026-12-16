//! `tutorials/*.kn`: programs written to be read, each with the output it must produce. The header
//! of every file says where it runs:
//!
//! ```text
//! // target: qemu rp2040     runs in QEMU here, and is built for the Pico (Renode runs it too)
//! // target: rp2040          built for the Pico only (it uses pins QEMU does not have)
//! // target: host            `kiln test` runs its `@test` functions
//! // expect-stdout: ...      one line of output, in order
//! // expect-tests: 4 passed, 0 failed
//! ```
//!
//! `renode/` runs the same files on a simulated RP2040 (see `renode/README.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cli::{compile_to_c, read_source, render_all, rp2040, toolchain};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tutorials() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root().join("tutorials"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "kn"))
        .collect();
    v.sort();
    v
}

fn targets(text: &str) -> Vec<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("// target:"))
        .map(|t| t.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

fn tools_or_skip() -> Option<toolchain::Tools> {
    match toolchain::find_tools() {
        Ok(t) if t.qemu.is_some() => Some(t),
        other => {
            assert!(
                std::env::var_os("KILN_REQUIRE_TOOLS").is_none(),
                "tools required but missing: {:?}",
                other.err()
            );
            None
        }
    }
}

fn lines_with(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix(key))
        .map(|v| v.strip_prefix(' ').unwrap_or(v).to_string())
        .collect()
}

#[test]
fn there_are_ten_tutorials_numbered_in_order() {
    let names: Vec<String> = tutorials()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 10, "{names:?}");
    for (i, n) in names.iter().enumerate() {
        assert!(n.starts_with(&format!("{:02}_", i + 1)), "{n}");
    }
}

#[test]
fn the_tutorials_print_what_they_say_in_qemu() {
    let Some(tools) = tools_or_skip() else { return };
    let mut failures = Vec::new();
    for path in tutorials() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let file = read_source(path.to_str().unwrap()).unwrap();
        if !targets(&file.text).iter().any(|t| t == "qemu") {
            continue;
        }
        let c = match compile_to_c(&file, true) {
            Ok(c) => c,
            Err(d) => {
                failures.push(format!("{name}: {}", render_all(&d, &file)));
                continue;
            }
        };
        let dir = std::env::temp_dir().join(format!("kiln-tut-{}-{name}", std::process::id()));
        let elf = toolchain::build_elf(&tools, &c, &dir, &name).unwrap();
        let got = toolchain::run_qemu(&tools, &elf, Duration::from_secs(30)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let want: String = lines_with(&file.text, "// expect-stdout:")
            .iter()
            .map(|l| format!("{l}\n"))
            .collect();
        if got.stdout != want || got.code != Some(0) {
            failures.push(format!(
                "{name}: expected\n{want}got (exit {:?})\n{}",
                got.code, got.stdout
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn the_board_tutorials_build_for_the_pico() {
    let Some(tools) = tools_or_skip() else { return };
    for path in tutorials() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let file = read_source(path.to_str().unwrap()).unwrap();
        if !targets(&file.text).iter().any(|t| t == "rp2040") {
            continue;
        }
        let c = compile_to_c(&file, true).unwrap_or_else(|d| panic!("{name}: {}", render_all(&d, &file)));
        let dir = std::env::temp_dir().join(format!("kiln-tut-pico-{}-{name}", std::process::id()));
        let b = rp2040::build(&tools, &c, &dir, &name, &toolchain::CBuild::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(b.uf2.is_file(), "{name}: no UF2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn the_host_tutorials_pass_their_tests() {
    for path in tutorials() {
        let file = read_source(path.to_str().unwrap()).unwrap();
        if !targets(&file.text).iter().any(|t| t == "host") {
            continue;
        }
        if kiln_cli::toolchain::find_clang().is_none() {
            assert!(std::env::var_os("KILN_REQUIRE_TOOLS").is_none(), "clang required");
            return;
        }
        let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
            .arg("test")
            .arg(&path)
            .current_dir(root())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{}: {text}", path.display());
        for want in lines_with(&file.text, "// expect-tests:") {
            assert!(text.contains(&want), "{}: {text}", path.display());
        }
    }
}
