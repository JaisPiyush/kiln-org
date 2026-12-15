//! Turning linked output into things a board accepts: the RP2040 boot2 checksum, the loadable
//! bytes of an ELF file, and UF2 files. Pure functions over bytes; running clang and lld and
//! all file I/O belong to `kiln-cli`.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

/// The RP2040 boot ROM checks the first 256 bytes of flash: 252 bytes of code, then a CRC-32.
pub const BOOT2_SIZE: usize = 256;

/// CRC-32/MPEG-2: polynomial 0x04C11DB7, initial value 0xFFFFFFFF, no reflection, no final xor.
/// This is the variant the RP2040 boot ROM uses for the second-stage bootloader.
pub fn crc32_mpeg2(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Pads boot2 code with zeros to 252 bytes and appends its checksum (little-endian).
pub fn finish_boot2(code: &[u8]) -> Result<[u8; BOOT2_SIZE], String> {
    if code.len() > BOOT2_SIZE - 4 {
        return Err(format!(
            "boot2 is {} bytes; at most {} fit before the checksum",
            code.len(),
            BOOT2_SIZE - 4
        ));
    }
    let mut out = [0u8; BOOT2_SIZE];
    out[..code.len()].copy_from_slice(code);
    let crc = crc32_mpeg2(&out[..BOOT2_SIZE - 4]);
    out[BOOT2_SIZE - 4..].copy_from_slice(&crc.to_le_bytes());
    Ok(out)
}

/// One loadable piece of a program: where it goes in memory and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub addr: u32,
    pub data: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The bytes an ELF32 little-endian file loads, by physical address, in address order.
/// Segments with no file contents (`.bss`) are skipped: the startup code zeroes them.
pub fn elf_segments(elf: &[u8]) -> Result<Vec<Segment>, String> {
    let bad = || "not a valid 32-bit little-endian ELF file".to_string();
    if elf.get(..4) != Some(b"\x7fELF") || elf.get(4) != Some(&1) || elf.get(5) != Some(&1) {
        return Err(bad());
    }
    let phoff = u32_at(elf, 28).ok_or_else(bad)? as usize;
    let phentsize = u16_at(elf, 42).ok_or_else(bad)? as usize;
    let phnum = u16_at(elf, 44).ok_or_else(bad)? as usize;
    let mut out = Vec::new();
    for i in 0..phnum {
        let at = phoff + i * phentsize;
        let kind = u32_at(elf, at).ok_or_else(bad)?;
        let offset = u32_at(elf, at + 4).ok_or_else(bad)? as usize;
        let paddr = u32_at(elf, at + 12).ok_or_else(bad)?;
        let filesz = u32_at(elf, at + 16).ok_or_else(bad)? as usize;
        if kind != 1 || filesz == 0 {
            continue;
        }
        let data = elf.get(offset..offset + filesz).ok_or_else(bad)?;
        out.push(Segment {
            addr: paddr,
            data: data.to_vec(),
        });
    }
    out.sort_by_key(|s| s.addr);
    Ok(out)
}

/// How much of the chip a program uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    /// Bytes stored in flash: the code, constants and the load image of initialised data.
    pub flash: u64,
    /// Bytes of RAM at start-up: initialised data and zeroed data. The stack is not counted.
    pub ram: u64,
}

/// Where RAM starts on the Cortex-M parts Kiln builds for; flash lies below it.
const RAM_BASE: u32 = 0x2000_0000;

/// The flash and RAM an ELF32 little-endian file uses, from its loadable segments.
pub fn footprint(elf: &[u8]) -> Result<Footprint, String> {
    let bad = || "not a valid 32-bit little-endian ELF file".to_string();
    if elf.get(..4) != Some(b"\x7fELF") || elf.get(4) != Some(&1) || elf.get(5) != Some(&1) {
        return Err(bad());
    }
    let phoff = u32_at(elf, 28).ok_or_else(bad)? as usize;
    let phentsize = u16_at(elf, 42).ok_or_else(bad)? as usize;
    let phnum = u16_at(elf, 44).ok_or_else(bad)? as usize;
    let mut out = Footprint { flash: 0, ram: 0 };
    for i in 0..phnum {
        let at = phoff + i * phentsize;
        if u32_at(elf, at).ok_or_else(bad)? != 1 {
            continue;
        }
        let vaddr = u32_at(elf, at + 8).ok_or_else(bad)?;
        let paddr = u32_at(elf, at + 12).ok_or_else(bad)?;
        let filesz = u64::from(u32_at(elf, at + 16).ok_or_else(bad)?);
        let memsz = u64::from(u32_at(elf, at + 20).ok_or_else(bad)?);
        if paddr < RAM_BASE {
            out.flash += filesz;
        }
        if vaddr >= RAM_BASE {
            out.ram += memsz;
        }
    }
    Ok(out)
}

