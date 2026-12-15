# Architecture decision records

One file per decision, numbered. The language spec is the source of truth and code follows it, so any change to syntax, semantics, the CLI contract or an engineering constraint starts with an ADR (developer guide, "Changing the language").

**Status:** `Proposed` until reviewed and merged on its own; then `Accepted`, after which the spec, the Grammar tab and the developer guide are updated. Where the spec and the Grammar tab disagree, the spec wins.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-when-arms-and-line-continuation.md) | `.` and `else` at the start of a `when` arm do not continue the previous line | Proposed, spec updated |
| [0002](0002-newline-after-generics-and-type.md) | A newline after `>` or `type` ends a statement | Proposed, spec updated |
| [0003](0003-subjectless-when-arms-are-conditions.md) | Arms of a `when` without a subject are conditions | Proposed, spec updated |
| [0004](0004-v0-subset-follows-the-spec.md) | The v0 subset follows the spec's build plan, not the Grammar tab table | Proposed, spec updated |
| [0005](0005-literal-locals-have-open-types.md) | A local initialised from a bare literal takes its type from first use | Proposed, spec updated |
| [0006](0006-usize-is-32-bit-in-v0.md) | `usize` and `isize` are 32 bits in v0 | Proposed, spec updated |
| [0007](0007-val-needs-a-value-in-v0.md) | `val` without a value is an error in v0 | Proposed |
| [0008](0008-error-code-numbering.md) | Error code ranges | Proposed |
| [0009](0009-saturating-multiply-assignment.md) | Add `*\|=` for symmetry with `+\|=` and `-\|=` | Proposed |
| [0010](0010-c-backend-shape.md) | How the v0 C backend is built: no KIR, inline `defer`, error codes, runtime routines | Proposed, spec updated |
| [0011](0011-hardware-imports-shape.md) | How `import svd` and `import c` are built in v0 | Proposed |
| [0012](0012-import-c-shape.md) | How `import c` is built in v0: libclang at run time, what imports and what is skipped | Proposed |
| [0013](0013-projects-and-the-kiln-command.md) | Projects, `kiln.toml` and the project commands | Proposed |
| [0014](0014-the-formatter.md) | How `kiln fmt` formats: line breaks stay, output is proven token-identical | Proposed |
| [0015](0015-quantities-and-units.md) | Quantities: six dimensions as typed `u32`s, `500.ms` computed at compile time | Proposed |
| [0016](0016-comptime-evaluation.md) | Compile-time evaluation: a new `kiln-comptime` stage, tables as `static const` | Proposed |
| [0017](0017-every-blocks.md) | `app`, `task` and `every` in v0: SysTick, a scheduler loop, WFI | Proposed |
| [0018](0018-kiln-test-on-the-host.md) | `kiln test`: `@test` functions, a native build, a register model, one process per test | Proposed |
| [0019](0019-board-layer.md) | The board layer: `board.rp2040.Peripherals`, pins as typestates, one use per pin | Proposed |
| [0020](0020-rp2040-clock-and-uart.md) | RP2040: crystal clock at start-up, `println` over UART0 | Proposed |
| [0021](0021-export-to-c.md) | `@export`: a wrapper with the C ABI, slices as pointer and length, `--emit-header` | Proposed |
| [0022](0022-flashing-without-embedding-probe-rs.md) | Flashing a Pico: boot drive copy, `probe-rs` stays optional (MPL-2.0 blocks embedding) | Proposed |
| [0023](0023-kiln-test-sim.md) | `kiln test --sim`: the tests in one QEMU image, real registers | Proposed |
| [0024](0024-budget.md) | `[budget]`: flash and RAM limits checked after linking | Proposed |
| [0025](0025-boards-as-code.md) | Boards as code: `board.kn`, `[target] board`, `import board.{…}`, one clock setting | Proposed |
| [0026](0026-log-over-the-probe-serial-port.md) | `kiln run` reads the board log from the probe serial port with termios; the `probe-rs` licence check result | Proposed |
