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
kiln build       # target/kiln/debug/blinky.uf2
```

Copy the `.uf2` file to the Pico while holding BOOTSEL, or run `kiln run` with a debug probe and `probe-rs` installed. `--board qemu` makes a project that runs in the emulator.

`src/main.kn` is the whole program:

```kotlin
import svd "../chips/rp2040/RP2040.svd" as rp

fun led_init() {
    rp.IO_BANK0.GPIO25_CTRL.write(.{ FUNCSEL: 5 })
    rp.SIO.GPIO_OE_SET.write(.{ GPIO_OE_SET: 1 << 25 })
}

app Blinky {
    task main() {
        // …release the pin blocks from reset, then:
        led_init()
        every 500.ms { rp.SIO.GPIO_OUT_XOR.write(.{ GPIO_OUT_XOR: 1 << 25 }) }
    }
}

@test
fun led_init_makes_gpio25_an_output() {
    led_init()
    assert(rp.SIO.GPIO_OE_SET.peek() == 1 << 25)
}
```

## What works

| | |
| --- | --- |
| Language | functions, structs, enums, error unions and optionals, `when`, loops, `defer`, arrays and slices, integer types with checked arithmetic |
| Units | `500.ms`, `48.MHz`, `3.3.V`: `delay(500)` does not compile, `delay(500.ms)` does (ADR 0015) |
| `comptime` | tables built while compiling (a CRC table is a `static const` in flash) and `embed("file")` (ADR 0016) |
| Hardware | `import svd` gives typed registers: `read()`, `write`, `modify`, `clear`, one volatile access each (ADR 0011) |
| C | `import c "header.h" as lib` calls C functions and uses integer constants (ADR 0012) |
| Events | `app`, one `main` task, `every` blocks run from a 1 ms timer with the core asleep between ticks (ADR 0017) |
| Tools | `kiln new`, `build`, `run`, `check`, `fmt`, `test`, `explain E0xxx` (ADR 0013, 0014, 0018) |

## What does not work yet

`board.*` modules and pin typestates (so the eight-line blinky of the design doc), `on` and `after` blocks, several tasks and priorities, generics, interfaces, floats in generated code, `kiln test --sim` and `--board`, release builds, `println` on the RP2040. Timing on the RP2040 is approximate because the chip runs on its ring oscillator. Every error has a page: `kiln explain E0302`.

## Developing

`cargo test` runs everything; `KILN_REQUIRE_TOOLS=1 cargo test` makes a missing clang or QEMU a failure instead of a skip. `cargo clippy --all-targets` must be clean. Each language change starts with an ADR.
