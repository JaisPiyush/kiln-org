# ADR 0004: The v0 subset follows the spec's build plan, not the Grammar tab table

Status: Proposed

## Problem

Two documents say what v0 contains. The spec's Christmas build plan lists `struct` and `extension`, and the spec says extension functions work "on built-ins too: `fun u32.bit(n: u5): bool`". The Grammar tab's v0 table puts `extension` and extension functions in the "After v0" column. The spec wins.

## Decision

v0 implements what the build plan names, and every other form that parses gives one clear error, `E0250 … not supported in v0 yet`, from the checker.

In v0: `fun`, `val`/`var`, `struct` with fields and methods (`mut fun`, `consuming fun`), `extension` blocks and extension functions, `enum` without payloads, `error` sets (with wrapping variants and `A + B` unions), `static`, `if`, `loop`, `while`, `for`, `when`, optionals, error unions, integers of any width, `Array`, `Slice`, `MutSlice`, `Ptr`, `MutPtr`, `inout` and `consuming` parameters, `app` with one `task` and `every` blocks, `import` of Kiln modules, `import c` and `import svd` with `define`.

Not in v0: unions, interfaces and interface conformance, type aliases, generics, `comptime` parameters, fixed point, function types, `any`, tuples and tuple patterns, labels, `loop(max:)`, `when` guards, payload patterns and payload enums, `shared`, `on`, `after`, multiple tasks, `lock`, `select`, `await`, anonymous functions, struct types as values, C strings, `include`/`wrap`/`patch` directives, `import cpp`, and declarations inside functions or inside an `app` other than tasks and functions.

## Consequences

- Programs using unsupported forms still parse, so example files never need rewriting.
- Spec and grammar updates: Grammar tab, section 8 moves `extension` and extension functions to the v0 column.

Tests: `tests/check/fail/generics_unsupported.kn`, `tests/check/fail/import_cpp_unsupported.kn`, the checker pass programs.
