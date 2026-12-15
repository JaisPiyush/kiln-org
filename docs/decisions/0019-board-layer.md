# ADR 0019: The board layer in v0: `board.rp2040`, pins as typestates

Status: Proposed

## Problem

The spec's blinky is eight lines: `import board.rp2040.Peripherals`, `task main(p: Peripherals)`, `var led = p.GP25.into_output()`, `every 500.ms { led.toggle() }`. A pin's type carries its mode, and a pin cannot be used twice (E0412 in the spec). v0 has no generics, no move checker and no `board.kn`.

## Decisions

1. **`board.rp2040` is built into the compiler**, not a Kiln library: `Peripherals` has the fields `GP0` to `GP29`. `import board.rp2040.Peripherals` (or `import board.rp2040.{Peripherals as P}`) brings it in. Other `board.*` imports stay unchecked, as before.
2. **Pin types are `Pin<GPn, Mode>`** inside the checker, with Mode `Free` (just taken), `Output` or `Input`. `into_output()` and `into_input()` give the new type; `toggle`, `set_high`, `set_low` need an output and `is_high`, `is_low` an input (E0395). Pins cannot be named in source types yet, so `Pin<PA5, Output>` as a parameter type is not available.
3. **A pin can be taken once per function body** (E0412). The count follows control flow: branches of an `if` or `when` may each take the same pin, a pin taken in one branch is taken afterwards, and a pin taken inside a loop body is an error. Pins passed through variables or parameters are not tracked; a real move checker replaces this in v1.
4. **No run-time state.** A pin is a `uint8_t` holding its number, and `Peripherals` is a dummy byte. Each operation is a small C function with the register accesses of the hand-written blinky: the generated image for the eight-line blinky is the same size (528 bytes) as the register version.
5. **`into_output` releases `IO_BANK0` and `PADS_BANK0` from reset itself** and sets FUNCSEL 5 (SIO) and the output enable. It does not touch the clocks.
6. **Tests:** `Peripherals.take()` inside a `@test` function makes the pins (E0396 elsewhere). Under `kiln test` the pin operations write the register model, so a test can assert on them with `peek()` (ADR 0018) and the reset wait is skipped.

## Addendum: `into_alt`

`pin.into_alt(n)` (n a written number 0 to 9, else E0398) sets FUNCSEL to `n` and stops the SIO block driving the pin. The type is `Pin<GPn, Alt<n>>`; an alt pin has no `toggle` or `is_high` (E0395) and can be turned back into an output or input. There is no peripheral driver to hand it to yet.

## Not done

`board.kn` and board files that name pins (`val STATUS_LED = GP25`), pin-mux conflict reports with two call sites, passing pins to drivers (needs `consuming` and user generics), moves of a pin variable (`led.into_input()` leaves `led` usable), pull-ups and drive strength, and any chip but the RP2040. The QEMU target has no such pins: a program that uses them does not link there.

## Consequences

- `examples/blinky.kn` is the eight lines of the syntax tour, with two tests below it that use the SVD registers.
- Tests: `tests/check/pass/board_pins.kn`, five failing programs, the host tests of the example, and the RP2040 build tests.
