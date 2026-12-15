# Hardware: running Kiln on a Raspberry Pi Pico

The v0 target is the RP2040 on a Raspberry Pi Pico. The LED on the Pico is GPIO25.

## A new project

```sh
kiln new blinky      # a folder with kiln.toml and src/main.kn
cd blinky
kiln run             # builds, then flashes the board
```

`kiln build` alone writes `target/kiln/debug/blinky.elf` and `blinky.uf2`. It needs clang and lld and no other software. A single file builds without a project: `kiln build --target rp2040 examples/blinky.kn -o blinky`.

`kiln run` flashes the board (see below).

## Flash without a probe

1. Unplug the Pico. Hold the **BOOTSEL** button and plug it in. A drive called `RPI-RP2` appears.
2. Run `kiln run`: it finds the drive and copies the UF2 onto it (ADR 0022). Or copy `blinky.uf2` by hand. The Pico restarts by itself and the LED starts to blink.

## Flash with a debug probe, and the log

If `probe-rs` is installed, `kiln run` uses it: `probe-rs run --chip RP2040` flashes, resets and shows the log. Without it, `kiln run` copies to the boot drive.

`println` and panic messages go out of UART0 (GP0 transmit, GP1 receive) at 115200 8N1. A second Pico running the debugprobe firmware, wired to the target's UART and SWD pins, forwards that UART as a USB serial port, and after flashing `kiln run` shows it (ADR 0026). Any USB-serial adapter on GP0 works with a terminal program.

## What the image contains

| Address | What |
| --- | --- |
| `0x10000000` | boot2, 256 bytes: the SDK's W25Q080 second stage, assembled on every build, with its CRC-32 in the last four bytes |
| `0x10000100` | the vector table (stack pointer, reset, fault handlers), then code |
| `0x20000000` | SRAM; `.data` is copied here from flash at start, `.bss` is zeroed |

boot2 sets up the flash for execute-in-place, points the vector table register at `0x10000100`, and jumps to the reset handler. If the LED never lights, the first things to suspect are the boot2 checksum and the flash chip: boot2 for a W25Q080 works on the Pico but not on every board.

## Not checked on hardware yet

The build tests (`crates/kiln-cli/tests/rp2040.rs`) check the boot2 checksum, the vector table, the size budget and byte-identical output. They cannot show that an LED blinks. Until `tests/hw` exists, a run on a real board is a manual step: follow `docs/verification/v0-verification-plan.md`, section 8.
