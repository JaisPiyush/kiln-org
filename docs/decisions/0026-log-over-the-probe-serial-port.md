# ADR 0026: `kiln run` shows the board's log from the probe's serial port

Status: Proposed

## Problem

The spec ("Probe access and logging in v0", step 4) says that until RTT works, `println` writes to UART0 (GP0/GP1) at 115200 baud, the debugprobe forwards that UART to the host as a USB serial port, and `kiln run` reads it. The `serialport` crate is MPL-2.0, so the device file is opened directly.

## Decisions

1. **After a BOOTSEL flash, `kiln run` looks for the port** for up to three seconds: `KILN_SERIAL` if set, else `/dev/cu.usbmodem*` (macOS) or `/dev/ttyACM*` (Linux). If one appears it is opened as a raw 115200 8N1 line with termios (`libc`, MIT or Apache-2.0; no other new dependency) and everything it sends goes to standard output until Ctrl-C.
2. **No port is not an error.** The flash worked; `kiln run` says there is no log to show and why, and exits 0.
3. **Windows** (`COMn`, which needs Win32 calls) is not done; `kiln run` says so.
4. **`probe-rs`:** the spec asks for `probe-rs` with `default-features = false` and `cargo deny check licenses` passing with no exception. Checked with 0.32: `serialport` (MPL-2.0) is a non-optional dependency whatever the features, so that cannot pass. The spec's fallback is a small CMSIS-DAP v2 client on `nusb` (`kiln-probe`) for flashing and RTT. It is not built: it cannot be tested without a probe and a board. Until then ADR 0022 stands: boot-drive flashing, with an installed `probe-rs` used if present.

## Consequences

- A test reads a message through a pseudo-terminal, which exercises the termios set-up, the read loop and the timeout. It has not been run against a real debugprobe.
