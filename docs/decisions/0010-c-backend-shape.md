# ADR 0010: How the v0 C backend is built

Status: Proposed

## Problem

The developer guide describes `kiln-kir` (an intermediate form) and `kiln-codegen-c` (KIR to C), and says errors lower to tagged return values and `defer` to cleanup labels. The Dec 22–24 milestone is "a pure-computation program runs in QEMU and prints a result". Several choices the guide leaves open had to be made, and two follow the guide loosely.

## Decisions

1. **No KIR in v0.** `kiln-codegen-c` reads the checked syntax tree and the checker's tables (`expr_types`, `type_tys`, `fun_of_item`, `member_fun`) directly. KIR is worth building when a second backend or the ownership and budget analyses need it; neither exists yet. Nothing in the guide's crate rules is broken, because `kiln-codegen-c` still depends only on the front end.
2. **`defer` is run inline at every exit** (end of scope, `return`, `break`, `continue`, a failing `try`) instead of through cleanup labels. It is simpler, needs no `goto`, keeps each deferred body in the scope where its names are valid, and is exactly right for the small bodies `defer` has in practice. Code size grows with the number of exits; if that bites, switch to labels.
3. **Errors are `uint16_t` codes**, one number per variant name for the whole program. A function returning `E!T` returns `struct { uint16_t err; T val; }`; `err == 0` means success. Because the same name has the same code everywhere, converting between sets that share names costs nothing. A set that wraps another (`Bus(I2cError)`) converts through a small generated function. **The payload is not kept:** `.Bus(e)` patterns are E0250 in v0, so the inner error is dropped when it is wrapped.
4. **Checked arithmetic only.** Every integer operation panics on overflow, division by zero, a bad shift amount or an out-of-range index, as in the `debug` build mode. Build modes (`release-fast` and the rest) come with the build system. Panics print `panic: <reason>` and exit with status 101, with no file and line yet.
5. **The generated C needs a runtime** (`runtime/qemu_m0/`): startup, output, `memcpy` and friends, and the 64-bit and 32-bit division, multiplication and shift routines that the Cortex-M0 lacks and this build links no compiler-rt for. Generated code never writes a 64-bit `*`, `/` or `%` itself. This widens the guide's "only memcpy, memset and memmove" rule to a documented list; the rule's purpose (no hidden library) still holds.
6. **No floating point.** The M0 has no FPU, so `f32` and `f64` need a soft-float runtime. They type-check, and the backend reports E0260.
7. **Output in QEMU** goes through ARM semihosting, routed to QEMU's standard output with a chardev (by default it goes to standard error). The exit status is the program's: `main` returning normally exits 0, a `!void` `main` that fails exits 1, a panic exits 101.
8. **Entry point.** `fun main()` is the program for now. `app` blocks are E0260 until the blinky milestone.
9. **`var x: T` without a value starts as zero.** Reading it before assigning is not an error yet (ADR 0007 tracks definite assignment).
10. **Unused-code warnings are silenced in the C**, not in Kiln: generated helpers are `static inline` with `unused`, locals and parameters carry `KN_UNUSED`. A Kiln-level unused warning belongs in `kiln lint`.

## Known limits

- An inclusive `for i in a..b` over 64-bit integers stops one early at the type's maximum value.
- Operands are read in source order, except that a `static` changed by a call in a later operand is read after the call.
- Odd-width integers (`u12`, `i7`) are stored in the next C size and re-checked after every operation, so they cost more than native widths.

## Consequences

- Spec and developer guide updates: the "generated C" rules list the runtime routines (point 5); the architecture diagram notes that KIR is skipped in v0 (point 1); the build-mode table says v0 is `debug` only (point 4).
- The checker changed in the same step: an open literal local (ADR 0005) is now also pinned when a block, `if` or `when` it appears in is coerced after its scope has closed, and its initialiser takes the same type, so the C declaration matches.
- Another consequence found while writing run tests: `for i in 0..<10` over literal bounds is `i32`, and using `i` as a `u32` is an error. Typing one bound fixes it. Letting the loop variable take its type from use is future checker work.
