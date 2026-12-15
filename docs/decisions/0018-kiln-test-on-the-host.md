# ADR 0018: `kiln test` on the host

Status: Proposed

## Problem

The spec promises `kiln test` runs a suite on the host against mocked registers, in milliseconds, with no change to the test. v0 needs the host mode only (`--sim` is ADR 0023; `--board` comes later).

## Decisions

1. **A test is `@test fun name() { … }`**: no parameters, no result (E0392). It passes if it ends and fails if an `assert` or panic stops it. Tests are checked in every build but compiled only under `kiln test`, so they never reach the firmware.
2. **A native program per file.** The generated C and `runtime/host/runtime.c` are built with clang for the host. The program lists the tests (`--list`) and runs one by number, so `kiln` starts one process per test: a panic fails only that test, and no test sees another's registers.
3. **Registers are a model.** In a test build every `read`, `write`, `modify` and `clear` calls `kn_mock_read` / `kn_mock_write`, which keep the last value written per address; a register nobody has written reads as its SVD reset value. Fields of unreadable registers still cannot be read by `read()`; `reg.peek()` returns the whole register as a `u32`, `reg.reads()` how many times the program read it (`peek` is not a read; `modify` is one read and one write), `reg.writes()` how many times it was written, and `reg.last_write()` the place of its last write among all writes in the test (0 if never), so `assert(brr.last_write() < cr1.last_write())` checks the order the spec asks for. All four are rejected outside `kiln test` (E0260).
4. **Output:** `test <name> ... ok` or `FAILED` with what the test printed and the panic message, then a summary. Exit 0 if all passed, 1 if any failed or the program has errors, 3 if clang is missing. A test has 10 seconds.
5. `kiln test [file.kn]`, or no argument in a project: its `src/main.kn`, with the project's C sources linked in.

## Not done

A single log that orders reads against writes (only writes are numbered; reads are counted), a way to list every access, tests over `every` blocks (the timer is not modelled), `--board`, fuzzing, and tests in files other than the program's own.

## Consequences

- `examples/blinky.kn` (so the `kiln new` template) carries a passing test.
- Tests: `crates/kiln-cli/tests/host_test.rs` (4), `tests/host/*.kn`, two failing programs for E0392.
