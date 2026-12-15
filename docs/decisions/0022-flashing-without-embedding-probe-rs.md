# ADR 0022: Flashing a Pico: the boot drive, and `probe-rs` stays optional

Status: Proposed

## Problem

ADR 0013 left one open question: `kiln run` shells out to `probe-rs`, which departs from the guide (only clang and lld are external, and the `probe-rs` crate sits behind `kiln-probe`). The guide's other rule is that dependencies are MIT, Apache, BSD, Zlib or ISC.

## Findings

Embedding the crate was tried (`probe-rs` 0.32 builds). Its dependency tree includes `serialport` 4.10, which is **MPL-2.0**, is not optional and cannot be turned off by a feature. That breaks the licence rule, so the crate is not added.

## Decisions

1. **`probe-rs` is not embedded.** There is no `kiln-probe` crate. The licence rule is kept as written; changing it is the owner's call and nothing here depends on that.
2. **`kiln run` for the RP2040 has two ways to flash, in this order:**
   1. `probe-rs`, if the user has installed it. It gives flashing, reset and the board log. This is an optional convenience, not a build requirement.
   2. The boot drive, with no extra tool: a Pico held in BOOTSEL mounts as a drive that holds `INFO_UF2.TXT`, and the UF2 is copied onto it. The board then restarts into the program. The drive is found under `/Volumes`, `/media/$USER`, `/run/media/$USER`, `/media`, `/mnt` and the Windows drive letters; `KILN_BOOTSEL_DIR` names one directly.
3. **With neither**, `kiln run` prints the three ways forward and exits 3 (environment problem).
4. **Logs:** `println` goes out of UART0 (ADR 0020); `kiln run` shows it from a debugprobe's serial port (ADR 0026), and any serial terminal on GP0 works.

## Not done

Streaming RTT (`log.info`) and flashing over SWD need a probe client. The spec's route is a small CMSIS-DAP v2 client on `nusb` (`kiln-probe`); see ADR 0026.

## Consequences

- Tests cover drive discovery and the copy (`bootsel` unit tests). Nothing here has talked to a real board.
- ADR 0013 decision 9 is superseded by this one for the flashing path.
