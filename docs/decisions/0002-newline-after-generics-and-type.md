# ADR 0002: A newline after `>` or `type` ends a statement

Status: Proposed

## Problem

The newline rule lists the tokens after which a newline becomes `;`. It leaves out `>` and the keyword `type`, so these two lines run together:

```kotlin
struct Buffer {
    data: Array<u8, 64>
    next: u8
}
```

A field whose type ends in a generic list ends with `>`, and a comptime parameter `T: type` ends with `type`.

## Decision

Add `>` (and a `>>` that closes two generic lists) and the keyword `type` to the tokens that end a statement at a newline.

## Consequences

- An expression that wants to continue after a comparison must end the line with something other than `>`; `a >` followed by a new line no longer continues. Put the operator on the line with its right operand, or wrap the expression in parentheses.
- Spec and grammar updates: Grammar tab, section 1, the list of tokens in "Newlines end statements".

Tests: `newline_inserts_semicolon_only_after_statement_enders`, `tests/parse/generics.kn`.
