//! Building a program for the Raspberry Pi RP2040: boot2, startup, linking, and a UF2 file.
//!
//! The boot2 sources (pico-sdk, BSD-3) are assembled on every build rather than checked in as a
//! binary, so the bytes on the chip can be traced to source. The checksum and the UF2 encoding
//! are `kiln-link`'s; this module only runs clang and lld and moves files.

use crate::toolchain::{CBuild, Tools, compile_c, compile_vendor, run, write_file};
use std::path::{Path, PathBuf};
use std::process::Command;

const STARTUP_C: &str = include_str!("../../../runtime/rp2040/startup.c");
const SUPPORT_C: &str = include_str!("../../../runtime/common/support.c");
const LINK_LD: &str = include_str!("../../../runtime/rp2040/link.ld");
const BOOT2_LD: &str = include_str!("../../../runtime/boot2/boot2.ld");

/// The boot2 source tree, as paths below one folder.
const BOOT2_FILES: &[(&str, &str)] = &[
    (
        "boot2_w25q080.S",
        include_str!("../../../runtime/boot2/boot2_w25q080.S"),
    ),
    (
        "asminclude/boot2_helpers/exit_from_boot2.S",
        include_str!("../../../runtime/boot2/asminclude/boot2_helpers/exit_from_boot2.S"),
    ),
    (
        "asminclude/boot2_helpers/read_flash_sreg.S",
        include_str!("../../../runtime/boot2/asminclude/boot2_helpers/read_flash_sreg.S"),
    ),
    (
        "asminclude/boot2_helpers/wait_ssi_ready.S",
        include_str!("../../../runtime/boot2/asminclude/boot2_helpers/wait_ssi_ready.S"),
    ),
    (
        "include/pico.h",
        include_str!("../../../runtime/boot2/include/pico.h"),
    ),
    (
        "include/pico/asm_helper.S",
        include_str!("../../../runtime/boot2/include/pico/asm_helper.S"),
    ),
    (
        "include/hardware/platform_defs.h",
        include_str!("../../../runtime/boot2/include/hardware/platform_defs.h"),
    ),
    (
        "include/hardware/regs/addressmap.h",
        include_str!("../../../runtime/boot2/include/hardware/regs/addressmap.h"),
    ),
    (
        "include/hardware/regs/m0plus.h",
        include_str!("../../../runtime/boot2/include/hardware/regs/m0plus.h"),
    ),
    (
        "include/hardware/regs/pads_qspi.h",
        include_str!("../../../runtime/boot2/include/hardware/regs/pads_qspi.h"),
    ),
    (
        "include/hardware/regs/ssi.h",
        include_str!("../../../runtime/boot2/include/hardware/regs/ssi.h"),
    ),
];

/// Where the RP2040 maps its flash; the UF2 file is addressed from here.
pub const FLASH_BASE: u32 = 0x1000_0000;

/// What a build produced.
pub struct Rp2040Build {
    pub elf: PathBuf,
    pub uf2: PathBuf,
}

/// Assembles and checksums boot2, returning its 256 bytes.
fn build_boot2(tools: &Tools, dir: &Path) -> Result<[u8; kiln_link::BOOT2_SIZE], String> {
    let src = dir.join("boot2");
    for (rel, text) in BOOT2_FILES {
        let p = src.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    let obj = src.join("boot2.o");
    run(
        Command::new(&tools.clang)
            .args(["--target=thumbv6m-none-eabi", "-mcpu=cortex-m0plus", "-c"])
            .arg("-I")
            .arg(src.join("include"))
            .arg("-I")
            .arg(src.join("asminclude"))
            .arg(src.join("boot2_w25q080.S"))
            .arg("-o")
            .arg(&obj),
        "clang (boot2)",
    )?;
    let ld = write_file(&src, "boot2.ld", BOOT2_LD)?;
    let raw = src.join("boot2.code");
    run(
        Command::new(&tools.lld)
            .arg("-T")
            .arg(&ld)
            .arg("--oformat=binary")
            .arg(&obj)
            .arg("-o")
            .arg(&raw),
        "lld (boot2)",
    )?;
    let code = std::fs::read(&raw).map_err(|e| format!("cannot read {}: {e}", raw.display()))?;
    kiln_link::finish_boot2(&code)
}

/// Builds `c_source` for the RP2040 into `dir/name.elf` and `dir/name.uf2`.
pub fn build(
    tools: &Tools,
    c_source: &str,
    dir: &Path,
    name: &str,
    cb: &CBuild,
) -> Result<Rp2040Build, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let boot2 = build_boot2(tools, dir)?;
    let boot2_bin = dir.join("boot2.bin");
    std::fs::write(&boot2_bin, boot2)
        .map_err(|e| format!("cannot write {}: {e}", boot2_bin.display()))?;
    let blob_s = write_file(
        dir,
        "boot2_blob.S",
        &format!(
            ".section .boot2,\"a\"\n.incbin \"{}\"\n",
            boot2_bin.display()
        ),
    )?;
    let blob_o = dir.join("boot2_blob.o");
    run(
        Command::new(&tools.clang)
            .args(["--target=thumbv6m-none-eabi", "-mcpu=cortex-m0plus", "-c"])
            .arg(&blob_s)
            .arg("-o")
            .arg(&blob_o),
        "clang (boot2 blob)",
    )?;

    let prog_c = write_file(dir, &format!("{name}.c"), c_source)?;
    let startup_c = write_file(dir, "startup.c", STARTUP_C)?;
    let support_c = write_file(dir, "support.c", SUPPORT_C)?;
    let ld = write_file(dir, "link.ld", LINK_LD)?;
    let prog_o = compile_c(
        tools,
        &prog_c,
        "clang (the generated C; this is a compiler bug)",
        cb,
    )?;
    let none = CBuild::default();
    let startup_o = compile_c(tools, &startup_c, "clang (the runtime)", &none)?;
    let support_o = compile_c(tools, &support_c, "clang (the runtime support)", &none)?;
    let vendor = compile_vendor(tools, cb, dir)?;
    let elf = dir.join(format!("{name}.elf"));
    run(
        Command::new(&tools.lld)
            .arg("-T")
            .arg(&ld)
            .arg("--gc-sections")
            .arg(&blob_o)
            .arg(&startup_o)
            .arg(&support_o)
            .arg(&prog_o)
            .args(&vendor)
            .arg("-o")
            .arg(&elf),
        "lld",
    )?;

    let bytes = std::fs::read(&elf).map_err(|e| format!("cannot read {}: {e}", elf.display()))?;
    let flash: Vec<_> = kiln_link::elf_segments(&bytes)?
        .into_iter()
        .filter(|s| s.addr >= FLASH_BASE && s.addr < 0x2000_0000)
        .collect();
    let image = kiln_link::flat_image(&flash, FLASH_BASE)?;
    let uf2 = dir.join(format!("{name}.uf2"));
    std::fs::write(
        &uf2,
        kiln_link::uf2(&image, FLASH_BASE, kiln_link::UF2_FAMILY_RP2040),
    )
    .map_err(|e| format!("cannot write {}: {e}", uf2.display()))?;
    Ok(Rp2040Build { elf, uf2 })
}
