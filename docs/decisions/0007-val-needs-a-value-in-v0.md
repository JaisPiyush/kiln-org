# ADR 0007: `val` without a value is an error in v0

Status: Proposed

## Problem

The Grammar tab says a `val` "must be initialised unless the compiler can prove one assignment on every path before use", and a `var` without a value "must be definitely assigned before it is read". Both need flow analysis that v0 does not have.

## Decision

In v0, `val x: T` with no value is `E0305`, with the help "give it a value, or use `var`". A `var x: T` with no value is accepted, but reading it before assignment is not yet checked (the generated C will zero it, which hides the bug; this is tracked for v1 with the definite-assignment analysis).

## Consequences

- Programs relying on deferred `val` assignment must use `var` for now.
- Spec update: none; this narrows v0 only, and goes away when definite assignment lands.

Tests: `tests/check/fail/val_without_value.kn`.
