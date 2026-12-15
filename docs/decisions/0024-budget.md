# ADR 0024: `[budget]`: flash and RAM limits checked at build time

Status: Proposed

## Problem

The spec's `kiln.toml` has `[budget] flash = "128 KB"` and `ram = "32 KB"`, and lists budgets among the compile-time checks. ADR 0013 accepted the section and ignored it.

## Decisions

1. **`[budget]` takes `flash` and `ram`**, each a string with a number and a unit: `B`, `KB` (1024 bytes) or `MB`, such as `"1.5 KB"`. Anything else, or another key, is a usage error (exit 2) that names the key.
2. **After linking, `kiln build` and `kiln run` measure the ELF** with `kiln_link::footprint`: *flash* is the file size of every loadable segment stored below RAM (code, constants, the load image of initialised data, and for the RP2040 the 256-byte boot2); *RAM* is the memory size of every segment that lives in RAM (initialised and zeroed data). The stack is not counted.
3. **Over budget is a build failure**: the message names each resource, what the program uses and the limit, and the exit status is 1. No file is published to `target/` in that case.
4. **Projects with `@export` functions** also get `target/kiln/debug/<name>.h` from every build (ADR 0021).

## Not done

Stack depth, worst-case stack and per-task budgets need the call-graph analysis (KIR) that v0 does not have. The failure has no `Exxxx` code because it is a property of the whole image, not of a source position.

## Consequences

- Tests: size parsing (`kiln-manifest`), a project inside its budget, one over it, and bad values.
