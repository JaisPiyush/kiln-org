# Kiln v0: verification plan

| | |
| --- | --- |
| Document | Verification plan and test procedures for Kiln v0 |
| Applies to | The `kiln-core` repository, branch `main`, commit recorded by the tester in the report (section 12) |
| Design reference | `docs/Kiln language design.md` (the "design"), sections: Christmas build plan, 5 Engineering constraints, 6 Expected behaviour, 7 Testing, 8 The v0 subset |
| Decision records | `docs/decisions/0001`–`0026` (all "Proposed": none has been accepted by the owner yet) |
| Written | 2026-12-15 |

## 1. Purpose and how to use this document

This document tells a verification team how to decide whether Kiln v0 is complete according to the design. It lists what v0 must do, how to test each requirement, what result counts as a pass, and which requirements cannot be tested yet because the feature or the test tooling does not exist. It is written so that someone who did not build Kiln can run every step.

**To test by hand in the Renode simulator, with no board, follow `docs/verification/renode-getting-started.md`:** a getting-started tutorial in which you write the programs yourself, plus a section on Embench benchmarks. It does not replace section 8 (the real board), but it checks the generated machine code, interrupts and timing first, and it is where to start. Read sections 2 and 3 first. Run section 5 (automated tests) and section 6 (installation and first run) before anything else, because they show quickly whether the build under test is sound. Sections 7 to 11 are the detailed test procedures. Section 12 is the report you hand back. **Section 4 is the honest list of places where the design asks for something that does not exist**: do not mark those requirements "failed", mark them "not implemented" so the owner can decide, and attach the evidence.

Status words used throughout:

| Word | Meaning |
| --- | --- |
| **Automated** | A test in the repository checks it; running it is enough |
| **Manual** | No automated test; a person runs the steps and records the result |
| **Hardware** | Needs a real Raspberry Pi Pico (and for some steps a debug probe or USB-serial adapter) |
| **Not implemented** | The design requires it; the repository has no feature or no test for it |

## 2. What "v0 complete" means

The design (Christmas build plan) defines v0 as:

> a compiler that emits C, imports C headers, generates registers from SVD, and blinks an LED plus prints over UART on a real RP2040 board, all driven by `kiln new` and `kiln run`.

Plus: it accepts an `app` block with tasks and `every` blocks; ownership checks, `shared` analysis, budgets and C++ wait for v1. The milestones, each with its own "done when" line in the design, are the acceptance criteria:

| ID | Milestone (design) | "Done when" |
| --- | --- | --- |
| M1 | Grammar and parser | 30 sample files parse |
| M2 | Type checker | Bad programs give one clear error each |
| M3 | C backend | A pure-computation program runs in QEMU and prints a result |
| M4 | Hardware imports | `import c` and `import svd` work; **blinky runs on the Pico using a plain `loop` and a busy-wait delay** |
| M5 | The kiln tool | A fresh project flashes in one command |
| M6 | Units, comptime, events | Blinky is the eight-line version from the syntax tour |
| M7 | Tests and write-up | `kiln test` on host with a mocked GPIO register; a README; a 60-second demo video |

The owner has said the **demo video (M7) and the hardware run are out of scope for the team that built the compiler**. This plan therefore describes the hardware run in full (section 8) so that the verification team can do it, and marks the video as not part of this verification.

## 3. Scope

### 3.1 In scope

- The Kiln compiler and tool (`kiln`): parse, check, comptime evaluation, C generation, build, run, test, format, explain.
- The v0 language subset (design section 8) and the hardware features around it: `import c`, `import svd`, units, `comptime`, `embed`, `every`, `@test`, `@export`, the board layer.
- Runtimes: QEMU (Cortex-M0 on the "microbit" machine), RP2040 start-up code and boot2, the host test runtime.
- The engineering constraints of design section 5 and the expected behaviour of section 6.

### 3.2 Out of scope (v1 or later per the design)

Ownership and move checking, `shared` state analysis, `on`, `after` and multiple tasks, generics and interfaces, C++ import, budgets as an analysis (see 4.2 for the one budget feature that exists), `kiln power`, hot patching, DMA ownership, a package registry, and any chip other than the RP2040.

### 3.3 Requirements that changed while v0 was built

Three places where the built compiler goes beyond or differs from the design text. Test them as built and record them; do not fail them.

1. **Pin reuse (E0412)** is implemented in v0. The design says the compiler accepts reuse until v1. The v0 check is a stop-gap (ADR 0019) that follows `if`/`when` branches and loops but not pins passed through variables.
2. **`Peripherals.take()`** exists only inside `@test` functions. The design does not say how tests obtain peripherals; this is an addition (ADR 0019).
3. **`[budget]`** in `kiln.toml` is enforced after linking (ADR 0024). The design lists budgets as a v1 analysis; the manifest key exists in the design's example.

## 4. Gaps between the design and the repository

These are facts about the repository at the time of writing, checked by search and by running the commands. Each is a candidate "not implemented" finding.

### 4.1 Verification tooling the design asks for and the repository lacks

| Design requirement | State |
| --- | --- |
| CI on GitHub Actions (PR checks, nightly) | **Not implemented.** There is no `.github/` folder |
| `cargo deny check` (licences) | **Not implemented.** No `deny.toml`. Do the audit in 11.1 by hand |
| `cargo xtask qemu`, `xtask hw`, `xtask bench` | **Not implemented.** No `xtask`. Use the plain commands in this document |
| `tests/hw/*.kn` hardware tests | **Not implemented.** Hardware steps are manual (section 8) |
| Fuzzing (`fuzz/`) | **Not implemented.** Use the ad-hoc robustness checks in 9.3 |
| Property tests for integer semantics (`crates/kiln-check/tests/int_props.rs`) | **Not implemented.** Integer behaviour is covered by example programs in `tests/run/` only; see 7.4 for the extra cases to run by hand |
| Benchmarks (`xtask bench`) | **Not implemented.** Section 10 gives the measurement commands and baselines |
| Snapshot tooling (`cargo insta`) | **Not implemented.** Codegen tests compare against files in `tests/codegen/` directly |
| Examples twice-built determinism in CI | Automated only for the blinky (`rp2040.rs`); the rest by section 9.1 |

