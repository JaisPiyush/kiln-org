//! Whole programs on an emulated Cortex-M0: `tests/run/*.kn` are compiled to C, built with clang and
//! lld, and run in QEMU. Each file lists what it must print:
//!
//! ```text
//! // target: qemu
//! // expect-stdout: 255
//! // expect-exit: 101      (optional; the default is 0)
//! ```
//!
//! The generated C is also compiled with the strict warning flags, which `build_elf` already does.
//! If clang, lld or QEMU is missing the tests say so and pass, unless `KILN_REQUIRE_TOOLS` is set
//! (CI sets it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cli::{compile_to_c, read_source, render_all, toolchain};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn programs(dir: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "kn"))
        .collect();
    v.sort();
    v
}

fn tools_or_skip(need_qemu: bool) -> Option<toolchain::Tools> {
    let required = std::env::var_os("KILN_REQUIRE_TOOLS").is_some();
    match toolchain::find_tools() {
        Ok(t) if !need_qemu || t.qemu.is_some() => Some(t),
        Ok(_) => {
            assert!(!required, "qemu-system-arm is required but not installed");
            eprintln!("SKIPPED: qemu-system-arm is not installed");
            None
        }
        Err(missing) => {
            assert!(!required, "tools required but missing: {missing:?}");
            eprintln!("SKIPPED: missing {missing:?}");
            None
        }
    }
}

struct Expect {
    stdout: Vec<String>,
    exit: i32,
}

fn expectations(text: &str) -> Expect {
    let mut stdout = Vec::new();
    let mut exit = 0;
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("// expect-stdout:") {
            stdout.push(v.strip_prefix(' ').unwrap_or(v).to_string());
        } else if let Some(v) = l.strip_prefix("// expect-exit:") {
            exit = v.trim().parse().unwrap();
        }
    }
    Expect { stdout, exit }
}

#[test]
fn run_programs_in_qemu() {
    let Some(tools) = tools_or_skip(true) else {
        return;
    };
    let mut failures = Vec::new();
    let all = programs("tests/run");
    assert!(
        all.len() >= 8,
        "expected at least 8 run tests, found {}",
        all.len()
    );
    for path in all {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let file = read_source(path.to_str().unwrap()).unwrap();
        let want = expectations(&file.text);
        let c = match compile_to_c(&file, true) {
            Ok(c) => c,
            Err(d) => {
                failures.push(format!(
                    "{name}: does not compile:\n{}",
                    render_all(&d, &file)
                ));
                continue;
            }
        };
        let dir = std::env::temp_dir().join(format!("kiln-test-{}-{name}", std::process::id()));
        let elf = match toolchain::build_elf_with(
            &tools,
            &c,
            &dir,
            &name,
            &toolchain::CBuild {
                includes: vec![path.parent().unwrap().to_path_buf()],
                ..Default::default()
            },
        ) {
            Ok(e) => e,
            Err(e) => {
                failures.push(format!("{name}: C build failed:\n{e}"));
                continue;
            }
        };
        let got = toolchain::run_qemu(&tools, &elf, Duration::from_secs(30)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let expected_out: String = want.stdout.iter().map(|l| format!("{l}\n")).collect();
        if got.stdout != expected_out {
            failures.push(format!(
                "{name}: wrong output\n--- expected\n{expected_out}--- got\n{}",
                got.stdout
            ));
        } else if got.code != Some(want.exit) {
            failures.push(format!(
                "{name}: exit code {:?}, expected {}",
                got.code, want.exit
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// Every program that has no `app` or imports must generate C that clang accepts with the strict flags.
#[test]
fn checked_programs_generate_warning_free_c() {
    let Some(tools) = tools_or_skip(false) else {
        return;
    };
    let mut failures = Vec::new();
    let mut count = 0;
    for dir in ["tests/check/pass", "tests/run"] {
        for path in programs(dir) {
            let file = read_source(path.to_str().unwrap()).unwrap();
            if file.text.contains("\napp ")
                || file.text.starts_with("import")
                || file.text.contains("\nimport ")
            {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let c = match compile_to_c(&file, false) {
                Ok(c) => c,
                // Programs that use something the backend lacks (E0260) are not its concern yet.
                Err(d) if d.iter().all(|x| x.code == "E0260") => continue,
                Err(d) => {
                    failures.push(format!("{name}: {}", render_all(&d, &file)));
                    continue;
                }
            };
            let dir =
                std::env::temp_dir().join(format!("kiln-syntax-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let src = dir.join(format!("{name}.c"));
            std::fs::write(&src, &c).unwrap();
            let out = std::process::Command::new(&tools.clang)
                .args(toolchain::CFLAGS)
                .args(["-fsyntax-only"])
                .arg(&src)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            count += 1;
            if !out.status.success() {
                failures.push(format!("{name}: {}", String::from_utf8_lossy(&out.stderr)));
            }
        }
    }
    assert!(count >= 8, "only {count} programs were checked");
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}
