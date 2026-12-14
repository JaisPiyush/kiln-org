# ADR 0009: Add `*|=` for symmetry with `+|=` and `-|=`

Status: Proposed

## Problem

The grammar has saturating `+|`, `-|` and `*|`, but compound assignment exists only for `+|=` and `-|=`. `x *|= 2` is a syntax error, which surprises anyone who has just seen the other two.

## Decision

Add the token `*|=` and the assignment operator "saturating multiply". No other operator changes.

## Consequences

- Lexer, parser, checker and the C backend gain one more operator.
- Spec and grammar updates: Grammar tab section 1 (operator lists) and section 5 (`AssignOp`). Not implemented until this ADR is accepted.
