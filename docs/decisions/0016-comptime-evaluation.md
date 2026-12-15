# ADR 0016: Compile-time evaluation in v0

Status: Proposed

## Problem

The spec lets `comptime` build constant tables (`val CRC_TABLE = comptime make_crc_table(poly)`) so they sit in flash and cost no start-up time. v0 had accepted `comptime` but treated it as a plain expression, so the table was rebuilt on the stack at every use.

## Decisions

1. **A new stage, the crate `kiln-comptime`**, runs between the checker and the C backend. It interprets the checked syntax tree and gives a value for every `comptime` expression. The backend writes each value out as a C constant.
2. **What the evaluator knows:** integers (checked against their type's range), `bool`, arrays, local variables and assignment (also `a[i] = …` and `+=` forms), `if`, `while`, `loop`, `for` over a range, `break`, `continue`, `return`, `as` between integers, `.len`, constants, and calls to ordinary functions by name (not `inout`, not generic).
3. **Arithmetic behaves as it would at run time**: overflow, division by zero, a bad index and an over-wide shift are errors (E0381), not wrap-arounds. `as` wraps. A code path that cannot be evaluated (floats, strings, structs, run-time names) is E0380. A step limit of 20 million stops endless loops (E0381).
4. **Arrays become `static const` tables** in flash, written once per `comptime` expression. Integers and booleans become literals.
5. **`kiln check` and `kiln build` both run the evaluator**, so a bad `comptime` is reported before any C is written.
6. **`comptime` has the reach of a postfix expression**: write `comptime { a + b }` when the whole sum is meant.

## `embed`

`embed("path")` has the type `Array<u8, N>`, with N the file's size. The checker does no file I/O, so the command line reads each named file (path relative to the source file) and passes the bytes in `Hardware::embeds`; the evaluator turns them into an array and the backend writes a `static const` table. Files over 1 MiB, missing files and non-string arguments are E0390.

## Not done yet

`comptime` parameters and generics, structs and floats in `comptime` (so the spec's `math.sin` table), user decorators, and `ItemKind::Comptime` blocks at the top level.

## Consequences

- Tests: `crates/kiln-comptime/tests/comptime.rs` (8), `tests/run/comptime.kn` (a CRC-32 table checked against the standard value for "123456789" under QEMU), two `tests/codegen/fail` programs.
