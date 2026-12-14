# ADR 0005: A local initialised from a bare literal takes its type from first use

Status: Proposed

## Problem

The spec asks for "type inference everywhere except function signatures and struct fields". The simplest rule, `val x = 5` is `i32`, makes ordinary embedded code a chain of casts:

```kotlin
var total = 0
total += buf[i]      // buf[i] is u8: error if total is i32
```

## Options

1. Default to `i32` at the declaration. Simple, but the example above fails.
2. Full type inference with unification variables. Correct, but a large feature for a Christmas build.
3. Keep the local's integer (or float) type open until a use decides it, with a default if nothing does.

## Decision

Option 3. A `val` or `var` with no type written, whose value is a bare literal (or a literal-only expression), has an open integer or float type. The first use that requires a concrete type decides it: an operation with a typed operand, an assignment or argument with an expected type, or a `return`. The literal must fit that type (`E0304` otherwise). If nothing decides it, it becomes `i32`, or `f32` for a float. Locals initialised from anything else get that expression's type.

## Consequences

- Only integer and float literals are open; nothing else is inferred from later use.
- The decision is per local and per function body, so it never changes a function's signature.
- A real inference engine can replace this later without changing programs that already compile.
- Spec update: add the rule to "Less verbosity, by design".

Tests: `tests/check/pass/loops.kn`, `tests/check/pass/arithmetic.kn`, `tests/check/pass/blocks.kn`.