/// Joins segments into one image starting at `base`, filling gaps with zeros. Errors if a segment
/// lies below `base`.
pub fn flat_image(segments: &[Segment], base: u32) -> Result<Vec<u8>, String> {
    let mut img: Vec<u8> = Vec::new();
    for s in segments {
        let Some(start) = s.addr.checked_sub(base) else {
            return Err(format!(
                "segment at {:#x} lies below the image base {base:#x}",
                s.addr
            ));
        };
        let start = start as usize;
        if img.len() < start {
            img.resize(start, 0);
        }
        let end = start + s.data.len();
        if img.len() < end {
            img.resize(end, 0);
        }
        img[start..end].copy_from_slice(&s.data);
    }
    Ok(img)
}

/// The UF2 family id of the RP2040.
pub const UF2_FAMILY_RP2040: u32 = 0xE48B_FF56;

/// Encodes `image`, to be written at `base`, as a UF2 file of 256-byte payload blocks.
pub fn uf2(image: &[u8], base: u32, family: u32) -> Vec<u8> {
    const PAYLOAD: usize = 256;
    let blocks = image.len().div_ceil(PAYLOAD);
    let mut out = Vec::with_capacity(blocks * 512);
    for (n, chunk) in image.chunks(PAYLOAD).enumerate() {
        let words: [u32; 8] = [
            0x0A32_4655, // "UF2\n"
            0x9E5D_5157,
            0x0000_2000, // family id present
            base + (n * PAYLOAD) as u32,
            PAYLOAD as u32,
            n as u32,
            blocks as u32,
            family,
        ];
        for w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let mut data = [0u8; 476];
        data[..chunk.len()].copy_from_slice(chunk);
        out.extend_from_slice(&data);
        out.extend_from_slice(&0x0AB1_6F30u32.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_published_check_value() {
        // The standard check value of CRC-32/MPEG-2.
        assert_eq!(crc32_mpeg2(b"123456789"), 0x0376_E6E7);
    }

    #[test]
    fn boot2_is_padded_and_checksummed() {
        let b = finish_boot2(&[1, 2, 3]).unwrap();
        assert_eq!(&b[..3], &[1, 2, 3]);
        assert!(b[3..252].iter().all(|&x| x == 0));
        let crc = u32::from_le_bytes(b[252..].try_into().unwrap());
        assert_eq!(crc, crc32_mpeg2(&b[..252]));
        assert!(finish_boot2(&[0; 253]).is_err());
    }

    #[test]
    fn uf2_blocks_are_well_formed() {
        let f = uf2(&[7u8; 300], 0x1000_0000, UF2_FAMILY_RP2040);
        assert_eq!(f.len(), 2 * 512);
        let w = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
        assert_eq!(w(0), 0x0A32_4655);
        assert_eq!(w(12), 0x1000_0000);
        assert_eq!(w(524), 0x1000_0100); // second block starts 256 bytes on
        assert_eq!(w(24), 2); // block count
        assert_eq!(w(28), UF2_FAMILY_RP2040);
        assert_eq!(w(508), 0x0AB1_6F30);
    }

    #[test]
    fn flat_image_fills_gaps_and_rejects_low_segments() {
        let segs = vec![
            Segment {
                addr: 0x100,
                data: vec![1],
            },
            Segment {
                addr: 0x104,
                data: vec![2],
            },
        ];
        assert_eq!(flat_image(&segs, 0x100).unwrap(), vec![1, 0, 0, 0, 2]);
        assert!(flat_image(&segs, 0x200).is_err());
    }

    #[test]
    fn garbage_is_not_an_elf() {
        assert!(elf_segments(b"hello").is_err());
    }
}
