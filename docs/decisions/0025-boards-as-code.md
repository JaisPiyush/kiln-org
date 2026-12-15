# ADR 0025: Boards as code: `board.kn`, `[target] board`, `import board.{…}`

Status: Proposed

## Problem

The spec (Hardware, "Boards as code") makes a board an ordinary Kiln module: a struct marked `@board` that names the chip, its clock plan and the board's names for pins. `kiln.toml` selects it, and code imports from the virtual module `board`. Until now only `import board.rp2040.Peripherals` worked.

## Decisions

1. **`[target] board = "rp2040-pico"`** loads `boards/rp2040-pico/board.kn`. A project's own `boards/<name>/board.kn` is searched first, then the boards shipped with `kiln` (`boards/` in this repository, built into the binary). `board` and `chip` together are a usage error (exit 2); a bare `chip` is a generic board with no named pins. `kiln new --board rp2040` writes `board = "rp2040-pico"`.
2. **What the compiler reads from a board file:** the chip from `import chips.<chip> as chip`; the pin names from members `val NAME = chip.GPn` of the `@board` struct; and the clock request from `val clocks = comptime chip.clocks.solve(.{ … })`. Nothing else is evaluated: `boot2` and the other members belong to the chip module. A name that is itself a chip pin (`GP3`) or `Peripherals` is refused, as is a name defined twice.
3. **`import board.{Peripherals, LED}`** means the selected board. `Peripherals` is the generated peripherals type; any other name must be one of the board's pin names, or E0394 lists the names the board has. The chip form `import board.rp2040.Peripherals` keeps working, and an import of `board.…` with no board selected stays unchecked, as before.
4. **`p.LED` and `p.GP25` are one pin.** Both resolve to pin 25, so taking either uses up both (E0412).
5. **The clock request is checked.** v0 has the spec's one RP2040 setting, everything from the 12 MHz crystal. Any other frequency, or a clock that cannot be asked for (`usb`), is an error that lists the supported setting. The start-up code already applies exactly that setting (ADR 0020).

## Not done

- A chip module (`chips/rp2040/chip.kn`) as Kiln source: the chip stays built in to the compiler.
- Fields on `Peripherals` for peripheral instances (`UART0`, `SPI0`…): only pins are modelled.
- Importing a board name as a value (`on rise(BUTTON)` needs `on` blocks, which come after v0).
- The 125 MHz PLL setting (v0.x in the spec) and a real solver (v1).

## Consequences

- `boards/rp2040-pico/board.kn` is the spec's example. Tests: `boards` unit tests, and project tests for a board project, a name that aliases a chip pin, a missing name, a project's own board and the `board`/`chip` conflict.