### 4.2 Behaviour the design specifies and the compiler lacks

| Design requirement (section) | State |
| --- | --- |
| `--message-format json`, `docs/diagnostics-json.md` (6) | **Not implemented** |
| `--deny-warnings` (6) | **Not implemented.** The compiler has no warnings yet |
| `NO_COLOR` and colour only on a terminal (6) | **Not implemented.** Output is never coloured, so the rule holds vacuously |
| `KILN_BACKTRACE=1` and the internal-error report format (6) | **Partly.** An internal error exits 101; the report text is not specified in code. Test 9.3 |
| Environment-variable settings `KILN_*` (6) | **Partly.** Only tool locations (`KILN_CLANG`, `KILN_LLD`, `KILN_QEMU`, `KILN_PROBE_RS`, `KILN_BOOTSEL_DIR`, `KILN_SERIAL`) |
| Build modes `release-safe`, `release-fast`, `release-small` (Build modes) | **Not implemented.** The design itself says v0 builds `debug` only (ADR 0010). The size budget "in `release-small`" is therefore measured on the debug build; see 10.2 |
| `#line` directives so debuggers show Kiln source (5.6) | **Partly.** Directives are emitted; no debugger session test exists. Manual check 7.6 |
| Output only under `target/kiln/<profile>/` (6) | Automated for projects. Single-file builds write where `-o` says |
| Probe flashing and RTT (Probe access in v0) | **Not implemented** as the design describes (a Kiln-owned CMSIS-DAP v2 client, `kiln-probe`). `kiln run` copies a UF2 to the boot drive, or uses an installed `probe-rs` (ADR 0022); the board log is read from the probe's serial port (ADR 0026). RTT and `log.info` do not exist |
| Windows serial port (`COMn`) log reading | **Not implemented** |
| 125 MHz PLL setting (RP2040 v0.x) | **Not implemented** by design: v0 has one clock setting, 12 MHz from the crystal |

### 4.2a Known defects found while preparing the Renode guide

| Defect | Detail |
| --- | --- |
| `catch` result discarded | `f() catch e { println("x"); 0 }` as a statement generates C that fails `-Werror` (`variable 'kn_t4' set but not used`), so the program does not build. The design requires warning-clean C (5.3). Reproduce with a function returning `E!u8` and the call above in `main`. Workaround: use the value. A fix was written and then reverted at the owner's request; re-apply it if wanted (add `(void)tmp;` after the catch lowering in `crates/kiln-codegen-c/src/exprs.rs`). |

### 4.3 Never run on hardware

Nothing in this repository has run on a Raspberry Pi Pico. The XOSC start-up, UART baud divisors, SysTick timing, boot2 and the flash image are checked only by build tests, by disassembly, and by QEMU (which has no RP2040 model, so the RP2040 start-up code itself is never emulated). Section 8 is the first real test of all of these. The Renode guide (`renode-getting-started.md`) runs the same machine code on a simulated Cortex-M0+ with a hand-described RP2040: it checks program logic, interrupts and simulated-time behaviour, but its clock and pin blocks are stand-ins, so it cannot replace the board run. Renode 1.17.1 ships no Pico model; the guide has you write a minimal one.

## 5. Quick start for the verification team

### 5.1 Machine and tools

| Tool | Needed for | Notes |
| --- | --- | --- |
| Rust (stable, edition 2024) | building `kiln` | `cargo build --release` |
| clang 17 or newer | C compile, `import c` (libclang) | Records show clang 23.1.7 on macOS (Homebrew LLVM). Version 17 is the floor in the design |
| lld (`ld.lld`) | linking | |
| `qemu-system-arm` | QEMU run tests | Machine `microbit` |
| libclang shared library | `import c` | Loaded at run time |
| Raspberry Pi Pico | section 8 | Plus a USB cable |
| Second Pico with debugprobe firmware, or a 3.3 V USB-serial adapter | UART log (8.4) | |
| Stopwatch or a camera | LED timing (8.3) | |

Environment variables you may need: `KILN_CLANG`, `KILN_LLD`, `KILN_QEMU` (tool paths), `KILN_BOOTSEL_DIR` (boot drive path), `KILN_SERIAL` (serial device).

### 5.2 Build the tool

```sh
cd kiln-core
cargo build --release          # target/release/kiln
export PATH="$PWD/target/release:$PATH"
```

### 5.3 The whole automated suite

```sh
KILN_REQUIRE_TOOLS=1 cargo test          # a missing tool FAILS instead of skipping
cargo clippy --all-targets               # must print no warnings
cargo fmt --check
```

**Pass:** 131 tests pass, 0 fail (count at the time of writing; it grows). With `KILN_REQUIRE_TOOLS` unset, tests that need clang, lld, QEMU or libclang print "SKIPPED" and pass: a green run without the variable proves nothing about those layers. Always set it.

Record the output summary in the report.

## 6. Traceability: design requirement to test

IDs below are used in the report. "Where" points to a section of this document and, for automated tests, the test location.

### 6.1 Milestones

| Req | Test IDs | Status |
| --- | --- | --- |
| M1 parser, 30 samples | P-01 | Automated (32 files in `tests/parse/`) |
| M2 one clear error each | C-01 to C-06 | Automated (117 files in `tests/check/`, 22 in `tests/ui/`) |
| M3 QEMU pure computation | R-01 | Automated (21 programs in `tests/run/`) |
| M4 `import c`, `import svd` | H-01 to H-06 | Automated; hardware blinky is HW-02 |
| M5 fresh project flashes in one command | T-01 to T-06, HW-01 to HW-03 | Automated (build) and Hardware (flash) |
| M6 eight-line blinky | L-01, HW-02 | Automated (build, size) and Hardware |
| M7 `kiln test` with mocked GPIO | HT-01 to HT-07 | Automated |
| M7 README | DOC-01 | Manual |
| M7 demo video | — | Out of scope for this verification |

### 6.2 Engineering constraints (design section 5)

