# ADR 0020: RP2040 clock and `println` over UART

Status: Proposed

## Problem

The v0 goal is a program that blinks an LED and prints over UART on a real Pico. Until now `println` on the RP2040 did nothing, and the chip ran on its ring oscillator, which is about 6.5 MHz and not accurate, so `every` intervals and any baud rate were guesses.

## Decisions

1. **Start-up switches the system clock to the 12 MHz crystal.** It starts the crystal oscillator, moves `clk_ref` and then `clk_sys` to it and enables `clk_peri`. The PLL stays off, so the core runs at 12 MHz and SysTick (ADR 0017) counts exactly. A solver for the clock tree is a v1 feature in the spec.
2. **`println` and panic messages go to UART0** on GP0 (TX) and GP1 (RX) at 115200 baud, 8N1, which is the serial port of a Pico probe. The UART is set up on the first character, so a program that never prints pays nothing for it. A newline is sent as `\r\n`.
3. **The formatting code is shared.** `kn_print_*` moved from the QEMU runtime to `runtime/common/support.c` and sits on a target's `kn_putc`; the QEMU target still uses semihosting, the RP2040 UART, the host test runner its own stdout.
4. **A panic on the RP2040** prints `panic: message` and stops the core.
5. **Not done:** RTT (the spec's deferred logging with `log.info`), reading from the UART, other pins or baud rates, and a PLL.

## Consequences

- The blinky image grows from 528 to 600 bytes of flash (budget 1.5 KB); a program with `println` is a few hundred bytes more.
- The registers and bit numbers come from the RP2040 SVD and datasheet. The build test checks that the image holds the UART0 and crystal addresses. **No board has run this code**, and QEMU has no RP2040 model, so the baud divisor (6, 33 for 12 MHz) and the start-up sequence are unverified.
