//! `kiln test`: builds the program's `@test` functions into a native program and runs each test
//! in a process of its own (ADR 0018).

use crate::compile_tests_in;
use crate::toolchain::{self, CBuild};
use kiln_diag::{Diagnostic, SourceFile};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const HOST_RUNTIME: &str = include_str!("../../../runtime/host/runtime.c");
const TIMEOUT: Duration = Duration::from_secs(10);

/// What one test did.
pub struct Outcome {
    pub name: String,
    /// `None` if it passed; otherwise what it printed and why it stopped.
    pub failure: Option<String>,
}

pub enum HostError {
    /// The program has errors.
    Program(Vec<Diagnostic>),
    /// Something about the machine: no clang, a C compile failure.
    Env(String),
}

/// Builds the tests of `file` in `dir` and returns the path of the native program.
pub fn build(
    file: &SourceFile,
    base: &Path,
    cb: &CBuild,
    dir: &Path,
) -> Result<PathBuf, HostError> {
    let c = compile_tests_in(file, base, cb).map_err(HostError::Program)?;
    let clang = toolchain::find_clang().ok_or_else(|| {
        HostError::Env(
            "kiln needs clang to run tests: `brew install llvm` or `apt install clang`".into(),
        )
    })?;
    let env = HostError::Env;
    std::fs::create_dir_all(dir)
        .map_err(|e| HostError::Env(format!("cannot make {}: {e}", dir.display())))?;
    let gen_c = toolchain::write_file(dir, "tests.c", &c).map_err(env)?;
    let rt = toolchain::write_file(dir, "host_runtime.c", HOST_RUNTIME).map_err(HostError::Env)?;
    let exe = dir.join("tests");
    let mut cmd = Command::new(clang);
    cmd.args(["-std=c11", "-O0", "-w"])
        .args(cb.includes.iter().map(|d| format!("-I{}", d.display())))
        .arg(&gen_c)
        .arg(&rt)
        .args(&cb.sources)
        .arg("-o")
        .arg(&exe);
    toolchain::run(&mut cmd, "clang (building the tests)").map_err(HostError::Env)?;
    Ok(exe)
}

/// Runs every test in the program and reports each.
pub fn run_all(exe: &Path) -> Result<Vec<Outcome>, String> {
    let list = Command::new(exe)
        .arg("--list")
        .output()
        .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    let names: Vec<String> = String::from_utf8_lossy(&list.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    let mut out = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        let failure = run_one(exe, i)?;
        out.push(Outcome { name, failure });
    }
    Ok(out)
}

fn run_one(exe: &Path, index: usize) -> Result<Option<String>, String> {
    let mut child = Command::new(exe)
        .arg(index.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Some(format!(
                    "did not finish within {} seconds",
                    TIMEOUT.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(None);
    }
    let mut why = String::from_utf8_lossy(&o.stderr).trim().to_string();
    if why.is_empty() {
        why = match o.status.code() {
            Some(c) => format!("exited with status {c}"),
            None => "was stopped by a signal".into(),
        };
    }
    let printed = String::from_utf8_lossy(&o.stdout);
    if !printed.trim().is_empty() {
        why = format!("{}\n{why}", printed.trim_end());
    }
    Ok(Some(why))
}

/// `kiln test --sim`: builds the tests for the emulated Cortex-M0, runs them all in one go in
/// QEMU and reports each. The image prints `test NAME` before each test, so after a panic the
/// last name printed is the one that failed, and the tests after it did not run.
pub fn run_sim(
    file: &SourceFile,
    base: &Path,
    cb: &CBuild,
    dir: &Path,
) -> Result<Vec<Outcome>, HostError> {
    let c = crate::compile_sim_tests_in(file, base, cb).map_err(HostError::Program)?;
    let tools = toolchain::find_tools().map_err(|m| HostError::Env(m.join("\n")))?;
    let elf = toolchain::build_elf_with(&tools, &c, dir, "tests", cb).map_err(HostError::Env)?;
    let run = toolchain::run_qemu(&tools, &elf, SIM_TIMEOUT).map_err(HostError::Env)?;
    Ok(sim_outcomes(&run.stdout, run.code))
}

const SIM_TIMEOUT: Duration = Duration::from_secs(30);

/// Turns the emulator's output into one outcome per test.
pub fn sim_outcomes(stdout: &str, code: Option<i32>) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    let mut detail: Vec<String> = Vec::new();
    for line in stdout.lines() {
        match line.strip_prefix("test ") {
            Some(name) => {
                out.push(Outcome {
                    name: name.to_string(),
                    failure: None,
                });
                detail.clear();
            }
            None => detail.push(line.to_string()),
        }
    }
    if code != Some(0) {
        let why = match code {
            None => format!("did not finish within {} seconds", SIM_TIMEOUT.as_secs()),
            Some(c) if detail.is_empty() => format!("stopped with status {c}"),
            Some(_) => detail.join("\n"),
        };
        match out.last_mut() {
            Some(last) => last.failure = Some(why),
            None => out.push(Outcome {
                name: "(start-up)".into(),
                failure: Some(why),
            }),
        }
    }
    out
}
