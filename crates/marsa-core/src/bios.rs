// SPDX-License-Identifier: GPL-3.0-or-later
//! Legacy BIOS boot: patching GRUB's `boot.img` and `core.img` so they can be
//! written straight to a disk without `grub-install`.
//!
//! The on-disk layout (field offsets, blocklist format) is the one GRUB's own
//! installer produces. The offsets are facts of GRUB's boot-sector ABI, taken
//! from `include/grub/i386/pc/boot.h` and `util/setup.c` in GRUB 2.12 (see
//! THIRD_PARTY.md). This is a fresh implementation, not a copy of that code.

use crate::{Error, Result};

const SECTOR: usize = 512;
const KERNEL_SECTOR: usize = 0x5c; // u64: LBA of the first core.img sector
const BOOT_DRIVE: usize = 0x64; // u8: 0xff = use the BIOS-provided drive
const DRIVE_CHECK: usize = 0x66; // 2 bytes: replaced with NOPs for hard disks
const BPB_START: usize = 0x03;
const BPB_END: usize = 0x5a;
const TABLE_START: usize = 0x1b8; // disk signature + partition table + 0x55AA
const LIST_SIZE: usize = 12; // one blocklist entry
const KERNEL_SEG: u16 = 0x800;

/// Result of patching: the 512-byte boot sector and the padded core image.
pub struct BiosBoot {
    pub boot_sector: [u8; SECTOR],
    pub core: Vec<u8>,
}

/// Patch `boot.img` and `core.img`.
///
/// * `core_lba` - sector where core.img will be written (1 for MBR, the start
///   of the BIOS boot partition for GPT);
/// * `existing_sector0` - sector 0 as it will be on disk (partition table and
///   signature are carried over).
pub fn patch(
    boot_img: &[u8],
    core_img: &[u8],
    core_lba: u64,
    existing_sector0: &[u8; SECTOR],
) -> Result<BiosBoot> {
    if boot_img.len() != SECTOR {
        return Err(Error::Assets(format!(
            "boot.img must be 512 bytes, found {}",
            boot_img.len()
        )));
    }
    if core_img.len() < 2 * SECTOR {
        return Err(Error::Assets("core.img is implausibly small".into()));
    }
    let nsec = core_img.len().div_ceil(SECTOR);
    if nsec - 1 > u16::MAX as usize {
        return Err(Error::Assets(
            "core.img is too large for a single blocklist".into(),
        ));
    }

    let mut b = [0u8; SECTOR];
    b.copy_from_slice(boot_img);
    b[BPB_START..BPB_END].copy_from_slice(&existing_sector0[BPB_START..BPB_END]);
    b[BOOT_DRIVE] = 0xff;
    b[DRIVE_CHECK] = 0x90;
    b[DRIVE_CHECK + 1] = 0x90;
    b[KERNEL_SECTOR..KERNEL_SECTOR + 8].copy_from_slice(&core_lba.to_le_bytes());
    b[TABLE_START..SECTOR].copy_from_slice(&existing_sector0[TABLE_START..SECTOR]);

    let mut core = core_img.to_vec();
    core.resize(nsec * SECTOR, 0);
    // The first blocklist entry sits at the very end of the first core sector;
    // it describes every sector after that one. A zeroed entry below it is the
    // terminator.
    let first = SECTOR - LIST_SIZE;
    core[first - LIST_SIZE..first].fill(0);
    core[first..first + 8].copy_from_slice(&(core_lba + 1).to_le_bytes());
    core[first + 8..first + 10].copy_from_slice(&((nsec - 1) as u16).to_le_bytes());
    core[first + 10..first + 12]
        .copy_from_slice(&(KERNEL_SEG + (SECTOR as u16 >> 4)).to_le_bytes());

    Ok(BiosBoot {
        boot_sector: b,
        core,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_fields_where_grub_expects_them() {
        let boot = vec![0xAAu8; 512];
        let core = vec![0x55u8; 5 * 512 + 100]; // 6 sectors
        let mut s0 = [0u8; 512];
        s0[0x1b8..0x1bc].copy_from_slice(&[1, 2, 3, 4]);
        s0[446 + 4] = 0x83;
        s0[510] = 0x55;
        s0[511] = 0xAA;
        let r = patch(&boot, &core, 1, &s0).unwrap();
        assert_eq!(r.boot_sector[0x64], 0xff);
        assert_eq!(&r.boot_sector[0x66..0x68], &[0x90, 0x90]);
        assert_eq!(
            u64::from_le_bytes(r.boot_sector[0x5c..0x64].try_into().unwrap()),
            1
        );
        assert_eq!(&r.boot_sector[0x1b8..0x1bc], &[1, 2, 3, 4]);
        assert_eq!(&r.boot_sector[510..], &[0x55, 0xAA]);
        assert_eq!(r.core.len(), 6 * 512);
        // blocklist: start=2, len=5, segment=0x820
        let e = 512 - 12;
        assert_eq!(u64::from_le_bytes(r.core[e..e + 8].try_into().unwrap()), 2);
        assert_eq!(
            u16::from_le_bytes(r.core[e + 8..e + 10].try_into().unwrap()),
            5
        );
        assert_eq!(
            u16::from_le_bytes(r.core[e + 10..e + 12].try_into().unwrap()),
            0x820
        );
        assert!(r.core[e - 12..e].iter().all(|b| *b == 0));
    }

    #[test]
    fn rejects_bad_inputs() {
        let s0 = [0u8; 512];
        assert!(patch(&[0; 100], &[0; 2048], 1, &s0).is_err());
        assert!(patch(&[0; 512], &[0; 100], 1, &s0).is_err());
    }
}
