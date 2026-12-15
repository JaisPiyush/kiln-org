# ADR 0021: `@export`: Kiln functions callable from C

Status: Proposed

## Problem

The spec says `@export fun crc16(data: Slice<u8>): u16` gets the C ABI, that a slice becomes a pointer and a length, and that `kiln build --emit-header` writes the header, so a team can move one module of a C firmware to Kiln at a time. `@export` is the one decorator the v0 subset says must act.

## Decisions

1. **A wrapper, not a changed function.** The Kiln function keeps its internal form; the backend adds a C function with the plain name that takes C types and calls it. Calls inside Kiln are unaffected.
2. **What may cross:** integers (as the smallest `stdint` type that holds them), `bool`, quantities (`uint32_t`), and `Slice<T>` or `MutSlice<T>` of those as parameters, as `const T *p, uint32_t p_len` (without `const` for `MutSlice`). Anything else, and `inout`, is E0397.
3. **The header** is written by `kiln build file.kn --emit-header` as `file.h` beside the source, and by every project build as `target/kiln/debug/<name>.h` when the program has an `@export`: include guard, `stdbool.h`, `stdint.h` and one prototype per exported function.
4. **A program still needs `main`.** A firmware whose entry point stays in C (no Kiln `main`) needs the C runtime start-up to be replaced too; that is not done. Today the pattern is: Kiln owns start-up and calls C, and C calls the exported functions back.

## Not done

Structs, optionals and errors across the boundary, a library mode with no `main`.

## Consequences

- Tests: `exported_functions_are_callable_from_c` builds a project where a C file calls three exports (slice, integer and `bool`) under QEMU; the header text is tested; `tests/codegen/fail/export_bad_signature.kn` covers E0397.
