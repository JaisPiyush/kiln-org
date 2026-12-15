# Kiln

Kiln is a language for microcontrollers, with a compiler written in Rust. A program is compiled to C and built with clang and lld into a firmware image. The language design is in `../docs/Kiln language design.md`; decisions made while building it are in `docs/decisions/`.

This is an early version (v0). It works on an emulated Cortex-M0 (QEMU) and builds images for the Raspberry Pi Pico (RP2040), which have **not been run on a real board yet**.

## What you need

- Rust (to build `kiln`)
- clang 17 or newer, and lld (`brew install llvm lld`)
- QEMU (`qemu-system-arm`) to run programs without a board
- libclang, only for `import c` (it comes with LLVM)

Build it with `cargo build --release`; the program is `target/release/kiln`.

## A first project

```
kiln new blinky --board rp2040
cd blinky
kiln test        # runs the project's @test functions on this computer
kiln test --sim  # the same tests in the QEMU emulator (start-up code, timing)
kiln build       # target/kiln/debug/blinky.uf2
```

Hold BOOTSEL while plugging the Pico in and run `kiln run`: the image is copied onto the board's drive (or flashed over a debug probe if `probe-rs` is installed, ADR 0022). With a debugprobe wired to GP0/GP1, `kiln run` then shows the program's `println` output (ADR 0026). `--board qemu` makes a project that runs in the emulator.

`src/main.kn` is the whole program:

```kotlin
import board.rp2040.Peripherals

app Blinky {
    task main(p: Peripherals) {
        var led = p.GP25.into_output()      // GP25 can no longer be used as anything else
        every 500.ms { led.toggle() }        // core sleeps between ticks
    }
}
```

The template has two `@test` functions below it that check the pin set-up on your computer.

## What works

| | |
| --- | --- |
| Language | functions, structs, enums, error unions and optionals, `when`, loops, `defer`, arrays and slices, integer types with checked arithmetic |
| Units | `500.ms`, `48.MHz`, `3.3.V`: `delay(500)` does not compile, `delay(500.ms)` does (ADR 0015) |
| `comptime` | tables built while compiling (a CRC table is a `static const` in flash) and `embed("file")` (ADR 0016) |
| Hardware | `import svd` gives typed registers: `read()`, `write`, `modify`, `clear`, one volatile access each (ADR 0011) |
| C | `import c "header.h" as lib` calls C functions and uses integer constants (ADR 0012) |
| Budgets | `[budget] flash = "1.5 KB"` in `kiln.toml` fails the build when the image is bigger (ADR 0024) |
| Boards | `[target] board = "rp2040-pico"` loads `board.kn`: `import board.{Peripherals, LED}` and `p.LED` is `p.GP25` (ADR 0025) |
| Pins | `board.rp2040.Peripherals`, pins whose type is their mode, one use per pin (ADR 0019) |
| Events | `app`, one `main` task, `every` blocks run from a 1 ms timer with the core asleep between ticks (ADR 0017) |
| C ABI | `@export` makes a function callable from C; `kiln build file.kn --emit-header` writes the header (ADR 0021) |
| Tools | `kiln new`, `build`, `run`, `check`, `fmt`, `test`, `explain E0xxx` (ADR 0013, 0014, 0018) |

## What does not work yet

peripheral drivers that take pins, the `Peripherals` fields for peripheral instances, boards other than the Pico, `on` and `after` blocks, several tasks and priorities, generics, interfaces, floats in generated code, `kiln test --board`, release builds, a PLL (the RP2040 runs at 12 MHz from its crystal). Nothing has run on a real Pico yet, including the UART output. Every error has a page: `kiln explain E0302`.

## Developing

`cargo test` runs everything; `KILN_REQUIRE_TOOLS=1 cargo test` makes a missing clang or QEMU a failure instead of a skip. `cargo clippy --all-targets` must be clean. Each language change starts with an ADR.
