# ADR 0003: Arms of a `when` without a subject are conditions

Status: Proposed

## Problem

The Grammar tab defines `WhenArm = Pattern { "," Pattern } [ "if" Expr ] "->" …`. The spec and the same tab also say a `when` without a subject "tests conditions in order, like an `if` chain":

```kotlin
when { t > 80 -> .Hot; t < 5 -> .Cold; else -> .Ok }
```

`t > 80` is an expression, not a pattern.

## Decision

In a `when` with no subject, each arm before `else` is one boolean expression. The syntax tree stores it in the arm's guard slot with an empty pattern list. The checker requires it to be `bool`, and requires an `else` arm, because it cannot prove the conditions cover every case.

## Consequences

- Comma-separated alternatives are not available without a subject; use `||`.
- Spec and grammar updates: Grammar tab, section 6 (`WhenArm`) gets a second form for the no-subject case.

Tests: `tests/parse/when_patterns.kn`, `tests/check/pass/enums_when.kn`, `tests/check/fail/subjectless_when_needs_else.kn`.