| Req | Test IDs | Status |
| --- | --- | --- |
| Freestanding C, only `memcpy`/`memset`/`memmove` | G-01 | Automated (compile flags) + Manual (symbol check) |
| No undefined behaviour | G-02 | Manual (sanitiser run) |
| Warning-clean at `-Wall -Wextra -Wconversion -Werror` | G-03 | Automated |
| No reliance on struct layout | G-04 | Manual review |
| Volatile register access, one access per Kiln access | G-05 | Automated + Manual (disassembly) |
| Readable, traceable C with `#line` | G-06 | Manual |
| Size budgets | B-01, B-02 (10.2) | Automated (flash) and Manual (RAM) |
| Compile-time budgets | B-03 build time (10.3), B-04 parse time (10.1) | Manual (commands in section 10) |
| Determinism | D-02 to D-04 | Automated (blinky) and Manual |
| Robustness: no panic/hang, nesting 256 | RB-01 to RB-06 | Automated (nesting, corpus) and Manual (no fuzzer) |
| Offline compiler | RB-07 | Manual |
| Portability (Linux, macOS, Windows) | PT-01 to PT-03 | Manual; only macOS has been exercised |
| Only clang and lld are run by the compiler | PT-04 | Manual |

### 6.3 Expected behaviour (design section 6)

| Req | Test IDs | Status |
| --- | --- | --- |
| Exit codes 0, 1, 2, 3, 101 | X-01 to X-06 | Automated (partly) and Manual |
| Diagnostic content and rules | DG-01 to DG-08 | Automated (UI tests) and Manual |
| `kiln explain` | DG-09 | Automated (`explain.rs`) |
| Output goes to the right stream | OF-01, OF-02 | Manual |
| Files only under `target/` | OF-03 | Automated |
| `kiln fmt` idempotent, refuses unparsable files | F-01 to F-04 | Automated |

### 6.4 The v0 subset (design section 8)

Every row of the subset table has a test group in section 7.

## 7. Functional test procedures

Unless stated otherwise, run from the `kiln-core` directory with `kiln` on the path. A *pass* in an automated group means every test in the group passes under `KILN_REQUIRE_TOOLS=1 cargo test`.

### 7.1 Lexer and parser (M1)

| ID | Procedure | Pass |
| --- | --- | --- |
| P-01 | `cargo test -p kiln-syntax` | All pass. `tests/parse/` holds 32 sample files; the parser tests assert each parses to its expected tree |
| P-02 | `kiln parse --ast tests/parse/<any>.kn` | A readable tree, exit 0 |
| P-03 | For each grammar rule in design section 2–6, find a parse test that accepts it and one that rejects it with a clear error (design testing rule 2) | List any rule with no test as a finding |
| P-04 | Feed a file with CRLF line endings (convert a sample with `unix2dos`) to `kiln check` | Same result as LF; no "unexpected character" |
| P-05 | Features that are post-v0 (for example `interface`, `on`, `select`) | One error with code E0250 saying "not supported in v0 yet", not a syntax error. The design: "report 'not supported in v0' rather than a syntax error" |
| P-06 | More than 50 errors in a file | The stage stops after 50 and prints how many more it found (design section 6) |

### 7.2 Type checker (M2)

`cargo test -p kiln-check` runs 117 check files and the error-docs consistency tests.

| ID | Procedure | Pass |
| --- | --- | --- |
| C-01 | Run every file in `tests/check/fail/` with `kiln check`; each has `//~ ERROR Exxxx` on the line the error should point at | Each gives exactly the expected code on that line, exit 1 |
| C-02 | Run every file in `tests/check/pass/` with `kiln check` | No output, exit 0 |
| C-03 | Pick five programs with two mistakes that depend on one another (for example a misspelt name used twice) | One root cause gives one error; dependants are suppressed |
| C-04 | Integer widths: `u1`…`u64`, `i1`…`i64`; mixing widths without a cast | E0302 or the relevant type error; casts with `as` accepted |
| C-05 | Optionals `T?` with `?:` and `?.`; error unions `E!T` with `try` and `catch`; `inout` with `&x` | Accepted when used correctly, one clear error when not |
| C-06 | Methods and `mut fun`; a `val` struct calling a `mut fun` | Error naming the struct and the method |

### 7.3 C backend and QEMU runs (M3)

| ID | Procedure | Pass |
| --- | --- | --- |
| R-01 | `KILN_REQUIRE_TOOLS=1 cargo test -p kiln-cli --test run` | All 21 programs in `tests/run/` produce the output in their `// expect-stdout:` lines and exit 0 (or the panic status the file expects) |
| R-02 | `kiln run tests/run/hello.kn` by hand | Prints the expected text; exit 0 |
| R-03 | `kiln emit-c tests/run/primes_fib.kn` | Readable C11, one function per Kiln function named `kn_…` |
| R-04 | Panics: run `tests/run/bounds_panics.kn`, `division_by_zero.kn`, `overflow_panics.kn` | The text `panic: …` is printed and the exit status is non-zero |
| R-05 | `defer` and `errdefer` ordering: `tests/run/defer_loops.kn`, `errors_defer.kn` | Output order matches the expectation lines |

### 7.4 Integer semantics (highest-risk area per the design)

The design asks for property tests against a reference model for every width 1–64. They do not exist (see 4.1). Until they do, run these by hand and compare with a calculator or a short Python script. Write each as a small `.kn` program with `println` and run it with `kiln run`.

| ID | Case | Expected |
| --- | --- | --- |
| I-01 | `u8` 250 + 10 | panic (overflow), not 4 |
| I-02 | `a +\| b` (saturating) with `u8` 250, 10 | 255 |
| I-03 | `a -\| b` with `u8` 0, 1 | 0 |
| I-04 | wrapping add with `u8` 250, 10 | 4 |
| I-05 | `i8` -128 negated, `i8` -128 / -1 | panic, not wrap |
| I-06 | `u7`: 100 + 27 | 127; +1 more panics; the stored value is masked |
| I-07 | casts: `300 as u8`, `-1 as u32`, `u64` max as `i64` | wrap per the design's cast rules; compare with the spec text |
| I-08 | shifts: shift by ≥ width, by negative | panic or defined result per design section 6; record the actual behaviour |
| I-09 | `i64` min / -1, `% 0` | panic |
| I-10 | Division and remainder signs for negative operands | match C99 truncation: -7 / 2 = -3, -7 % 2 = -1 |

