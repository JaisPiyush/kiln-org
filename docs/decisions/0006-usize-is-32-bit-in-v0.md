# ADR 0006: `usize` and `isize` are 32 bits in v0

Status: Proposed

## Problem

The spec uses `usize` (for example `comptime N: usize`) without giving its width. v0 has one target, the RP2040, which is a 32-bit Cortex-M0.

## Decision

`usize` is `u32` and `isize` is `i32`. They are the same types, not distinct ones, so they print as `u32` and `i32` in messages. Array lengths and slice `len` are `u32`.

## Consequences

- A second target with a different pointer width (a January problem) must make these distinct types first, and will need an ADR of its own.
- Spec update: state the width of `usize` per target in the types table.

Tests: `tests/check/pass/consts_statics.kn`, `tests/check/pass/arrays.kn`.
