// SPDX-License-Identifier: GPL-3.0-or-later
//! A small ext4 formatter, written from the public ext4 on-disk format
//! documentation (kernel.org "ext4 Data Structures and Algorithms").
//!
//! It makes an empty filesystem: 4 KiB blocks, extents enabled for files the
//! kernel creates later, no journal, no checksums. That is what a stick full of
//! ISO files needs, and every distro kernel and initrd can mount it.

use std::io::{Read, Seek, SeekFrom, Write};

use crate::{Error, Result};

const BS: u64 = 4096;
const BPG: u64 = 32768; // blocks per group
const IPG: u64 = 256; // inodes per group
const ISIZE: u64 = 256;
const ITABLE_BLOCKS: u64 = IPG * ISIZE / BS;
const FIRST_INO: u32 = 11;
const MIN_SIZE: u64 = 8 * 1024 * 1024;
/// The top folder is open to everybody: it is a stick you carry between computers,
/// and the user on the next machine must be able to copy ISOs without root.
const ROOT_MODE: u16 = 0o040777;

fn is_pow(mut n: u64, b: u64) -> bool {
    if n == 0 {
        return false;
    }
    while n % b == 0 {
        n /= b;
    }
    n == 1
}

/// Groups that carry a backup superblock and descriptor table (sparse_super).
fn has_backup(g: u64) -> bool {
    g <= 1 || is_pow(g, 3) || is_pow(g, 5) || is_pow(g, 7)
}

fn put16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

struct Geometry {
    blocks: u64,
    groups: u64,
    gdt_blocks: u64,
}

fn geometry(size_bytes: u64) -> Result<Geometry> {
    if size_bytes < MIN_SIZE {
        return Err(Error::Layout(
            "the data partition is too small for ext4".into(),
        ));
    }
    let mut blocks = size_bytes / BS;
    loop {
        let groups = blocks.div_ceil(BPG);
        let gdt_blocks = (groups * 32).div_ceil(BS);
        // Drop a tiny last group: it cannot hold its own metadata plus data.
        let last = groups - 1;
        let last_len = blocks - last * BPG;
        let overhead = if has_backup(last) { 1 + gdt_blocks } else { 0 } + 2 + ITABLE_BLOCKS;
        if groups > 1 && last_len < overhead + 50 {
            blocks -= last_len;
            continue;
        }
        return Ok(Geometry {
            blocks,
            groups,
            gdt_blocks,
        });
    }
}

fn now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

