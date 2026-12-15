# ADR 0013: Projects, `kiln.toml` and the project commands

Status: Proposed (decision 9 superseded by ADR 0022)

## Problem

The Dec 28–30 milestone is "a fresh project flashes in one command". That needs a project layout, the `kiln.toml` file the spec describes, `kiln new`, build and run commands that find the project, and a way to build the project's own C files (the other half of `import c`). Flashing and `kiln fmt` are part of the milestone and are not done in this step.

## Decisions

1. **A project is a folder with `kiln.toml` and `src/main.kn`.** `kiln build`, `kiln run` and `kiln check` with no file look for `kiln.toml` in the current folder and then upward, so they work from `src/`. A folder argument (`kiln run examples/blinky`) works the same. A single `.kn` file still builds on its own for the emulator and `--target rp2040`.
2. **`kiln-manifest` is a new crate** that parses and checks `kiln.toml` text with `serde` and `toml` (both on the approved list). Unknown keys are errors, so `sorces = [...]` cannot silently do nothing. A bad file is exit status 2. `budget`, `build` and `deps` are accepted and ignored in v0, so a project written for a later version still loads.
3. **`[target] chip` is `rp2040` or `qemu-m0`.** `kiln new --board rp2040` (the default) writes the blinky; `--board qemu` writes a hello that `kiln run` prints.
4. **The template is `examples/blinky.kn`**, embedded in the binary with only the SVD path rewritten, so the example tested for size and checksum is the program new users get.
5. **Chip files ship inside `kiln`.** `import svd "RP2040.svd"` finds a file next to the program first and the built-in chip file second, so a new project needs no 2.5 MB copy. The file in `chips/` stays the single source.
6. **`[c]` builds the project's C files.** `sources` are files or `dir/*.c` patterns (a `*` in the last segment only), `include` are folders, and `defines` are integers or strings. All paths must be inside the project. The importing file's folder and the project root are always on the include path. Settings reach both clang and libclang, so a header is read the way it is compiled.
7. **Vendor C is compiled with the target flags but not `-Werror` or `-Wconversion`:** those flags are for code Kiln generates. Object files go in `target/`, never next to the source.
8. **Build output is `target/kiln/debug/`** (`name.elf`, and `name.uf2` for the RP2040); intermediate files are in `build/` below it. `kiln new` writes a `.gitignore` with `target/`.
9. **`kiln run` on the RP2040 runs `probe-rs`** if it is installed (`probe-rs run --chip RP2040 name.elf`, which flashes, resets and streams the log), and otherwise says how to install it and how to copy the UF2 by hand, with exit status 3. **This departs from the guide**, which says the only external programs are clang and lld and wraps the `probe-rs` crate in `kiln-probe`. Shelling out is interim: embedding the crate is a large dependency and cannot be tested without a board. It should be replaced, or the guide changed, before v0 is called done.

## Not done yet

`kiln fmt`; RTT log streaming through `kiln` itself; `board.kn` and a generated test in new projects; `kiln.lock`; release builds.

## Consequences

- The guide's "Project file" and "Commands" sections gain the v0 subset once this is accepted.
- No new error codes: project mistakes are usage errors (exit 2), reported by file and key rather than by code.
- Tests: `kiln-manifest` unit tests, and `crates/kiln-cli/tests/project.rs` (new project builds for the Pico, runs under QEMU, builds and links a project's C file, reports mistakes, and keeps the template equal to the example).

## Addendum: `[budget]` (ADR 0024)

`budget` is no longer ignored: see ADR 0024.
