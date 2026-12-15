//! Flashing an RP2040 without a debug probe: the chip's boot ROM shows up as a USB drive when
//! BOOTSEL is held, and a UF2 file copied onto it is written to flash (ADR 0022).

use std::path::{Path, PathBuf};

/// The file the boot ROM puts on its drive; its presence is what identifies one.
const MARKER: &str = "INFO_UF2.TXT";

/// Where operating systems mount removable drives.
fn mount_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/Volumes")];
    if let Ok(user) = std::env::var("USER") {
        roots.push(PathBuf::from(format!("/media/{user}")));
        roots.push(PathBuf::from(format!("/run/media/{user}")));
    }
    roots.push(PathBuf::from("/media"));
    roots.push(PathBuf::from("/mnt"));
    // Windows has no mount directory: every drive letter is a root of its own.
    for letter in 'D'..='Z' {
        roots.push(PathBuf::from(format!("{letter}:\\")));
    }
    roots
}

/// The RP2040 boot drive, if one is mounted. `KILN_BOOTSEL_DIR` names one directly.
pub fn find_drive() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("KILN_BOOTSEL_DIR") {
        return is_boot_drive(Path::new(&dir)).then(|| PathBuf::from(dir));
    }
    find_drive_in(&mount_roots())
}

/// Looks one level below each root, and in each root itself (a Windows drive).
pub fn find_drive_in(roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        if is_boot_drive(root) {
            return Some(root.clone());
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        if let Some(found) = dirs.into_iter().find(|d| is_boot_drive(d)) {
            return Some(found);
        }
    }
    None
}

fn is_boot_drive(dir: &Path) -> bool {
    dir.join(MARKER).is_file()
}

/// Copies the image onto the drive. The board reboots into it as soon as the copy finishes.
pub fn flash(uf2: &Path, drive: &Path) -> Result<PathBuf, String> {
    let name = uf2
        .file_name()
        .ok_or_else(|| format!("{} is not a file", uf2.display()))?;
    let dest = drive.join(name);
    std::fs::copy(uf2, &dest).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    Ok(dest)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kiln-bootsel-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_the_drive_that_has_the_marker() {
        let root = scratch("find");
        std::fs::create_dir_all(root.join("Backup")).unwrap();
        std::fs::create_dir_all(root.join("RPI-RP2")).unwrap();
        std::fs::write(root.join("RPI-RP2").join(MARKER), "UF2 Bootloader").unwrap();
        assert_eq!(find_drive_in(std::slice::from_ref(&root)), Some(root.join("RPI-RP2")));
    }

    #[test]
    fn no_marker_means_no_drive() {
        let root = scratch("none");
        std::fs::create_dir_all(root.join("Backup")).unwrap();
        assert_eq!(find_drive_in(&[root, PathBuf::from("/no/such/dir")]), None);
    }

    #[test]
    fn flash_copies_the_image() {
        let root = scratch("copy");
        let drive = root.join("RPI-RP2");
        std::fs::create_dir_all(&drive).unwrap();
        let uf2 = root.join("blinky.uf2");
        std::fs::write(&uf2, b"image").unwrap();
        let dest = flash(&uf2, &drive).unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"image");
    }
}