Report any case where the behaviour differs from the design text, with the program.

### 7.5 `import c` (M4)

| ID | Procedure | Pass |
| --- | --- | --- |
| H-01 | `cargo test -p kiln-cimport` | All pass (functions, structs, enums, opaque types, `#define` integers, missing header is an error not a crash) |
| H-02 | `KILN_REQUIRE_TOOLS=1 cargo test -p kiln-cli --test run c_import` or run `tests/run/c_import.kn` | Prints the expected output; the C file is built and linked |
| H-03 | A header that does not exist | An error at the `import`, exit 1; no crash |
| H-04 | A project with `[c] sources`, `include`, `defines` in `kiln.toml` | The C file is compiled and linked; its `#define` reaches both the C compiler and libclang (`project_c_sources_are_built_and_linked`) |

### 7.6 `import svd` and registers (M4)

| ID | Procedure | Pass |
| --- | --- | --- |
| H-05 | `cargo test -p kiln-svd` | The RP2040 SVD (`chips/rp2040/RP2040.svd`) parses; peripherals and registers found |
| H-06 | `tests/run/registers.kn` and `tests/check/` register tests | `read()`, `write`, `modify`, `clear` type-check; a write-only register's `read()` is E0361; an unknown field is an error with the nearest names |
| H-07 | `kiln emit-c` on a program that writes a register | Exactly one volatile load or store per Kiln access; the address matches the SVD; no merged or split accesses |
| H-08 | `// manual` Disassemble `blinky` (`llvm-objdump -d out.elf`) and find the register accesses | One `str`/`ldr` per access at the right address |
| H-09 | Debugger line mapping (`#line`): open `kiln emit-c` output and confirm `#line N "file.kn"` precedes each function body, and step through in `lldb` if a probe or QEMU gdb stub is available | Lines map back to the `.kn` file. If no debugger session is possible, record "not checked" |

### 7.7 Units, `comptime`, `embed`, `every` (M6)

| ID | Procedure | Pass |
| --- | --- | --- |
| L-02 | `tests/run/units.kn` | Output `500000 500 2000000`, `3300 100 48000000`, `1500000 2 true`, `3300 115200 4096`, `330 3000 3300` |
| L-03 | `delay(500)` | Error E0302 (a bare number is not a `Duration`) |
| L-04 | Mixed units and Ohm's law: `3.3.V / 10.kOhm`, `500.ms + 1.s`, `1.s + 1.Hz` | Current of 330 µA; 1 500 ms; the last is E0371 |
| L-05 | `tests/run/comptime.kn` | Prints the CRC-32 of "123456789", 3421780262; the table is a `static const` in the generated C |
| L-06 | `comptime` errors: overflow, a run-time value inside `comptime` | E0381 / E0380 in `tests/codegen/fail/` |
| L-07 | `embed("assets/blob.bin")`, missing file, file over 1 MiB | Bytes appear as a `static const` array; missing file E0390 |
| L-08 | `tests/run/every.kn` | Output order: start, fast 1, fast 2, slow, done 5, repeated 3 times with the same result |
| L-09 | `every` with a non-constant or non-time interval, or a statement after an `every` | E0391 |
| L-01 | `examples/blinky.kn` is the eight-line version | Compare with the design's syntax tour: `import board.rp2040.Peripherals`, `app Blinky`, `task main(p: Peripherals)`, `p.GP25.into_output()`, `every 500.ms { led.toggle() }` |

### 7.8 Board layer and pins

| ID | Procedure | Pass |
| --- | --- | --- |
| BD-01 | `tests/check/pass/board_pins.kn`, `board_pins_branches.kn` | Accepted |
| BD-02 | `tests/check/fail/pin_*.kn` | E0394 (unknown pin/member), E0395 (method does not fit mode), E0396 (`take()` outside `@test`), E0398 (`into_alt`), E0412 (pin reuse) |
| BD-03 | A pin toggled before `into_output()` | E0395 |
| BD-04 | Project with `[target] board = "rp2040-pico"` and `import board.{Peripherals, LED}`; use `p.LED` and `p.GP25` together | `p.LED` is GP25; taking both is E0412 (tests in `project.rs`) |
| BD-05 | A board name that does not exist in the board file | E0394 listing the names the board has |
| BD-06 | Both `board` and `chip` in `kiln.toml` | Exit 2 with "set target.board or target.chip, not both" |
| BD-07 | A clock request other than 12 MHz in a board file | An error listing the supported setting |
| BD-08 | Known limitation: a pin passed through a variable or function parameter, then reused | Not detected in v0 (record as a known gap) |

### 7.9 `@export`

| ID | Procedure | Pass |
| --- | --- | --- |
| EX-01 | `cargo test -p kiln-cli --test project -- exported` | A C file calls three exports (slice, integer, `bool`) and gets 1052 |
| EX-02 | `kiln build file.kn --emit-header` | `file.h` has an include guard, `stdint.h`, `stdbool.h`, one prototype per export; a slice is `const T *p, uint32_t p_len` |
| EX-03 | `@export` on a function with a struct or `inout` parameter | E0397 |

### 7.10 `kiln test` (M7)

| ID | Procedure | Pass |
| --- | --- | --- |
| HT-01 | `kiln test tests/host/gpio.kn` | `4 passed, 0 failed`, exit 0 |
| HT-02 | `kiln test tests/host/register_log.kn` | `5 passed, 0 failed` (order, counts, reset values, reads) |
| HT-03 | `kiln test tests/host/wrong_order.kn` | Exit 1 and the failing test named |
| HT-04 | `kiln test tests/host/failing.kn` | One test `FAILED`, its output and the panic message shown, exit 1 |
| HT-05 | `kiln test tests/host/alt_pin.kn` | `3 passed, 0 failed` |
| HT-06 | `kiln test --sim tests/sim/passing.kn` and `failing.kn` | 3 pass; the second names `second_fails` and does not list `third_never_runs` |
| HT-07 | `kiln test examples/blinky.kn` | `2 passed`, and the same file still builds for the Pico without the tests in the image |
| HT-08 | Test files must not need hardware (design testing rule 6) | `kiln test` passes on a machine with no board attached |
| HT-09 | `@test` with a parameter or a return value | E0392 |
| HT-10 | Millisecond-scale: time `kiln test tests/host/gpio.kn` | The design says "in milliseconds"; record the wall time (see 10.5) |