/// Format `size_bytes` starting at the current origin of `w` (offset 0 of the
/// writer) as an empty ext4 filesystem named `label`.
pub fn format<W: Write + Seek>(w: &mut W, size_bytes: u64, label: &str) -> Result<()> {
    if label.len() > 16 || !label.is_ascii() {
        return Err(Error::Layout(
            "ext4 label must be at most 16 ASCII characters".into(),
        ));
    }
    let g = geometry(size_bytes)?;
    let t = now();
    let uuid = *uuid::Uuid::new_v4().as_bytes();
    let hash_seed = *uuid::Uuid::new_v4().as_bytes();

    // Per-group maths
    struct Grp {
        start: u64,
        len: u64,
        meta: u64,
        bb: u64,
        ib: u64,
        it: u64,
        used: u64,
    }
    let mut grps = Vec::new();
    for i in 0..g.groups {
        let start = i * BPG;
        let len = BPG.min(g.blocks - start);
        let meta = if has_backup(i) { 1 + g.gdt_blocks } else { 0 };
        let bb = start + meta;
        let ib = bb + 1;
        let it = ib + 1;
        let mut used = meta + 2 + ITABLE_BLOCKS;
        if i == 0 {
            used += 2; // root directory and lost+found
        }
        grps.push(Grp {
            start,
            len,
            meta,
            bb,
            ib,
            it,
            used,
        });
    }
    let root_blk = grps[0].start + grps[0].meta + 2 + ITABLE_BLOCKS;
    let lf_blk = root_blk + 1;

    let free_blocks: u64 = grps.iter().map(|x| x.len - x.used).sum();
    let free_inodes = g.groups * IPG - FIRST_INO as u64;

    // Descriptor table
    let mut gdt = vec![0u8; (g.gdt_blocks * BS) as usize];
    for (i, x) in grps.iter().enumerate() {
        let o = i * 32;
        put32(&mut gdt, o, x.bb as u32);
        put32(&mut gdt, o + 4, x.ib as u32);
        put32(&mut gdt, o + 8, x.it as u32);
        put16(&mut gdt, o + 12, (x.len - x.used) as u16);
        put16(
            &mut gdt,
            o + 14,
            if i == 0 {
                (IPG - FIRST_INO as u64) as u16
            } else {
                IPG as u16
            },
        );
        put16(&mut gdt, o + 16, if i == 0 { 2 } else { 0 });
    }

    // Superblock
    let sb_for = |group_nr: u16| -> Vec<u8> {
        let mut s = vec![0u8; 1024];
        put32(&mut s, 0, (g.groups * IPG) as u32);
        put32(&mut s, 4, g.blocks as u32);
        put32(&mut s, 12, free_blocks as u32);
        put32(&mut s, 16, free_inodes as u32);
        put32(&mut s, 24, 2); // log block size: 1024 << 2
        put32(&mut s, 28, 2); // log cluster size
        put32(&mut s, 32, BPG as u32);
        put32(&mut s, 36, BPG as u32);
        put32(&mut s, 40, IPG as u32);
        put32(&mut s, 48, t);
        put16(&mut s, 54, 0xFFFF); // max mount count: -1
        put16(&mut s, 56, 0xEF53);
        put16(&mut s, 58, 1); // clean
        put16(&mut s, 60, 1); // errors: continue
        put32(&mut s, 64, t);
        put32(&mut s, 76, 1); // dynamic revision
        put32(&mut s, 84, FIRST_INO);
        put16(&mut s, 88, ISIZE as u16);
        put16(&mut s, 90, group_nr);
        put32(&mut s, 92, 0); // compat
        put32(&mut s, 96, 0x2 | 0x40); // incompat: filetype, extents
        put32(&mut s, 100, 0x1 | 0x2 | 0x8 | 0x20 | 0x40); // ro_compat: sparse_super, large_file, huge_file, dir_nlink, extra_isize
        s[104..120].copy_from_slice(&uuid);
        s[120..120 + label.len()].copy_from_slice(label.as_bytes());
        for k in 0..4 {
            s[236 + k * 4..240 + k * 4].copy_from_slice(&hash_seed[k * 4..k * 4 + 4]);
        }
        s[252] = 1; // half_md4
        put32(&mut s, 256, 0x0C); // user_xattr, acl
        put32(&mut s, 264, t);
        put16(&mut s, 348, 32); // min_extra_isize
        put16(&mut s, 350, 32); // want_extra_isize
        put32(&mut s, 352, 1); // signed directory hash
        s
    };

    // Write per-group metadata
    let zeros_itable = vec![0u8; (ITABLE_BLOCKS * BS) as usize];
    for (i, x) in grps.iter().enumerate() {
        let i = i as u64;
        if x.meta > 0 {
            if i == 0 {
                w.seek(SeekFrom::Start(0))?;
                w.write_all(&[0u8; 1024])?; // boot sector area stays empty
                w.write_all(&sb_for(0))?;
                w.write_all(&vec![0u8; (BS - 2048) as usize])?;
            } else {
                w.seek(SeekFrom::Start(x.start * BS))?;
                let mut blk = sb_for(i as u16);
                blk.resize(BS as usize, 0);
                w.write_all(&blk)?;
            }
            w.seek(SeekFrom::Start((x.start + 1) * BS))?;
            w.write_all(&gdt)?;
        }
        // block bitmap
        let mut bb = vec![0u8; BS as usize];
        for b in 0..x.used {
            bb[(b / 8) as usize] |= 1 << (b % 8);
        }
        for b in x.len..BPG {
            bb[(b / 8) as usize] |= 1 << (b % 8); // padding past the end of the last group
        }
        w.seek(SeekFrom::Start(x.bb * BS))?;
        w.write_all(&bb)?;
        // inode bitmap
        let mut ib = vec![0xFFu8; BS as usize];
        for b in 0..IPG {
            let used = i == 0 && b < FIRST_INO as u64;
            if used {
                ib[(b / 8) as usize] |= 1 << (b % 8);
            } else {
                ib[(b / 8) as usize] &= !(1 << (b % 8));
            }
        }
        w.seek(SeekFrom::Start(x.ib * BS))?;
        w.write_all(&ib)?;
        // inode table, zeroed (the device may hold old data)
        w.seek(SeekFrom::Start(x.it * BS))?;
        w.write_all(&zeros_itable)?;
    }

    // Inodes 2 (root) and 11 (lost+found), and their directory blocks
    let inode = |mode: u16, links: u16, blk: u64| -> Vec<u8> {
        let mut n = vec![0u8; ISIZE as usize];
        put16(&mut n, 0, mode);
        put32(&mut n, 4, BS as u32);
        put32(&mut n, 8, t);
        put32(&mut n, 12, t);
        put32(&mut n, 16, t);
        put16(&mut n, 26, links);
        put32(&mut n, 28, (BS / 512) as u32);
        put32(&mut n, 40, blk as u32); // i_block[0]
        put16(&mut n, 128, 32); // extra isize
        put32(&mut n, 144, t); // crtime
        n
    };
    let it0 = grps[0].it * BS;
    w.seek(SeekFrom::Start(it0 + ISIZE))?; // inode 2
    w.write_all(&inode(ROOT_MODE, 3, root_blk))?;
    w.seek(SeekFrom::Start(it0 + (FIRST_INO as u64 - 1) * ISIZE))?; // inode 11
    w.write_all(&inode(0o040700, 2, lf_blk))?;

    let dirent = |b: &mut Vec<u8>, ino: u32, rec: u16, name: &str| {
        let mut e = vec![0u8; rec as usize];
        put32(&mut e, 0, ino);
        put16(&mut e, 4, rec);
        e[6] = name.len() as u8;
        e[7] = 2; // directory
        e[8..8 + name.len()].copy_from_slice(name.as_bytes());
        b.extend_from_slice(&e);
    };
    let mut root = Vec::new();
    dirent(&mut root, 2, 12, ".");
    dirent(&mut root, 2, 12, "..");
    dirent(&mut root, FIRST_INO, (BS - 24) as u16, "lost+found");
    w.seek(SeekFrom::Start(root_blk * BS))?;
    w.write_all(&root)?;
    let mut lf = Vec::new();
    dirent(&mut lf, FIRST_INO, 12, ".");
    dirent(&mut lf, 2, (BS - 12) as u16, "..");
    w.seek(SeekFrom::Start(lf_blk * BS))?;
    w.write_all(&lf)?;
    w.flush()?;
    Ok(())
}

