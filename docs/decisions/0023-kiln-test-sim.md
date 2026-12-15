# ADR 0023: `kiln test --sim`: the tests in the emulator

Status: Proposed

## Problem

The spec lists three places a test can run: on the host (ADR 0018), `--sim` in QEMU "for interrupt timing and boot code", and `--board` on hardware. The host run models registers in memory; it cannot see the start-up code, the vector table or SysTick.

## Decisions

1. **`kiln test --sim [file.kn]`** compiles the same `@test` functions for the emulated Cortex-M0 (the target `kiln run --board qemu` uses) and runs them in one QEMU process, with the same runtime, start-up code and vector table as a real program.
2. **One image, tests in order.** The image prints `test NAME` before each test and runs it. A panic stops the machine, so the last name printed is the failed test; the tests after it did not run and are not listed. A run that exceeds 30 s counts as a failure of the last test started.
3. **Registers are real memory.** `Options.sim` turns off the host register model (`mocked()` in the backend). `peek()` is a plain read. `writes()` and `last_write()` need the model, so using them under `--sim` is a code-generation error ("only work under `kiln test` on the host").
4. **Output and exit codes** match the host run: one `test NAME ... ok/FAILED` line each, `N passed, M failed`, exit 1 on any failure, 3 if clang, lld or QEMU is missing.

## Not done

- QEMU has no RP2040 model, so a test that reads RP2040 peripherals sees unmapped memory; `--sim` is for logic, timing and boot code, and the host run stays the one for drivers.
- `every` blocks still do not run inside a test.
- `--board` needs a debug probe and a board, and is not built.

## Consequences

- Tests in `crates/kiln-cli/tests/host_test.rs` run a passing file and a failing file (`tests/sim/`) in the emulator.