### 7.11 Formatter

| ID | Procedure | Pass |
| --- | --- | --- |
| F-01 | `cargo test -p kiln-fmt` | All pass, including the corpus test |
| F-02 | `kiln fmt file.kn` twice | The second run changes nothing (idempotent) |
| F-03 | `kiln fmt --check` on a mis-formatted file | Exit 1, file untouched |
| F-04 | `kiln fmt` on a file that does not parse | Reported, file untouched |
| F-05 | `kiln fmt` changes only whitespace and line breaks | The token sequence is identical (the formatter has a safety net; try it on every file under `tests/` and `examples/`) |

### 7.12 Project commands

| ID | Procedure | Pass |
| --- | --- | --- |
| T-01 | `kiln new demo --board rp2040`; `cd demo; kiln build` | `kiln.toml`, `src/main.kn`, `.gitignore` created; `target/kiln/debug/demo.elf` and `.uf2` built; the UF2 length is a multiple of 512 |
| T-02 | `kiln new demo2 --board qemu; kiln run` | Prints `hello from kiln`, exit 0 |
| T-03 | `kiln new demo` again | Refuses: the folder exists |
| T-04 | `kiln check` in a project; `kiln fmt` in a project | Work without arguments |
| T-05 | `[budget] flash = "512 B"` on the blinky project | `kiln build` exits 1: "the program uses N bytes of flash, over the budget of 512 bytes" |
| T-06 | Bad `kiln.toml`: unknown key, bad size, missing target | Exit 2, the message names the key |
| T-07 | `kiln build` in a project with `@export` | `target/kiln/debug/<name>.h` is written |
| T-08 | `kiln explain E0412`; `kiln explain E9999` | The page prints on stdout; the unknown code exits 1 |
| T-09 | Run `kiln` from a subfolder of a project | It finds `kiln.toml` in a parent |

### 7.13 Documentation

| ID | Procedure | Pass |
| --- | --- | --- |
| DOC-01 | Follow `README.md` from a clean checkout, typing each command | Each command works as written; nothing in the "What works" table is false; the "What does not work yet" list is true |
| DOC-02 | `cargo test -p kiln-check --test docs` | Every error code has a page and a `.kn` test; every page has `## Example` and `## Fix`; every ADR is in the index |
| DOC-03 | Read `docs/hardware.md` against section 8 of this plan | Report any statement that is out of date or that the hardware run proved wrong (the file was brought up to date with ADR 0022 and 0026 on 2026-12-15, before any hardware run) |

## 8. Hardware verification (the v0 milestone)

This is the milestone the design calls "worth celebrating". Nothing here has been run before. **If any step fails, stop and report; do not skip ahead**, because later steps depend on the earlier ones. Keep every artefact: the UF2/ELF, photos or video, serial logs.

### 8.1 Equipment

- Raspberry Pi Pico (RP2040, W25Q080 flash), USB cable. Record the board's revision and any marking.
- For logs: a second Pico running the debugprobe firmware (`tools/debugprobe.uf2` is named in the design but is **not in the repository**; use the Raspberry Pi release), or a 3.3 V USB-serial adapter. Wire adapter RX to GP0 (pin 1), TX to GP1 (pin 2), ground to any ground pin.
- A stopwatch accurate to 0.1 s, or a phone camera with a visible clock, or a logic analyser or oscilloscope probe on GP25 for the best timing evidence.

### 8.2 HW-01: build and image inspection

```sh
kiln new blinky --board rp2040 && cd blinky && kiln build
ls -l target/kiln/debug/blinky.uf2
```

| Check | Pass |
| --- | --- |
| UF2 exists, size a multiple of 512 | yes |
| Flash use | at most 1536 bytes including boot2 (the design budget). Baseline measured 616 |
| RAM use excluding stack | at most 256 bytes. Baseline measured 12 |
| `llvm-objdump -s -j .boot2 blinky.elf` | 256 bytes at `0x10000000`; the last four bytes are the CRC-32 (MPEG-2 variant) of the first 252 |
| Vector table at `0x10000100` | word 0 = initial stack pointer in `0x20000000`–`0x20042000`; word 1 = reset handler address with bit 0 set |
| Rebuild in another directory | `cmp` shows the ELF and UF2 identical |

Cross-check the boot2 checksum against the Raspberry Pi SDK's `pad_checksum` output for the same boot2 binary if the SDK is available; the Kiln builds its own copy (the design's "assembled on every build").

### 8.3 HW-02: blinky runs (M4 and M6 milestone)

1. Hold BOOTSEL, plug the Pico in. A drive `RPI-RP2` appears. Record whether it does. If it does not, the board or cable is at fault.
2. Run `kiln run` in the project. Expected message: `flashed …blinky.uf2; the board restarts by itself`. Alternatively copy the UF2 by hand.
3. Observe the LED.

| Check | Pass |
| --- | --- |
| LED starts to blink without a power cycle | yes |
| Blink period is 1.0 s (on 500 ms, off 500 ms) | the average over 60 blinks is within ±1% (±0.6 s over a minute) |
| The rate does not drift over 10 minutes | within ±1% |
| After unplug and replug (not BOOTSEL), the program starts again | yes (the program is in flash) |

What a failure suggests: no drive → hardware. Drive appears but no blink → boot2 (checksum, flash chip), the vector table, the reset handler, the XOSC start-up wait, or the GPIO set-up. Blinks at a wrong rate → the clock set-up: the SysTick reload assumes a 12 MHz core clock (`KN_CPU_HZ`); a rate of about 6× slower or 12× faster means the core is on the ring oscillator or the wrong divider. Record the measured period; I can compute which assumption broke.

### 8.4 HW-03: `println` over UART0

