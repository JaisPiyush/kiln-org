//! The RP2040 build: `examples/blinky.kn` must produce an image the boot ROM will accept.
//!
//! These tests need clang and lld but no board. They check what can be checked without hardware:
//! the boot2 checksum, the vector table, the size budget and that two builds are byte-identical.
//! Whether the LED actually blinks is checked by hand on a Pico (`tests/hw` comes later).
//! If clang or lld is missing the tests say so and pass, unless `KILN_REQUIRE_TOOLS` is set.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use kiln_cli::{compile_to_c, read_source, rp2040, toolchain};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tools_or_skip() -> Option<toolchain::Tools> {
    match toolchain::find_tools() {
        Ok(t) => Some(t),
        Err(missing) => {
            assert!(
                std::env::var_os("KILN_REQUIRE_TOOLS").is_none(),
                "tools required but missing: {missing:?}"
            );
            eprintln!("SKIPPED: missing {missing:?}");
            None
        }
    }
}

fn build_blinky(tools: &toolchain::Tools, tag: &str) -> rp2040::Rp2040Build {
    let path = root().join("examples/blinky.kn");
    let file = read_source(path.to_str().unwrap()).unwrap();
    let c = compile_to_c(&file, true).unwrap_or_else(|d| panic!("{d:?}"));
    let dir = std::env::temp_dir().join(format!("kiln-rp2040-{}-{tag}", std::process::id()));
    rp2040::build(tools, &c, &dir, "blinky", &toolchain::CBuild::default()).unwrap()
}

fn flash_image(elf: &Path) -> Vec<u8> {
    let bytes = std::fs::read(elf).unwrap();
    let segs: Vec<_> = kiln_link::elf_segments(&bytes)
        .unwrap()
        .into_iter()
        .filter(|s| (rp2040::FLASH_BASE..0x2000_0000).contains(&s.addr))
        .collect();
    kiln_link::flat_image(&segs, rp2040::FLASH_BASE).unwrap()
}

fn word(img: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(img[at..at + 4].try_into().unwrap())
}

#[test]
fn blinky_image_is_acceptable_to_the_boot_rom() {
    let Some(tools) = tools_or_skip() else {
        return;
    };
    let b = build_blinky(&tools, "image");
    let img = flash_image(&b.elf);

    // The boot ROM runs boot2 only if the CRC-32 of the first 252 bytes is stored after them.
    assert_eq!(
        kiln_link::crc32_mpeg2(&img[..252]),
        word(&img, 252),
        "boot2 checksum"
    );
    // boot2 starts with the SDK's `push {lr}` and loads the SSI address: a sanity check that this
    // really is the assembled W25Q080 stage, not zeros.
    assert_eq!(&img[..2], &[0x00, 0xb5], "boot2 starts with push {{lr}}");

    // The vector table sits at flash + 0x100, where boot2 points VTOR.
    let sp = word(&img, 0x100);
    let reset = word(&img, 0x104);
    assert_eq!(sp, 0x2004_0000, "initial stack pointer is the top of SRAM");
    assert_eq!(reset & 1, 1, "reset vector has the Thumb bit set");
    let reset_addr = reset & !1;
    assert!(
        (0x1000_0100..0x1000_0000 + img.len() as u32).contains(&reset_addr),
        "reset vector {reset:#x} points into the program"
    );
    // HardFault must not be zero: a fault would otherwise jump to address 0.
    assert_ne!(word(&img, 0x10c), 0);
}

#[test]
fn blinky_fits_the_size_budget() {
    let Some(tools) = tools_or_skip() else {
        return;
    };
    let img = flash_image(&build_blinky(&tools, "size").elf);
    // Developer guide: blinky is at most 1.5 KB of flash including the 256-byte boot2.
    assert!(img.len() <= 1536, "blinky is {} bytes of flash", img.len());
}

#[test]
fn building_twice_gives_identical_bytes() {
    let Some(tools) = tools_or_skip() else {
        return;
    };
    let a = build_blinky(&tools, "det-a");
    let b = build_blinky(&tools, "det-b");
    assert_eq!(
        std::fs::read(&a.elf).unwrap(),
        std::fs::read(&b.elf).unwrap(),
        "ELF"
    );
    assert_eq!(
        std::fs::read(&a.uf2).unwrap(),
        std::fs::read(&b.uf2).unwrap(),
        "UF2"
    );
}

#[test]
fn every_example_checks_cleanly() {
    let mut n = 0;
    for e in std::fs::read_dir(root().join("examples"))
        .unwrap()
        .flatten()
    {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "kn") {
            let file = read_source(p.to_str().unwrap()).unwrap();
            if let Err(d) = compile_to_c(&file, true) {
                panic!("{}:\n{}", p.display(), kiln_cli::render_all(&d, &file));
            }
            n += 1;
        }
    }
    assert!(n >= 1, "examples/ has no programs");
}

/// `println` goes out of UART0. There is no emulator for the RP2040 here, so this checks that the
/// program builds and that the image really holds the UART's data register address and the
/// crystal start-up.
#[test]
fn println_builds_for_the_pico_and_uses_uart0() {
    let Some(tools) = tools_or_skip() else {
        return;
    };
    let src = "fun main() {\n    println(\"hello {1 + 2}\")\n}\n";
    let file = kiln_diag::SourceFile::new("hello.kn".to_string(), src.to_string());
    let c = compile_to_c(&file, true).unwrap_or_else(|d| panic!("{d:?}"));
    let dir = std::env::temp_dir().join(format!("kiln-rp2040-{}-uart", std::process::id()));
    let b = rp2040::build(&tools, &c, &dir, "hello", &toolchain::CBuild::default()).unwrap();
    let img = flash_image(&b.elf);
    let has = |v: u32| img.windows(4).any(|w| w == v.to_le_bytes());
    assert!(has(0x4003_4000), "the UART0 address is missing");
    assert!(
        has(0x4002_4000),
        "the crystal oscillator address is missing"
    );
    assert!(img.len() <= 4096, "hello is {} bytes", img.len());
}
