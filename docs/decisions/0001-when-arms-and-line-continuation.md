# ADR 0001: `.` and `else` at the start of a `when` arm do not continue the previous line

Status: Proposed

## Problem

The Grammar tab (section 1, and Ambiguities rule 4) says a line that starts with `else`, `catch`, `?:`, `.` or `?.` always continues the line above. But the arms of a `when` start with `.Variant` or `else`:

```kotlin
when mode {
    .Idle -> start()
    .Run -> stop()
    else -> log.warn("odd")
}
```

By the rule as written, `start()` followed by a line starting with `.Run` is a method chain, so the arms run together and no `when` can span lines.

## Options

1. Forbid multi-line `when`. Rejected: every real `when` is multi-line.
2. Give variants a different start token. Rejected: `.Variant` is used everywhere (spec, "Chosen syntax").
3. Make the rule depend on context: inside the braces of a `when`, a leading `.` never continues the line, and a leading `else` does not when it is followed by `->`.

## Decision

Option 3. The lexer remembers that a `{` directly after `when [subject]` opens a when-block. Inside it (not inside nested braces), a line starting with `.` starts a new arm, and a line starting with `else ->` starts the `else` arm. `catch`, `?.` and `?:` keep continuing the line, and an `else` not followed by `->` still continues an `if` above it.

## Consequences

- A method chain inside a `when` arm must put its dots at the end of the line, or inside braces.
- Everywhere else the rule is unchanged.
- Spec and grammar updates: Grammar tab, section 1 ("Newlines end statements") and Ambiguities rule 4.

Tests: `when_arms_may_start_with_dot_or_else` (lexer), `tests/parse/when_patterns.kn`.