/// Make the top folder of an existing Marsa data partition writable by everybody
/// (sticks made by version 0.1.0 had it root-only). Returns whether it changed.
/// Only touches filesystems without metadata checksums, i.e. ones Marsa made.
pub fn open_root_folder<T: Read + Write + Seek>(io: &mut T) -> Result<bool> {
    let mut sb = [0u8; 1024];
    io.seek(SeekFrom::Start(1024))?;
    io.read_exact(&mut sb)?;
    let u16at = |o: usize| u16::from_le_bytes([sb[o], sb[o + 1]]);
    let u32at = |o: usize| u32::from_le_bytes([sb[o], sb[o + 1], sb[o + 2], sb[o + 3]]);
    if u16at(56) != 0xEF53 || u32at(96) & 0x1_0000 != 0 || u32at(100) & 0x400 != 0 {
        return Ok(false); // not ext, or has checksums we would have to recompute
    }
    let bs = 1024u64 << u32at(24);
    let isize = u16at(88) as u64;
    let first_data = u32at(20) as u64;
    let mut gd = [0u8; 32];
    io.seek(SeekFrom::Start((first_data + 1) * bs))?;
    io.read_exact(&mut gd)?;
    let itable = u32::from_le_bytes([gd[8], gd[9], gd[10], gd[11]]) as u64;
    let off = itable * bs + isize; // inode 2
    let mut mode = [0u8; 2];
    io.seek(SeekFrom::Start(off))?;
    io.read_exact(&mut mode)?;
    let cur = u16::from_le_bytes(mode);
    if cur & 0o170000 != 0o040000 {
        return Ok(false); // not a directory: not what we expect, leave it alone
    }
    let new = (cur & !0o7777) | 0o0777;
    if new == cur {
        return Ok(false);
    }
    io.seek(SeekFrom::Start(off))?;
    io.write_all(&new.to_le_bytes())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn geometry_drops_tiny_tail() {
        let g = geometry(BPG * BS + 10 * BS).unwrap();
        assert_eq!(g.groups, 1);
        let g = geometry(2 * BPG * BS).unwrap();
        assert_eq!(g.groups, 2);
    }

    #[test]
    fn root_folder_is_open_and_old_sticks_can_be_fixed() {
        let size = 64 * 1024 * 1024;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.as_file().set_len(size).unwrap();
        format(f.as_file_mut(), size, "MARSA").unwrap();
        // new sticks are already open
        assert!(!open_root_folder(f.as_file_mut()).unwrap());
        // simulate a 0.1.0 stick: root-only
        let mut buf = vec![0u8; 8192];
        f.as_file_mut().seek(SeekFrom::Start(0)).unwrap();
        f.as_file_mut().read_exact(&mut buf).unwrap();
        let itable = u32::from_le_bytes(buf[4096 + 8..4096 + 12].try_into().unwrap()) as u64;
        f.as_file_mut()
            .seek(SeekFrom::Start(itable * BS + ISIZE))
            .unwrap();
        f.as_file_mut()
            .write_all(&0o040755u16.to_le_bytes())
            .unwrap();
        assert!(open_root_folder(f.as_file_mut()).unwrap());
        assert!(!open_root_folder(f.as_file_mut()).unwrap());
    }

    #[test]
    fn backup_groups() {
        let v: Vec<u64> = (0..30).filter(|g| has_backup(*g)).collect();
        assert_eq!(v, vec![0, 1, 3, 5, 7, 9, 25, 27]);
    }

    /// If e2fsprogs is installed, e2fsck must find the result perfectly clean.
    #[test]
    fn e2fsck_is_happy() {
        if Command::new("e2fsck").arg("-V").output().is_err() {
            eprintln!("e2fsck not installed, skipping");
            return;
        }
        for mib in [64u64, 300, 1100] {
            let size = mib * 1024 * 1024;
            let mut f = tempfile::NamedTempFile::new().unwrap();
            f.as_file().set_len(size).unwrap();
            format(f.as_file_mut(), size, "MARSA").unwrap();
            let out = Command::new("e2fsck")
                .args(["-fn"])
                .arg(f.path())
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{mib} MiB: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
