// SPDX-License-Identifier: GPL-3.0-or-later
//! Disk layout planning and MBR / GPT writers (written from the UEFI and
//! PC partitioning specifications).
//!
//! Layout, in disk order:
//! * MBR: `[1] data` `[2] EFI system partition` (BIOS core.img lives in the
//!   gap before partition 1).
//! * GPT: `[1] data` `[2] EFI system partition` `[3] BIOS boot partition`.
//!
//! The data partition comes first so Windows, which historically only mounts
//! the first partition of a removable drive, can still see it.

use std::io::{Read, Seek, SeekFrom};

use crate::{Error, Result};

pub const SECTOR: u64 = 512;
pub const MIB: u64 = 1 << 20;
const ALIGN: u64 = 2048; // 1 MiB in sectors

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    Mbr,
    Gpt,
}

impl Table {
    pub fn as_str(self) -> &'static str {
        match self {
            Table::Mbr => "mbr",
            Table::Gpt => "gpt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFs {
    Ext4,
    Exfat,
    Ntfs,
}

impl DataFs {
    pub fn as_str(self) -> &'static str {
        match self {
            DataFs::Ext4 => "ext4",
            DataFs::Exfat => "exfat",
            DataFs::Ntfs => "ntfs",
        }
    }
    fn mbr_type(self) -> u8 {
        match self {
            DataFs::Ext4 => 0x83,
            DataFs::Exfat | DataFs::Ntfs => 0x07,
        }
    }
    fn gpt_type(self) -> &'static str {
        match self {
            DataFs::Ext4 => GUID_LINUX_DATA,
            DataFs::Exfat | DataFs::Ntfs => GUID_MS_BASIC_DATA,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Data,
    Esp,
    BiosBoot,
    Other,
}

#[derive(Debug, Clone)]
pub struct Part {
    /// 1-based partition number.
    pub index: u8,
    pub start: u64,
    pub sectors: u64,
    pub kind: PartKind,
    pub name: String,
    pub fs: Option<DataFs>,
}

impl Part {
    pub fn offset_bytes(&self) -> u64 {
        self.start * SECTOR
    }
    pub fn size_bytes(&self) -> u64 {
        self.sectors * SECTOR
    }
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub table: Table,
    pub total_sectors: u64,
    pub parts: Vec<Part>,
}

const GUID_ESP: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
const GUID_MS_BASIC_DATA: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const GUID_LINUX_DATA: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const GUID_BIOS_BOOT: &str = "21686148-6449-6E6F-744E-656564454649";

impl Layout {
    /// Plan a layout for a disk of `total_bytes`.
    pub fn plan(total_bytes: u64, table: Table, fs: DataFs, esp_mib: u64) -> Result<Self> {
        let total = total_bytes / SECTOR;
        let esp = esp_mib * MIB / SECTOR;
        if esp_mib < 33 {
            return Err(Error::Layout(
                "the EFI partition must be at least 33 MiB (FAT32 minimum)".into(),
            ));
        }
        if table == Table::Mbr && total > u32::MAX as u64 {
            return Err(Error::Layout(
                "MBR cannot address more than 2 TiB; use --table gpt".into(),
            ));
        }
        let down = |v: u64| v / ALIGN * ALIGN;
        let (esp_start, bios_start) = match table {
            Table::Mbr => (down(total - esp), None),
            Table::Gpt => {
                let last_usable = total.saturating_sub(34);
                let bios = down(last_usable + 1 - ALIGN);
                (down(bios - esp), Some(bios))
            }
        };
        let data_start = ALIGN;
        if esp_start <= data_start || (esp_start - data_start) * SECTOR < 64 * MIB {
            return Err(Error::Layout(format!(
                "disk of {} MiB is too small: need room for a {esp_mib} MiB EFI partition and at least 64 MiB of data",
                total_bytes / MIB
            )));
        }
        let mut parts = vec![
            Part {
                index: 1,
                start: data_start,
                sectors: esp_start - data_start,
                kind: PartKind::Data,
                name: "MARSA".into(),
                fs: Some(fs),
            },
            Part {
                index: 2,
                start: esp_start,
                sectors: esp,
                kind: PartKind::Esp,
                name: "MARSAEFI".into(),
                fs: None,
            },
        ];
        if let Some(b) = bios_start {
            parts.push(Part {
                index: 3,
                start: b,
                sectors: ALIGN,
                kind: PartKind::BiosBoot,
                name: "BIOSBOOT".into(),
                fs: None,
            });
        }
        Ok(Self {
            table,
            total_sectors: total,
            parts,
        })
    }