Program (`src/main.kn`):

```kotlin
fun main() {
    println("hello from kiln")
    var n: u32 = 0
    loop {
        println("tick {n}")
        n += 1
        delay(1.s)
    }
}
```

Open a terminal on the serial device at 115200 baud, 8 data bits, no parity, 1 stop bit (`screen`, `minicom`, or `kiln run` itself when a debugprobe is attached).

| Check | Pass |
| --- | --- |
| `hello from kiln` appears, exactly | yes |
| Lines end `\r\n` | yes (the runtime sends CR LF) |
| `tick 0`, `tick 1`, … at intervals of 1 s | within ±1% over 100 ticks |
| No corrupt characters over 10 000 characters | none |
| The text for `println` of a `bool`, a negative number, a `u64` | as the language defines |
| A panic (`val a = [1,2,3]` indexed at 5) | prints `panic: …`, then the program stops; the LED/UART go quiet |

If you see garbage, record the characters: the baud divisor (IBRD 6, FBRD 33 from a 12 MHz clock) or the clock itself is wrong. If there is nothing at all, check the wiring, then whether the crystal started.

### 8.5 HW-04: timer accuracy (design: "a hardware test times 10 s … against the host clock")

Run the `every` program below and measure with a logic analyser or by counting the UART lines against the host clock over at least 10 minutes:

```kotlin
import board.rp2040.Peripherals

app T {
    task main(p: Peripherals) {
        var n: u32 = 0
        every 1.s { println("{n}"); n += 1 }
    }
}
```

| Check | Pass |
| --- | --- |
| 600 lines arrive in 600 s | within ±0.5% (the crystal is typically ±30 ppm; a larger error means a wrong clock assumption) |
| `delay(10.s)` | measured 10 s ± 0.5% |

### 8.6 HW-05: pins and registers

| Check | Procedure | Pass |
| --- | --- | --- |
| Output toggles | Probe GP25 with a scope | A 1 Hz square wave, 3.3 V, 50% duty |
| Input reads | Connect GP15 to ground / 3.3 V, then run a program printing `p.GP15.into_input().is_high()` | `false` with ground, `true` with 3.3 V (note: no pull-ups in v0; a floating pin reads unpredictably) |
| `into_alt(2)` on GP0 and GP1 | After the call the UART still works (FUNCSEL 2) | UART text continues |
| Two pins at once | Blink GP25 and GP16 with an LED on GP16 | Both toggle independently |

### 8.7 HW-06: flashing paths

