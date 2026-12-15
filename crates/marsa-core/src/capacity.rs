// SPDX-License-Identifier: GPL-3.0-or-later
//! Detect "fake capacity" USB sticks before anything is installed on them.
//!
//! Counterfeit sticks report a size they do not have. They accept writes past
//! their real end but wrap around (or throw the data away), so files copied
//! later come back damaged. The test is simple: write a different, recognisable
//! block at many places across the whole reported size (always including the
//! last block and the round-size marks where such drives usually wrap), then
//! read everything back. If any block differs, the stick is lying.
//!
//! This is a fast spot check (a few seconds), not a full scan: it catches drives
//! that discard data beyond their real end and drives that wrap around at a
//! round size, which is how nearly all counterfeits behave. A scan of every
//! byte (for example with `f3`) takes hours and can still be run afterwards.
//!
//! It runs on a device that is about to be erased anyway, so nothing is saved
//! or restored.

use std::io::{Read, Seek, SeekFrom, Write};

use sha2::{Digest, Sha256};

use crate::{Error, Result};

const BLOCK: u64 = 4096;
/// Evenly spaced samples; power-of-two marks and the last block come on top.
const SPREAD: u64 = 40;

/// Where to test: block-aligned offsets, sorted, unique.
pub fn sample_offsets(size: u64) -> Vec<u64> {
    let blocks = size / BLOCK;
    let mut v: Vec<u64> = Vec::new();
    if blocks == 0 {
        return v;
    }
    v.push(0);
    for i in 1..=SPREAD {
        v.push((blocks * i / (SPREAD + 1)) * BLOCK);
    }
    // 1 MiB, 2 MiB, 4 MiB, ... : fakes made from a small real chip wrap here
    let mut p = 1u64 << 20;
    while p < size {
        v.push(p);
        v.push(p - BLOCK);
        p <<= 1;
    }
    // Round decimal sizes too (1 MB, 8 GB, 64 GB, ...): flash chips are sold in
    // those, and a counterfeit usually wraps exactly at its chip's size. These
    // marks are multiples of 512 bytes, the sector size such drives wrap on.
    const DIGITS: [u64; 22] = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 1024,
    ];
    let mut scale = 1_000_000u64;
    while scale < size {
        for d in DIGITS {
            v.push(d * scale);
        }
        scale *= 10;
    }
    v.push((blocks - 1) * BLOCK);
    v.retain(|&o| o + BLOCK <= size && o % 512 == 0);
    v.sort_unstable();
    v.dedup();
    v
}

fn pattern(offset: u64, nonce: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLOCK as usize);
    let mut counter = 0u32;
    while out.len() < BLOCK as usize {
        let mut h = Sha256::new();
        h.update(b"marsa capacity check");
        h.update(nonce.to_le_bytes());
        h.update(offset.to_le_bytes());
        h.update(counter.to_le_bytes());
        out.extend_from_slice(&h.finalize());
        counter += 1;
    }
    out.truncate(BLOCK as usize);
    out
}

