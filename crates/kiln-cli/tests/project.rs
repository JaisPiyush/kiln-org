//! Projects: `kiln new`, `kiln.toml`, and building with C sources of the project's own.
//!
//! Needs clang, lld and QEMU (and libclang for `import c`); without them the tests say so and
//! pass, unless `KILN_REQUIRE_TOOLS` is set.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cli::project::{self, Failure};
use kiln_cli::toolchain;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kiln-proj-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn tools_or_skip() -> Option<toolchain::Tools> {
    match toolchain::find_tools() {
        Ok(t) if t.qemu.is_some() => Some(t),
        other => {
            assert!(
                std::env::var_os("KILN_REQUIRE_TOOLS").is_none(),
                "tools required but missing: {:?}",
                other.err()
            );
            eprintln!("SKIPPED: clang, lld or qemu is missing");
            None
        }
    }
}

fn usage(f: Result<project::Project, Failure>) -> String {
    match f {
        Err(Failure::Usage(m)) => m,
        Err(_) => panic!("expected a usage error"),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn a_new_project_loads_and_builds_for_the_pico() {
    let Some(tools) = tools_or_skip() else { return };
    let dir = temp("new-rp2040");
    let root = project::create(&dir, "blinky", "rp2040").unwrap();
    for f in ["kiln.toml", "src/main.kn", ".gitignore"] {
        assert!(root.join(f).is_file(), "{f} was not created");
    }
    let p = project::find(&root.join("src"))
        .ok()
        .expect("found from a subfolder");
    assert_eq!(p.manifest.package.name, "blinky");
    let built = project::build(&p, &tools).ok().expect("builds");
    assert!(built.elf.ends_with("target/kiln/debug/blinky.elf"));
    let uf2 = std::fs::read(built.uf2.unwrap()).unwrap();
    assert_eq!(uf2.len() % 512, 0);
    // Nothing is written outside `target/`.
    let mut top: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(top, [".gitignore", "kiln.toml", "src", "target"]);
}

#[test]
fn a_new_qemu_project_runs() {
    let Some(tools) = tools_or_skip() else { return };
    let dir = temp("new-qemu");
    let root = project::create(&dir, "hello", "qemu").unwrap();
    let p = project::find(&root).ok().unwrap();
    let built = project::build(&p, &tools).ok().unwrap();
    let r = toolchain::run_qemu(&tools, &built.elf, Duration::from_secs(30)).unwrap();
    assert_eq!(r.stdout, "hello from kiln\n");
    assert_eq!(r.code, Some(0));
}

/// The project's own C file is compiled and linked; its include folder and `define` reach both
/// the C compiler and libclang (for `import c`).
#[test]
fn project_c_sources_are_built_and_linked() {
    let Some(tools) = tools_or_skip() else { return };
    let root = temp("c-sources");
    write(
        &root,
        "kiln.toml",
        "[package]\nname = \"cproj\"\n\n[target]\nchip = \"qemu-m0\"\n\n[c]\nsources = [\"c/*.c\"]\ninclude = [\"c\"]\ndefines = { LIB_BIAS = 3 }\n",
    );
    write(
        &root,
        "c/lib.h",
        "#pragma once\n#include <stdint.h>\n#if LIB_BIAS > 100\n#define LIB_HUGE 1\n#endif\n#define LIB_SCALE 10\nuint32_t lib_square(uint32_t x);\nextern uint32_t lib_calls;\nuint32_t lib_count(void);\n",
    );
    write(
        &root,
        "c/lib.c",
        "#include \"lib.h\"\nuint32_t lib_calls;\nuint32_t lib_square(uint32_t x)\n{\n    lib_calls++;\n    return x * x + LIB_BIAS;\n}\nuint32_t lib_count(void) { return lib_calls; }\n",
    );
    write(
        &root,
        "src/main.kn",
        "import c \"lib.h\" as lib\n\nfun main() {\n    val a = lib.lib_square(7)\n    val b = lib.lib_square(lib.LIB_SCALE)\n    println(\"{a} {b} {lib.lib_count()}\")\n}\n",
    );
    let p = project::find(&root).ok().unwrap();
    let built = match project::build(&p, &tools) {
        Ok(b) => b,
        Err(Failure::Program(d, f)) => panic!("{}", kiln_cli::render_all(&d, &f)),
        Err(Failure::Usage(m) | Failure::Env(m) | Failure::Budget(m)) => panic!("{m}"),
    };
    let r = toolchain::run_qemu(&tools, &built.elf, Duration::from_secs(30)).unwrap();
    // 7*7+3, 10*10+3, two calls so far.
    assert_eq!(r.stdout, "52 103 2\n");
    // The object files stay under target/.
    assert!(!root.join("c/lib.o").exists());
}

/// An `@export` function can be called from C, and a slice arrives as a pointer and a length.
#[test]
fn exported_functions_are_callable_from_c() {
    let Some(tools) = tools_or_skip() else { return };
    let root = temp("export");
    write(
        &root,
        "kiln.toml",
        "[package]\nname = \"exp\"\n\n[target]\nchip = \"qemu-m0\"\n\n[c]\nsources = [\"c/*.c\"]\ninclude = [\"c\"]\n",
    );
    write(
        &root,
        "c/glue.h",
        "#pragma once\n#include <stdint.h>\nuint32_t glue_run(void);\n",
    );
    write(
        &root,
        "c/glue.c",
        "#include \"glue.h\"\n#include <stdbool.h>\nuint32_t double_it(uint32_t x);\nuint32_t sum_bytes(const uint8_t *p, uint32_t n);\nbool is_big(uint32_t x);\nuint32_t glue_run(void)\n{\n    static const uint8_t data[4] = {1, 2, 3, 4};\n    return double_it(21) + sum_bytes(data, 4) + (is_big(9) ? 1000u : 0u);\n}\n",
    );
    write(
        &root,
        "src/main.kn",
        "import c \"glue.h\" as glue\n\n@export\nfun double_it(x: u32): u32 {\n    return x * 2\n}\n\n@export\nfun sum_bytes(data: Slice<u8>): u32 {\n    var total: u32 = 0\n    for b in data {\n        total += b as u32\n    }\n    return total\n}\n\n@export\nfun is_big(x: u32): bool {\n    return x > 5\n}\n\nfun main() {\n    println(\"{glue.glue_run()}\")\n}\n",
    );
    let p = project::find(&root).ok().unwrap();
    let built = match project::build(&p, &tools) {
        Ok(b) => b,
        Err(Failure::Program(d, f)) => panic!("{}", kiln_cli::render_all(&d, &f)),
        Err(Failure::Usage(m) | Failure::Env(m) | Failure::Budget(m)) => panic!("{m}"),
    };
    let r = toolchain::run_qemu(&tools, &built.elf, Duration::from_secs(30)).unwrap();
    // 42 + 10 + 1000
    assert_eq!(r.stdout, "1052\n");
    // The build also writes the header that declares the exports.
    let header = std::fs::read_to_string(root.join("target/kiln/debug/exp.h")).unwrap();
    assert!(header.contains("uint32_t double_it(uint32_t x);"), "{header}");
    assert!(header.contains("bool is_big(uint32_t x);"), "{header}");
}

#[test]
fn mistakes_in_the_project_are_usage_errors() {
    let dir = temp("mistakes");
    assert!(usage(project::find(&dir)).contains("kiln new"));

    write(&dir, "kiln.toml", "[package]\nname = \"x\"\n");
    assert!(usage(project::find(&dir)).contains("target"));

    write(
        &dir,
        "kiln.toml",
        "[package]\nname = \"x\"\n[target]\nchip = \"rp2040\"\n[c]\nsources = [\"nothing/*.c\"]\n",
    );
    let p = project::find(&dir).ok().unwrap();
    match project::c_build(&p) {
        Err(Failure::Usage(m)) => assert!(m.contains("nothing/*.c"), "{m}"),
        _ => panic!("a pattern that matches nothing is an error"),
    }

    assert!(project::create(&dir, "bad name", "rp2040").is_err());
    assert!(project::create(&dir, "ok", "avr").is_err());
}

#[test]
fn program_errors_are_reported_with_the_source() {
    let Some(tools) = tools_or_skip() else { return };
    let root = temp("program-error");
    write(
        &root,
        "kiln.toml",
        "[package]\nname = \"x\"\n[target]\nchip = \"qemu-m0\"\n",
    );
    write(
        &root,
        "src/main.kn",
        "fun main() {\n    val x: u8 = 300\n}\n",
    );
    let p = project::find(&root).ok().unwrap();
    match project::build(&p, &tools) {
        Err(Failure::Program(d, file)) => {
            assert_eq!(d.len(), 1);
            assert!(file.name.ends_with("main.kn"));
        }
        _ => panic!("expected a program error"),
    }
}

/// The project `kiln new` writes is `examples/blinky.kn`, so the example that is tested for size
/// and checksum is the one new users get.
#[test]
fn the_template_is_the_blinky_example() {
    let files = project::scaffold("blinky", "rp2040").unwrap();
    let main = &files.iter().find(|(p, _)| *p == "src/main.kn").unwrap().1;
    let example = std::fs::read_to_string(root().join("examples/blinky.kn")).unwrap();
    let norm = |s: &str| s.replace("../chips/rp2040/RP2040.svd", "RP2040.svd");
    assert_eq!(norm(&example), *main);
}

#[test]
fn the_header_lists_the_exported_functions() {
    let h = kiln_cli::export_header(
        "crc-16",
        &["uint16_t crc16(const uint8_t *data, uint32_t data_len, uint16_t seed)".to_string()],
    );
    assert!(h.contains("#ifndef KILN_CRC_16_H"));
    assert!(h.contains("uint16_t crc16(const uint8_t *data, uint32_t data_len, uint16_t seed);"));
    assert!(h.contains("#include <stdint.h>"));
}

#[test]
fn a_program_inside_its_budget_builds() {
    let Some(tools) = tools_or_skip() else { return };
    let dir = temp("budget-ok");
    let root = project::create(&dir, "fits", "rp2040").unwrap();
    let toml = std::fs::read_to_string(root.join("kiln.toml")).unwrap();
    write(
        &root,
        "kiln.toml",
        &format!("{toml}\n[budget]\nflash = \"2 KB\"\nram = \"1 KB\"\n"),
    );
    let p = project::find(&root).ok().unwrap();
    assert!(project::build(&p, &tools).is_ok());
}

#[test]
fn a_program_over_its_budget_fails_and_says_by_how_much() {
    let Some(tools) = tools_or_skip() else { return };
    let dir = temp("budget-over");
    let root = project::create(&dir, "toobig", "rp2040").unwrap();
    let toml = std::fs::read_to_string(root.join("kiln.toml")).unwrap();
    write(
        &root,
        "kiln.toml",
        &format!("{toml}\n[budget]\nflash = \"512 B\"\n"),
    );
    let p = project::find(&root).ok().unwrap();
    match project::build(&p, &tools) {
        Err(Failure::Budget(m)) => {
            assert!(m.contains("of flash, over the budget of 512 bytes"), "{m}");
        }
        _ => panic!("expected a budget failure"),
    }
}

#[test]
fn a_bad_budget_is_a_usage_error() {
    let dir = temp("budget-bad");
    write(
        &dir,
        "kiln.toml",
        "[package]\nname = \"x\"\n[target]\nchip = \"rp2040\"\n[budget]\nflash = \"lots\"\n",
    );
    let m = usage(project::find(&dir));
    assert!(m.contains("is not a size"), "{m}");
    write(
        &dir,
        "kiln.toml",
        "[package]\nname = \"x\"\n[target]\nchip = \"rp2040\"\n[budget]\nflash = \"3 parsecs\"\n",
    );
    let m = usage(project::find(&dir));
    assert!(m.contains("use B, KB or MB"), "{m}");
}

fn board_project(tag: &str, main: &str) -> PathBuf {
    let root = temp(tag);
    write(
        &root,
        "kiln.toml",
        "[package]\nname = \"bp\"\n\n[target]\nboard = \"rp2040-pico\"\n",
    );
    write(&root, "src/main.kn", main);
    root
}

fn errors_of(root: &Path) -> String {
    let p = project::find(root).ok().unwrap();
    match project::check(&p) {
        Err(Failure::Program(d, f)) => kiln_cli::render_all(&d, &f),
        Ok(()) => String::new(),
        Err(_) => panic!("expected a program error"),
    }
}

#[test]
fn a_board_names_the_chip_and_its_pins() {
    let root = board_project(
        "board-ok",
        "import board.{Peripherals, LED}\n\napp Demo {\n    task main(p: Peripherals) {\n        var led = p.LED.into_output()\n        every 500.ms { led.toggle() }\n    }\n}\n",
    );
    let p = project::find(&root).ok().unwrap();
    assert_eq!(p.chip, "rp2040");
    assert_eq!(errors_of(&root), "");
}

#[test]
fn a_board_name_and_its_chip_pin_are_one_pin() {
    let root = board_project(
        "board-twice",
        "import board.{Peripherals, LED}\n\napp Demo {\n    task main(p: Peripherals) {\n        val a = p.LED.into_output()\n        val b = p.GP25.into_input()\n    }\n}\n",
    );
    let e = errors_of(&root);
    assert!(e.contains("E0412"), "{e}");
}

#[test]
fn importing_a_name_the_board_lacks_is_an_error() {
    let root = board_project(
        "board-missing",
        "import board.{Peripherals, SERVO}\n\napp Demo {\n    task main(p: Peripherals) {\n    }\n}\n",
    );
    let e = errors_of(&root);
    assert!(e.contains("E0394") && e.contains("LED"), "{e}");
}

#[test]
fn a_project_can_bring_its_own_board() {
    let root = board_project(
        "board-own",
        "import board.{Peripherals, STATUS}\n\napp Demo {\n    task main(p: Peripherals) {\n        val s = p.STATUS.into_output()\n        s.set_high()\n    }\n}\n",
    );
    write(
        &root,
        "kiln.toml",
        "[package]\nname = \"bp\"\n\n[target]\nboard = \"mine\"\n",
    );
    write(
        &root,
        "boards/mine/board.kn",
        "import chips.rp2040 as chip\n\n@board\nstruct Mine {\n    val chip = chip\n    val STATUS = chip.GP7\n}\n",
    );
    assert_eq!(errors_of(&root), "");
}

#[test]
fn board_and_chip_together_are_a_usage_error() {
    let dir = temp("board-both");
    write(
        &dir,
        "kiln.toml",
        "[package]\nname = \"x\"\n[target]\nboard = \"rp2040-pico\"\nchip = \"rp2040\"\n",
    );
    assert!(usage(project::find(&dir)).contains("not both"));
    write(&dir, "kiln.toml", "[package]\nname = \"x\"\n[target]\nboard = \"nope\"\n");
    assert!(usage(project::find(&dir)).contains("is not a board"));
}
