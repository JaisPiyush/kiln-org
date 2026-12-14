# ADR 0008: Error code ranges

Status: Proposed

## Problem

The guide says every diagnostic has a stable code and a page in `docs/errors/`, but not how codes are numbered. Grouping them by compiler stage keeps new codes easy to place and old ones stable.

## Decision

| Range | Area |
| --- | --- |
| E0001–E0099 | Lexer |
| E0100–E0199 | Parser |
| E0200–E0249 | Names and imports |
| E0250–E0299 | Not supported yet |
| E0300–E0399 | Type checking |
| E04xx and up | Reserved: ownership, units, typestates, budgets (`E0412` is the pin-reuse example in the developer guide) |

A code is never reused or renumbered. A retired code keeps its page with a note. A test (`crates/kiln-check/tests/docs.rs`) fails if a code used in the compiler has no page, or a page names a code the compiler never uses.

Tests: `docs.rs` in `kiln-check`.