| Path | Procedure | Pass |
| --- | --- | --- |
| Boot drive, macOS | `kiln run` with the Pico in BOOTSEL | Drive found under `/Volumes`, UF2 copied |
| Boot drive, Linux | Same; drive under `/media/$USER` or `/run/media/$USER` | Found and copied |
| Boot drive, Windows | Same; drive letter D–Z | Found and copied (untested anywhere) |
| `KILN_BOOTSEL_DIR` | Set it to the mount point | Used first |
| No board | Run with nothing attached | Three-line help, exit 3 |
| `probe-rs` installed with a debugprobe | `kiln run` | Flashes over SWD and streams its log; exit 0 on success (the design's own client is not built; this uses the installed tool) |

### 8.8 HW-07: soak and robustness

- Run the blinky for 24 hours; the LED must still blink at the right rate.
- Power-cycle 20 times; it must start every time.
- Run it on a second, different Pico. Boot2 for the W25Q080 is not correct for every board; record the flash chip printed on each board.

### 8.9 HW-08: demo (optional, not part of verification)

The design wants a 60-second video of `kiln new` to a blinking LED. It is outside this plan. If the team records it, time the whole route from `kiln new` to a blinking LED and report the figure: the design's target is a blinking LED within five minutes of installing.

## 9. Compiler contracts (design sections 5 and 6)

### 9.1 Determinism

| ID | Procedure | Pass |
| --- | --- | --- |
| D-02 | Build `examples/blinky.kn` for the Pico into two different directories | `cmp` of ELF and UF2: identical |
| D-03 | Do the same for every file in `tests/run/` (`kiln build f.kn -o /tmp/a/f` and `/tmp/b/f`) from different working directories | All identical. The ELF/C contain no path or timestamp: `strings` finds none |
| D-04 | `kiln emit-c` twice | Byte-identical |
| D-05 | Run with a different `HOME`, locale and time zone | Same output |

### 9.2 Generated C quality

| ID | Procedure | Pass |
| --- | --- | --- |
| G-01 | Compile the generated C of every `tests/run/*.kn` with `-ffreestanding -nostdlib`; list undefined symbols with `llvm-nm -u` | Only `memcpy`, `memset`, `memmove` and the runtime's `kn_*` hooks |
| G-02 | Compile the generated C of several programs with `-fsanitize=undefined` for the host (clang) and run with `kiln test` on programs that use integers | No sanitiser reports. Signed overflow in particular |
| G-03 | `-std=c11 -Wall -Wextra -Wconversion -Werror` on every generated file with clang 17 and the newest available | Zero warnings. (`cargo test` does this for each test program; repeat on both compilers) |
| G-04 | Search generated C for casts between pointer types used to read struct layouts | None for user-visible structs |
| G-05 | Every register access in `emit-c` is `(*(volatile uintN_t *)ADDR)` | Yes |
| G-06 | Read a generated file of 50 lines: does the C read like the Kiln? | Names `kn_<module>_<name>`, `#line` present, no unexplained temporaries |

### 9.3 Robustness

| ID | Procedure | Pass |
| --- | --- | --- |
| RB-01 | `kiln check` a file with 300 nested `{` | A normal error E0102, exit 1, no stack overflow (automated test `deeply_nested_programs_do_not_overflow_the_stack`) |
| RB-02 | `kiln check` an empty file; a file with only comments; a file with a NUL byte or invalid UTF-8 | Clean error or success; never a panic |
| RB-03 | Truncate every file in `tests/parse/` at 50 random points; run `kiln check` on each | Never a panic, hang (use `timeout 5`) or exit 101 |
| RB-04 | `kiln check` on a 1 MB file of random printable text | Finishes in a bounded time with errors |
| RB-05 | Mutate samples (swap tokens, delete a character) 10 000 times with a script | No exit 101, no hang |
| RB-06 | The design asks for fuzzing (60 s per PR, 1 h nightly): none exists | Run RB-05 as a substitute, and file the absence as a finding |
| RB-07 | Offline: run the whole suite with networking off (airplane mode or `unshare -n`) | Everything passes (the compiler never uses the network) |
| RB-08 | Internal error: there is no known input that triggers one. If you find one, it must exit 101 and print the version, stage and input file | |

### 9.4 Exit codes (design section 6)

| ID | Procedure | Expected exit |
| --- | --- | --- |
| X-01 | `kiln check good.kn` | 0 |
| X-02 | `kiln check bad.kn`; a failing `kiln test`; budget exceeded | 1 |
| X-03 | `kiln nonsense`; `kiln.toml` with an unknown key | 2 |
| X-04 | Run `kiln build` on a machine (or container) with no clang: `kiln` also looks in `/opt/homebrew/opt/llvm/bin`, `/usr/local/opt/llvm/bin` and `/usr/lib/llvm-18/bin`, so setting `KILN_CLANG` to a bad path is not enough on a machine that has clang | 3 with a message saying how to install it |
| X-05 | `kiln run f.kn` with QEMU not installed | 3 and a message naming the package to install |
| X-06 | A program that panics under `kiln run` | the program's status (101 on the host runtime) |

### 9.5 Diagnostics (design section 6)

| ID | Check |
| --- | --- |
| DG-01 | Every error shows a code, a primary span with line and column, and a one-line message |
| DG-02 | Where possible a `help:` line says what to do |
| DG-03 | Messages name the user's things (`GP25`, `uart`), not internal type or crate names. Search the output of all `tests/ui` and `tests/check/fail` programs for `Ty::`, `kiln_`, `Ident`, `ExprId` |
| DG-04 | One root cause gives one error (see C-03) |
| DG-05 | The two-site error in the design's example ("PA2 moved into uart here / used again here") — v0 shows one span for E0412; record whether the first use is named. This is a known gap |
| DG-06 | Diagnostic output goes to stderr; `kiln explain` to stdout. `kiln check bad.kn >/dev/null` still shows the errors |
| DG-07 | No colour codes in the output with `NO_COLOR` set or when piped |
| DG-08 | Run `cargo test -p kiln-check --test docs`: every code has a page, an example, a fix and a test |
| DG-09 | `cargo test -p kiln-cli --test explain`; `kiln explain E0001` through every code in `docs/errors/README.md` prints a page |
| DG-10 | `--message-format json` | Not implemented |

### 9.6 Output and files

| ID | Check | Pass |
| --- | --- | --- |
| OF-01 | Human output to stderr, machine output (`explain`, `emit-c`) to stdout | yes |
| OF-02 | `kiln build` in a project | Only `target/` is written; `src/` is untouched (the `top` listing in `a_new_project_loads_and_builds_for_the_pico`) |
| OF-03 | `kiln fmt` is the only command that changes `src/` | yes |

## 10. Benchmarks

None of the design's benchmark commands exist (`xtask bench`). Use these; run each five times, discard the first, and report the median. State the machine (CPU, RAM, OS). **Baselines are from the development laptop (macOS, Apple Silicon) on 2026-12-15 with a release build** and are for orientation only: your machine decides the verdict.

### 10.1 Parse speed (B-04)

```sh
python3 - <<'EOF' > /tmp/big.kn
for i in range(1250):
    print(f"fun f{i}(a: u32, b: u32): u32 {{\n    val c = a + b * {i}\n    if c > 10 {{\n        return c - 1\n    }}\n    return c\n}}\n")
print("fun main() {\n}")
EOF
wc -l /tmp/big.kn
time kiln parse /tmp/big.kn > /dev/null
```

| Budget (design) | Baseline | Pass |
| --- | --- | --- |
| 10 000 lines < 20 ms | 6 ms | median < 20 ms |

### 10.2 Size of blinky (B-01 flash, B-02 RAM)

Measured on the debug build (v0 has no `release-small`).

| Measure | Budget | Baseline | Pass |
| --- | --- | --- |
| Flash including boot2 | ≤ 1.5 KB (1536 B) | 616 B | ≤ 1536 |
| Static RAM excluding stack | ≤ 256 B | 12 B | ≤ 256 |

Compute them from the ELF's loadable segments: flash is the sum of file sizes of segments with a physical address below `0x20000000`; RAM is the sum of memory sizes of segments with a virtual address at or above it. Or run `kiln build` with `[budget] flash = "1.5 KB"` and `ram = "256 B"` in `kiln.toml`: the build fails if either is exceeded. (Repeat after any compiler change; the existing automated size test covers flash only.)

### 10.3 Cold build of blinky (B-03)

```sh
rm -rf target
time kiln build        # in the blinky project
```

| Budget | Baseline | Pass |
| --- | --- | --- |
| Whole `kiln build` < 1 s; Kiln's own part < 100 ms | 0.42 s total | total < 1 s |

To split the compiler time from clang/lld time: `time kiln check` for the Kiln part (baseline 8 ms on 10 000 lines).

### 10.4 Check speed

```sh
time kiln check /tmp/big.kn
```

Design target (v1): 50 000 lines < 200 ms. Generate five times the file above. Baseline 8 ms for 10 000 lines. Record the figure; not a v0 gate.

### 10.5 Test runner speed

```sh
time kiln test tests/host/gpio.kn
```

The design says host tests run "in milliseconds". The runner compiles C with clang and runs one process per test, so the figure is dominated by the compile. Baseline: 0.34 s for four tests. Record it. If the owner wants milliseconds, a cached build is needed.

### 10.6 Code speed (design: output speed matches C)

The Embench route, with instruction counts from Renode, is in `renode-getting-started.md` section 8; it also explains the licence issue (Embench is GPL-3.0, so ports must not be committed here) and why v0 results are not a fair verdict on speed (debug mode only, checks always on).


The design claims "output speed matches C". No benchmark exists. Write the same CRC-32 or prime sieve in hand-written C and in Kiln, compile both with the same clang flags for the host, and compare run times over 10⁷ iterations. Report the ratio: a ratio near 1.0 supports the claim; checks that Kiln adds (bounds and overflow checks in debug) will make the Kiln version slower, so report separately with checks on.

## 11. Portability and dependencies

### 11.1 Licences (design: MIT, Apache, BSD, Zlib, ISC only)

`cargo deny` is not configured. Do it by hand:

```sh
cargo metadata --format-version 1 | python3 -c "
import json,sys,collections
m=json.load(sys.stdin)
c=collections.Counter(p['license'] for p in m['packages'])
for k,v in sorted(c.items(), key=lambda x:str(x[0])): print(v,k)"
```

**Pass:** every entry is MIT, Apache-2.0, BSD, Zlib, ISC (possibly in an `OR` with something else), or Unicode-3.0 for data tables. At the time of writing the tree contained no MPL or GPL dependency. `unescaper` is `MIT OR GPL-3.0-only`, which is fine because MIT is an option. **Record any new entry.** Also confirm `libc` (added for the serial port) and that `probe-rs` and `serialport` are not in `Cargo.lock`.

### 11.2 Platforms

| ID | Procedure | Status |
| --- | --- | --- |
| PT-01 | The full suite on Linux (x86-64 and ARM64) | Never run. Run section 5.3 |
| PT-02 | The full suite on macOS | Run on the development machine (Apple Silicon) only |
| PT-03 | The full suite on Windows with PowerShell, LLVM and QEMU from their installers | Never run. Expect failures: serial reading is unix-only; boot-drive search uses `D:\`–`Z:\`; check path handling (`std::path` everywhere), `\r\n` sources, and any hard-coded `/` |
| PT-04 | Run `strace -f -e execve kiln build …` (Linux) or `dtruss` (macOS) | Only clang, lld (and `ld.lld`), QEMU when running, `probe-rs` if installed. No other program |
| PT-05 | Run with a path containing spaces and non-ASCII characters | Works |

## 12. Reporting and exit criteria

### 12.1 Environment record (fill in once)

| Item | Value |
| --- | --- |
| Commit (`git rev-parse HEAD`) | |
| `kiln` build (release/debug) | |
| OS and version | |
| CPU | |
| clang version | |
| lld version | |
| QEMU version | |
| Rust version | |
| Pico board revision and flash chip | |
| Probe or USB-serial adapter | |

### 12.2 Result table

One row per test ID. Columns: ID, status (**Pass**, **Fail**, **Not run**, **Not implemented**, **Known gap**), evidence (log file, photo, measurement), notes.

### 12.3 Defect report template

```
Title:
Test ID:
Commit:
Environment:
Steps to reproduce (exact commands and files):
Expected (cite design section):
Actual (paste output):
Severity: blocker | major | minor
Attachments:
```

Severity guide: **blocker** = the program does not run on the board or the compiler emits wrong code silently (wrong arithmetic, wrong register address); **major** = a design requirement is unmet or output is non-deterministic; **minor** = a message, a document, a performance figure near a budget.

### 12.4 Exit criteria for "v0 complete according to the design"

v0 is complete only if **all** of these hold:

1. Section 5.3 passes on at least two operating systems (the third, Windows, is recorded even if it fails).
2. All M1–M7 tests in section 7 pass (video excepted).
3. HW-01, HW-02, HW-03 and HW-04 pass on at least two different boards (section 8).
4. B-01 to B-04 (size, build time and parse time budgets) are met.
5. Determinism (9.1) holds on every example.
6. There is no open blocker, and every open major has an owner decision recorded.
7. The items in section 4 are each marked either accepted as outside v0 or scheduled, in writing, by the owner.

Everything else (the speed comparison with C, Windows, the missing fuzzer) is reported as a risk, not a gate, unless the owner says otherwise.

## 13. Appendix: command cheat sheet

```sh
cargo build --release                         # build kiln
KILN_REQUIRE_TOOLS=1 cargo test               # all automated tests
cargo test -p kiln-syntax                     # one crate
cargo clippy --all-targets                    # lints
kiln parse --ast f.kn                         # syntax tree
kiln check f.kn                               # type check
kiln emit-c f.kn                              # generated C on stdout
kiln build f.kn [-o out] [--emit-header]      # QEMU-target ELF
kiln build --target rp2040 f.kn -o out        # out.elf and out.uf2 for a Pico
kiln run f.kn                                 # build and run in QEMU
kiln test [--sim] [f.kn]                      # @test functions: host, or in QEMU
kiln fmt [--check] [files]                    # formatter
kiln explain E0412                            # error page
kiln new NAME --board rp2040|qemu             # new project
kiln build | run | check | fmt | test         # in a project
```

Tool locations: `KILN_CLANG`, `KILN_LLD`, `KILN_QEMU`, `KILN_PROBE_RS`. Boot drive: `KILN_BOOTSEL_DIR`. Serial device: `KILN_SERIAL`. Make missing tools fail the tests: `KILN_REQUIRE_TOOLS=1`.

## 14. Appendix: test inventory (counts at the time of writing)

| Location | Files | What it checks |
| --- | --- | --- |
| `tests/parse/` | 32 | Source parses; rejected forms give clear errors |
| `tests/check/pass` and `fail` | 117 | The checker accepts good programs and gives the exact code on the marked line |
| `tests/ui/` | 22 | Diagnostics for wrong programs, with the rendered text |
| `tests/codegen/` | 12 | Programs that parse and check but cannot be compiled (E02xx, E038x, E039x) |
| `tests/run/` | 21 | Whole programs in QEMU with expected output |
| `tests/host/` | 5 | `@test` functions on the host register model |
| `tests/sim/` | 2 | `@test` functions in QEMU |
| `tests/fmt/` | 2 | Formatter cases (plus a corpus test over all other files) |
| `crates/*/tests`, unit tests | — | Parser, checker, `import c`, SVD, comptime, formatter, CLI |
| `docs/errors/` | 65 pages | One per error code |
| `docs/decisions/` | 27 files | ADRs 0001–0026 and the index |
| Total automated tests | 131 | `cargo test` |