/// Check `size` bytes of `io`. `flush` must push the writes to the device and
/// drop any cached copy, so the read-back really comes from the stick.
pub fn check<T: Read + Write + Seek>(
    io: &mut T,
    size: u64,
    nonce: u64,
    flush: &mut dyn FnMut(&mut T) -> std::io::Result<()>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<()> {
    let offsets = sample_offsets(size);
    let total = offsets.len();
    // Highest offsets first: on a wrapping drive a later write to the aliased
    // low address then damages the earlier one, which the read-back catches.
    for (i, &o) in offsets.iter().enumerate().rev() {
        io.seek(SeekFrom::Start(o))?;
        io.write_all(&pattern(o, nonce))?;
        progress(total - i, total * 2);
    }
    flush(io)?;
    let mut buf = vec![0u8; BLOCK as usize];
    let mut first_bad: Option<u64> = None;
    for (i, &o) in offsets.iter().enumerate() {
        io.seek(SeekFrom::Start(o))?;
        io.read_exact(&mut buf)?;
        if first_bad.is_none() && buf != pattern(o, nonce) {
            first_bad = Some(o);
        }
        progress(total + i + 1, total * 2);
    }
    match first_bad {
        None => Ok(()),
        Some(o) => Err(Error::Refused(format!(
            "this drive says it holds {} but data written at about {} does not come back \
             correctly. It is probably a fake-capacity stick: it would silently damage your \
             ISOs. Its real size is likely near {} or less. Do not use it (or pass \
             --skip-capacity-check if you are sure it is a false alarm)",
            human(size),
            human(o),
            human(o)
        ))),
    }
}

fn human(b: u64) -> String {
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    let g = b as f64 / G;
    if g >= 1.0 {
        format!("{g:.1} GiB")
    } else {
        format!("{:.0} MiB", b as f64 / (1024.0 * 1024.0))
    }
}

/// Flush a real file or block device: write out, then drop cached pages.
pub fn flush_device(f: &mut std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    f.sync_all()?;
    let fd = f.as_raw_fd();
    // SAFETY: plain syscalls on a file descriptor we own; failures are harmless
    // (the check then merely trusts the cache, which can only hide a fake).
    unsafe {
        libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED);
        // BLKFLSBUF: invalidate the block device's buffers (0x1261).
        libc::ioctl(fd, 0x1261 as libc::Ioctl, 0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A drive that claims `claimed` bytes but only has `real`, and wraps around.
    struct Fake {
        data: Vec<u8>,
        pos: u64,
    }
    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.data.len() as u64;
            for (i, x) in b.iter_mut().enumerate() {
                *x = self.data[((self.pos + i as u64) % n) as usize];
            }
            self.pos += b.len() as u64;
            Ok(b.len())
        }
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = self.data.len() as u64;
            for (i, x) in b.iter().enumerate() {
                let at = ((self.pos + i as u64) % n) as usize;
                self.data[at] = *x;
            }
            self.pos += b.len() as u64;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Fake {
        fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
            if let SeekFrom::Start(o) = p {
                self.pos = o;
            }
            Ok(self.pos)
        }
    }

    #[test]
    fn offsets_are_sane() {
        for size in [BLOCK, 1 << 20, 100 << 20, 7_800_000_000, 64 << 30] {
            let v = sample_offsets(size);
            assert!(!v.is_empty() && v.iter().all(|o| o % 512 == 0 && o + BLOCK <= size));
            assert_eq!(*v.last().unwrap(), (size / BLOCK - 1) * BLOCK);
            assert!(v.windows(2).all(|w| w[0] < w[1]));
        }
        assert!(sample_offsets(100).is_empty());
    }

    #[test]
    fn honest_drive_passes() {
        let size = 64u64 << 20;
        let mut d = Cursor::new(vec![0u8; size as usize]);
        check(&mut d, size, 7, &mut |_| Ok(()), &mut |_, _| {}).unwrap();
    }

    #[test]
    fn wrapping_fake_is_caught() {
        // claims 64 MiB, really 8 MiB
        let mut d = Fake {
            data: vec![0u8; 8 << 20],
            pos: 0,
        };
        let e = check(&mut d, 64 << 20, 7, &mut |_| Ok(()), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("fake-capacity"), "{e}");
    }

    #[test]
    fn decimal_size_wrap_is_caught() {
        // really 8 MB (decimal), claims 64 MiB
        let mut d = Fake {
            data: vec![0u8; 8_000_000],
            pos: 0,
        };
        assert!(check(&mut d, 64 << 20, 1, &mut |_| Ok(()), &mut |_, _| {}).is_err());
    }

    /// Drive that silently drops everything past its real end.
    struct Limbo {
        data: Vec<u8>,
        pos: u64,
    }
    impl Read for Limbo {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            for (i, x) in b.iter_mut().enumerate() {
                *x = self.data.get((self.pos as usize) + i).copied().unwrap_or(0);
            }
            self.pos += b.len() as u64;
            Ok(b.len())
        }
    }
    impl Write for Limbo {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            for (i, x) in b.iter().enumerate() {
                if let Some(d) = self.data.get_mut((self.pos as usize) + i) {
                    *d = *x;
                }
            }
            self.pos += b.len() as u64;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Limbo {
        fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
            if let SeekFrom::Start(o) = p {
                self.pos = o;
            }
            Ok(self.pos)
        }
    }

    #[test]
    fn discarding_fake_is_caught() {
        let mut d = Limbo {
            data: vec![0u8; (13 << 20) + 4096],
            pos: 0,
        };
        assert!(check(&mut d, 100 << 20, 1, &mut |_| Ok(()), &mut |_, _| {}).is_err());
    }
}
