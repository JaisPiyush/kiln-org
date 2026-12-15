# ADR 0012: How `import c` is built in v0

Status: Proposed

## Problem

The Dec 25–27 milestone includes `import c` through `clang-sys`. The spec describes the whole feature (structs, unions, enums as Kiln enums, `wrap` blocks, function-like macros, `c"…"` strings). Most of that is not needed for the first programs, and each part is a design question. This ADR fixes the first slice and what it leaves out.

## Decisions

1. **`kiln-cimport` reads a header with libclang and returns plain data:** functions, integer constants, and a list of what was skipped with the reason. No libclang type leaves the crate.
2. **libclang is loaded at run time** (`clang-sys` with the `runtime` feature). A machine without it still builds and runs everything that does not import C; `import c` then reports E0203 with the loader's message. `LIBCLANG_PATH` overrides the search.
3. **The header is read for the target** (`thumbv6m-none-eabi`, freestanding), so `int`, `long` and `size_t` have their 32-bit sizes. Sizes come from libclang, never from the host.
4. **What imports:** functions whose parameters and result are integers, `bool`, `void`, pointers to those, or pointers to a struct or union known by name. Integer `#define`s (a single literal, optionally negative or in parentheses) and `enum` values import as constants. Declarations in system headers are ignored.
5. **What is skipped, and said so (E0365 names the reason):** variadic functions, floating point, structs and unions by value, function pointers, and macros that are not a plain integer.
6. **A C enum used as a type is its underlying integer for now.** Its values are constants. The exhaustive-`when`-with-`else` form from the spec waits for an enum type that can carry a C origin.
7. **A constant has the type of the place that uses it** (an untyped integer literal), as with a C macro. An enum value has the enum's integer type.
8. **Calls are plain C calls.** A pointer parameter takes `&place`, which lends the address for the length of the call; `&buf[0]` is how an array goes to a `uint8_t *`. A mutable pointer needs a place that can change (E0344 otherwise). `&` on a non-pointer parameter is E0331, and a missing `&` is E0330. A pointer value that already exists (a handle a C function returned) passes as it is. Arguments are positional.
9. **The generated C includes the header** with `#include "<path as written>"`, wrapped in a diagnostic pragma so warnings inside vendor headers do not fail the build. The build adds the importing file's folder to the include path, which is also where libclang looked.
10. **`define NAME` and `define NAME = integer`** become `-D` options. `include`, `wrap` and `patch` stay E0250.

## Not done yet

- Compiling the library's `.c` files. That is the `[c]` section of `kiln.toml`, part of the `kiln` tool milestone. Until then only headers with `static inline` code, or functions the runtime provides, can be linked.
- Structs by value and field access, unions, Kiln enums from C enums, `wrap`, function-like macros, `c"…"` strings, callbacks.

## Consequences

- The spec's "Importing C" section is updated once this is accepted, to say which parts are v0.
- New codes: E0203 (header could not be read) and E0365 (no such name in the header).
- Tests: `kiln-cimport` against `tests/c/mock.h`; check programs `tests/check/*/c_*.kn`; `tests/run/c_import.kn` runs under QEMU.
