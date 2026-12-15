# ADR 0011: How `import svd` and `import c` are built in v0

Status: Proposed

## Problem

The Dec 25–27 milestone is "blinky runs on the Pico using a plain `loop` and a busy-wait delay", with `import c` through libclang, `import svd` for the RP2040 SVD, and typed register read/modify/write. The spec fixes the surface syntax but not the pieces in between.

## Decisions

1. **`kiln-svd` turns an SVD file into a small ordered model** (`Device` > `Peripheral` > `Register` > `Field`), so no later stage sees `svd-parser` types. Derived peripherals, clusters and arrays are expanded; everything is sorted by address then name for deterministic output.
2. **Field access is the authority.** Raspberry Pi's SVD states `access` on fields and leaves registers at the device default, so the checker rules on `ro`, `wo`, `rw` and `w1c` use the field's access.
3. **The vendor file is checked in untouched** at `chips/rp2040/RP2040.svd` with its BSD-3-Clause licence beside it. It is fetched once by a person, never by the compiler, which stays offline. `patch` directives and `svdtools` are not needed for the RP2040 and wait for the second chip.
4. **Register access is one volatile load or store per Kiln access** (developer guide, "The generated C", rule 5). `modify` is a read, a mask and a write; it is not atomic.
5. **`kiln-cimport` uses `clang-sys` against the libclang that ships with the bundled clang**, and is its own crate (a new stage is a new crate).

## Register access (decided while implementing)

6. **The caller loads SVD files; the checker does no I/O.** `kiln_check::check_with(parsed, &Hardware)` takes the parsed devices keyed by the file name written in `import svd`. A path is relative to the importing file. A file that cannot be loaded is E0202.
7. **A path is typed step by step:** alias, peripheral, register, then `read`, `write`, `modify` or `clear`. Unknown names are E0360. The SIO `SET`/`CLR`/`XOR` aliases are ordinary registers, because the SVD lists them that way.
8. **`read()` returns a snapshot.** Its fields are `bool` for one bit and `uN` otherwise, so `c.EN` and `c.COUNT` need no masks. A write-only field is E0361.
9. **`write(.{ F: v })` starts from the reset value**, so fields not named get their reset value, and ors in the named ones. **`modify` reads, keeps every unnamed field, and writes back.** Write-one-to-clear bits are never kept, so a `modify` cannot clear a flag by accident. `modify` on a register with no readable field is E0361.
10. **`clear(.FLAG)` writes a one to that `w1c` flag and zeros elsewhere.** Using it on any other field is E0362, as is writing a read-only field.
11. **Values are checked like any other typed value:** a constant must fit the field's width (E0304), and a one-bit field takes `0`, `1` or a `bool`. There is no raw whole-register access yet.
12. **The access is recorded by the checker** (`reg_ops`, `reg_fields`), so the backend needs no SVD. It emits one volatile load or store of the register's width per Kiln access; `modify` is a load, a mask and a store, and is not atomic.

## Building for the RP2040 (decided while implementing)

13. **The target is `kiln build --target rp2040`.** It produces an ELF and a UF2 file. `kiln run` stays QEMU-only.
14. **boot2 is assembled from the pico-sdk source on every build** (`runtime/boot2/`, BSD-3 licence beside it), not checked in as a binary. Files copied from the SDK are untouched; the one addition is `include/pico.h`, an empty shim. `kiln-link` pads it to 252 bytes and appends the CRC-32/MPEG-2 the boot ROM checks.
15. **A new crate `kiln-link`** holds the pure parts: the checksum, reading loadable segments out of an ELF, and UF2 encoding. Running clang and lld and all file I/O stay in `kiln-cli`, so the only external programs are still clang and lld.
16. **The runtime is split.** `runtime/common/support.c` has the arithmetic, compiler-support and memory routines every Cortex-M0 target needs. `runtime/qemu_m0/` and `runtime/rp2040/` hold startup and output.
17. **Output and panic are stubs on the RP2040:** `println` compiles and does nothing, and a panic halts. RTT and UART output arrive with the `kiln` tool.
18. **The busy-wait delay reads a register.** A plain counting loop is deleted by the optimiser, and Kiln has no `volatile` yet. Reading `SIO.CPUID` is a volatile load, so the loop stays.

## Consequences

- Spec, Grammar tab and developer guide are updated once this is accepted.
- `kiln-svd` is covered by tests against known RP2040 addresses (`SIO` at 0xd0000000, `GPIO_OE_SET` at 0x24, `GPIO25_CTRL` at 0xcc).
- Register semantics are covered by `tests/run/registers.kn`, which runs under QEMU against `tests/svd/mock.svd`, a made-up chip whose registers sit in RAM, and by the `reg_*` programs in `tests/check/`.
- New codes: E0202, E0360, E0361, E0362, E0364 (E0363 is unused; the constant-width error reuses E0304).
- `examples/blinky.kn` builds to 452 bytes of flash including boot2 (budget 1.5 KB). `crates/kiln-cli/tests/rp2040.rs` checks its boot2 checksum, vector table, size and byte-identical rebuilds.
- **No hardware has run yet.** The milestone's "blinky runs on the Pico" check needs a Pico and probe-rs, neither present on this machine.