    pub fn find(&self, kind: PartKind) -> Option<&Part> {
        self.parts.iter().find(|p| p.kind == kind)
    }

    /// First sector where the BIOS core image goes, and how many sectors it may use.
    pub fn bios_embed(&self) -> Option<(u64, u64)> {
        match self.table {
            Table::Mbr => {
                let first = self.parts.iter().map(|p| p.start).min()?;
                Some((1, first - 1))
            }
            Table::Gpt => self.find(PartKind::BiosBoot).map(|p| (p.start, p.sectors)),
        }
    }
}

// ---------------------------------------------------------------------------
// MBR

fn lba_to_chs(lba: u64) -> [u8; 3] {
    const HEADS: u64 = 255;
    const SPT: u64 = 63;
    let (c, h, s) = if lba >= 1024 * HEADS * SPT {
        (1023, HEADS - 1, SPT)
    } else {
        (lba / (HEADS * SPT), (lba / SPT) % HEADS, lba % SPT + 1)
    };
    [h as u8, (((c >> 2) & 0xc0) | s) as u8, (c & 0xff) as u8]
}

/// Build sector 0 for an MBR layout. `boot_code` (up to 440 bytes) is placed
/// in front, `disk_signature` follows it.
pub fn build_mbr(layout: &Layout, boot_code: &[u8], disk_signature: u32) -> Result<[u8; 512]> {
    if layout.table != Table::Mbr {
        return Err(Error::Layout("build_mbr needs an MBR layout".into()));
    }
    let mut s = [0u8; 512];
    let n = boot_code.len().min(440);
    s[..n].copy_from_slice(&boot_code[..n]);
    s[440..444].copy_from_slice(&disk_signature.to_le_bytes());
    for p in &layout.parts {
        let ty = match p.kind {
            PartKind::Data => p.fs.unwrap_or(DataFs::Ext4).mbr_type(),
            PartKind::Esp => 0xEF,
            _ => continue,
        };
        let e = 446 + (p.index as usize - 1) * 16;
        s[e] = u8::from(p.kind == PartKind::Esp) * 0x80; // ESP is the "active" partition
        s[e + 1..e + 4].copy_from_slice(&lba_to_chs(p.start));
        s[e + 4] = ty;
        s[e + 5..e + 8].copy_from_slice(&lba_to_chs(p.start + p.sectors - 1));
        s[e + 8..e + 12].copy_from_slice(&(p.start as u32).to_le_bytes());
        s[e + 12..e + 16].copy_from_slice(&(p.sectors as u32).to_le_bytes());
    }
    s[510] = 0x55;
    s[511] = 0xAA;
    Ok(s)
}

// ---------------------------------------------------------------------------
// GPT

pub struct GptBlobs {
    /// Protective MBR (sector 0).
    pub protective_mbr: [u8; 512],
    /// Primary header (LBA 1), padded to one sector.
    pub primary_header: [u8; 512],
    /// Partition entry array (LBA 2..33).
    pub entries: Vec<u8>,
    /// Backup header (last LBA).
    pub backup_header: [u8; 512],
    /// LBA where the backup entry array goes.
    pub backup_entries_lba: u64,
}

fn guid_bytes(s: &str) -> [u8; 16] {
    let hex: Vec<u8> = s.bytes().filter(|b| *b != b'-').collect();
    let byte = |i: usize| -> u8 {
        let h = |c: u8| (c as char).to_digit(16).expect("valid GUID") as u8;
        h(hex[i * 2]) << 4 | h(hex[i * 2 + 1])
    };
    let b: Vec<u8> = (0..16).map(byte).collect();
    let mut o = [0u8; 16];
    // first three fields are little-endian on disk
    o[0..4].copy_from_slice(&[b[3], b[2], b[1], b[0]]);
    o[4..6].copy_from_slice(&[b[5], b[4]]);
    o[6..8].copy_from_slice(&[b[7], b[6]]);
    o[8..16].copy_from_slice(&b[8..16]);
    o
}

fn random_guid() -> [u8; 16] {
    let u = uuid::Uuid::new_v4();
    // Store as given: the bytes are random anyway.
    *u.as_bytes()
}

pub fn build_gpt(layout: &Layout, boot_code: &[u8]) -> Result<GptBlobs> {
    if layout.table != Table::Gpt {
        return Err(Error::Layout("build_gpt needs a GPT layout".into()));
    }
    let total = layout.total_sectors;
    let disk_guid = random_guid();

    let mut entries = vec![0u8; 128 * 128];
    for p in &layout.parts {
        let ty = match p.kind {
            PartKind::Data => p.fs.unwrap_or(DataFs::Ext4).gpt_type(),
            PartKind::Esp => GUID_ESP,
            PartKind::BiosBoot => GUID_BIOS_BOOT,
            PartKind::Other => continue,
        };
        let e = (p.index as usize - 1) * 128;
        entries[e..e + 16].copy_from_slice(&guid_bytes(ty));
        entries[e + 16..e + 32].copy_from_slice(&random_guid());
        entries[e + 32..e + 40].copy_from_slice(&p.start.to_le_bytes());
        entries[e + 40..e + 48].copy_from_slice(&(p.start + p.sectors - 1).to_le_bytes());
        // attributes stay 0
        for (i, u) in p.name.encode_utf16().take(36).enumerate() {
            entries[e + 56 + i * 2..e + 58 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    let entries_crc = crc32fast::hash(&entries);

    let header = |my: u64, alt: u64, entries_lba: u64| -> [u8; 512] {
        let mut h = [0u8; 512];
        h[0..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&my.to_le_bytes());
        h[32..40].copy_from_slice(&alt.to_le_bytes());
        h[40..48].copy_from_slice(&34u64.to_le_bytes());
        h[48..56].copy_from_slice(&(total - 34).to_le_bytes());
        h[56..72].copy_from_slice(&disk_guid);
        h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
        let crc = crc32fast::hash(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    };

    let mut mbr = [0u8; 512];
    let n = boot_code.len().min(440);
    mbr[..n].copy_from_slice(&boot_code[..n]);
    let e = 446;
    mbr[e + 1..e + 4].copy_from_slice(&[0, 2, 0]);
    mbr[e + 4] = 0xEE;
    mbr[e + 5..e + 8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    mbr[e + 8..e + 12].copy_from_slice(&1u32.to_le_bytes());
    let prot = (total - 1).min(u32::MAX as u64) as u32;
    mbr[e + 12..e + 16].copy_from_slice(&prot.to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    Ok(GptBlobs {
        protective_mbr: mbr,
        primary_header: header(1, total - 1, 2),
        entries,
        backup_header: header(total - 1, 1, total - 33),
        backup_entries_lba: total - 33,
    })
}

// ---------------------------------------------------------------------------
// Reading an existing disk

/// Read the partition layout of a disk or image written by Marsa (or any MBR /
/// GPT disk; unknown partitions are reported as `Other`).
pub fn read_layout<R: Read + Seek>(r: &mut R) -> Result<Layout> {
    let total_bytes = r.seek(SeekFrom::End(0))?;
    let total = total_bytes / SECTOR;
    let mut s0 = [0u8; 512];
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut s0)?;
    if s0[510] != 0x55 || s0[511] != 0xAA {
        return Err(Error::Layout(
            "no partition table found (missing 0x55AA signature)".into(),
        ));
    }
    let protective = (0..4).any(|i| s0[446 + i * 16 + 4] == 0xEE);
    if !protective {
        let mut parts = Vec::new();
        for i in 0..4 {
            let e = 446 + i * 16;
            let ty = s0[e + 4];
            let start = u32::from_le_bytes(s0[e + 8..e + 12].try_into().unwrap()) as u64;
            let sectors = u32::from_le_bytes(s0[e + 12..e + 16].try_into().unwrap()) as u64;
            if ty == 0 || sectors == 0 {
                continue;
            }
            let (kind, fs) = match ty {
                0xEF => (PartKind::Esp, None),
                0x83 => (PartKind::Data, Some(DataFs::Ext4)),
                0x07 => (PartKind::Data, Some(DataFs::Exfat)),
                _ => (PartKind::Other, None),
            };
            parts.push(Part {
                index: i as u8 + 1,
                start,
                sectors,
                kind,
                name: String::new(),
                fs,
            });
        }
        return Ok(Layout {
            table: Table::Mbr,
            total_sectors: total,
            parts,
        });
    }

    let mut h = [0u8; 512];
    r.seek(SeekFrom::Start(SECTOR))?;
    r.read_exact(&mut h)?;
    if &h[0..8] != b"EFI PART" {
        return Err(Error::Layout(
            "protective MBR present but no GPT header".into(),
        ));
    }
    let entries_lba = u64::from_le_bytes(h[72..80].try_into().unwrap());
    let n = u32::from_le_bytes(h[80..84].try_into().unwrap()) as usize;
    let sz = u32::from_le_bytes(h[84..88].try_into().unwrap()) as usize;
    if !(128..=512).contains(&sz) || n > 256 {
        return Err(Error::Layout("implausible GPT entry table".into()));
    }
    let mut ent = vec![0u8; n * sz];
    r.seek(SeekFrom::Start(entries_lba * SECTOR))?;
    r.read_exact(&mut ent)?;
    let esp = guid_bytes(GUID_ESP);
    let bios = guid_bytes(GUID_BIOS_BOOT);
    let ms = guid_bytes(GUID_MS_BASIC_DATA);
    let lx = guid_bytes(GUID_LINUX_DATA);
    let mut parts = Vec::new();
    for i in 0..n {
        let e = &ent[i * sz..(i + 1) * sz];
        if e[..16].iter().all(|b| *b == 0) {
            continue;
        }
        let start = u64::from_le_bytes(e[32..40].try_into().unwrap());
        let last = u64::from_le_bytes(e[40..48].try_into().unwrap());
        let ty: [u8; 16] = e[..16].try_into().unwrap();
        let (kind, fs) = if ty == esp {
            (PartKind::Esp, None)
        } else if ty == bios {
            (PartKind::BiosBoot, None)
        } else if ty == lx {
            (PartKind::Data, Some(DataFs::Ext4))
        } else if ty == ms {
            (PartKind::Data, Some(DataFs::Exfat))
        } else {
            (PartKind::Other, None)
        };
        let name: Vec<u16> = e[56..sz]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect();
        parts.push(Part {
            index: i as u8 + 1,
            start,
            sectors: last - start + 1,
            kind,
            name: String::from_utf16_lossy(&name),
            fs,
        });
    }
    Ok(Layout {
        table: Table::Gpt,
        total_sectors: total,
        parts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn mbr_plan_is_aligned_and_ordered() {
        let l = Layout::plan(1024 * MIB, Table::Mbr, DataFs::Ext4, 64).unwrap();
        assert_eq!(l.parts.len(), 2);
        assert_eq!(l.parts[0].start, 2048);
        assert_eq!(l.parts[1].kind, PartKind::Esp);
        assert_eq!(l.parts[1].start % 2048, 0);
        assert_eq!(l.parts[0].start + l.parts[0].sectors, l.parts[1].start);
        assert!(l.parts[1].start + l.parts[1].sectors <= l.total_sectors);
        assert_eq!(l.bios_embed(), Some((1, 2047)));
    }

    #[test]
    fn gpt_plan_has_bios_boot_and_fits() {
        let l = Layout::plan(1024 * MIB, Table::Gpt, DataFs::Exfat, 64).unwrap();
        assert_eq!(l.parts.len(), 3);
        let b = l.find(PartKind::BiosBoot).unwrap();
        assert!(b.start + b.sectors <= l.total_sectors - 33);
        assert_eq!(l.parts[1].start + l.parts[1].sectors, b.start);
    }

    #[test]
    fn too_small_and_too_big_are_rejected() {
        assert!(Layout::plan(100 * MIB, Table::Mbr, DataFs::Ext4, 64).is_err());
        assert!(Layout::plan(3 * 1024 * 1024 * MIB, Table::Mbr, DataFs::Ext4, 64).is_err());
        assert!(Layout::plan(1024 * MIB, Table::Mbr, DataFs::Ext4, 8).is_err());
    }

    #[test]
    fn mbr_round_trips() {
        let l = Layout::plan(512 * MIB, Table::Mbr, DataFs::Exfat, 64).unwrap();
        let mbr = build_mbr(&l, &[0x90; 440], 0xdead_beef).unwrap();
        assert_eq!(&mbr[510..], &[0x55, 0xAA]);
        assert_eq!(&mbr[..3], &[0x90; 3]);
        let back = read_layout(&mut Cursor::new(mbr.to_vec())).unwrap();
        assert_eq!(back.table, Table::Mbr);
        assert_eq!(back.parts.len(), 2);
        assert_eq!(back.parts[0].start, l.parts[0].start);
        assert_eq!(back.parts[0].fs, Some(DataFs::Exfat));
        assert_eq!(back.parts[1].kind, PartKind::Esp);
    }

    #[test]
    fn gpt_round_trips_and_crcs_verify() {
        let size = 256 * MIB;
        let l = Layout::plan(size, Table::Gpt, DataFs::Ext4, 64).unwrap();
        let g = build_gpt(&l, &[]).unwrap();
        let mut img = vec![0u8; size as usize];
        img[..512].copy_from_slice(&g.protective_mbr);
        img[512..1024].copy_from_slice(&g.primary_header);
        img[1024..1024 + g.entries.len()].copy_from_slice(&g.entries);
        // header CRC check
        let mut h = g.primary_header;
        let stored = u32::from_le_bytes(h[16..20].try_into().unwrap());
        h[16..20].fill(0);
        assert_eq!(crc32fast::hash(&h[..92]), stored);
        assert_eq!(
            u32::from_le_bytes(g.primary_header[88..92].try_into().unwrap()),
            crc32fast::hash(&g.entries)
        );
        let back = read_layout(&mut Cursor::new(img)).unwrap();
        assert_eq!(back.table, Table::Gpt);
        assert_eq!(back.parts.len(), 3);
        assert_eq!(back.parts[0].kind, PartKind::Data);
        assert_eq!(back.parts[0].fs, Some(DataFs::Ext4));
        assert_eq!(back.parts[1].kind, PartKind::Esp);
        assert_eq!(back.parts[2].kind, PartKind::BiosBoot);
        assert_eq!(back.parts[1].start, l.parts[1].start);
    }

    #[test]
    fn guid_encoding_is_mixed_endian() {
        let g = guid_bytes(GUID_ESP);
        assert_eq!(&g[..4], &[0x28, 0x73, 0x2a, 0xc1]);
        assert_eq!(&g[4..6], &[0x1f, 0xf8]);
        assert_eq!(&g[8..10], &[0xba, 0x4b]);
    }
}
