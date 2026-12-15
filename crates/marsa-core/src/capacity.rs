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
//! This is a fast spot check (seconds on a normal stick, capped at about a
//! minute on a very slow one), not a full scan: it catches drives
//! that discard data beyond their real end and drives that wrap around at a
//! round size, which is how nearly all counterfeits behave. A scan of every
//! byte (for example with `f3`) takes hours and can still be run afterwards.
//!
//! It runs on a device that is about to be erased anyway, so nothing is saved
//! or restored.

use std::io::{Read, Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::{Error, Result};

const BLOCK: u64 = 4096;
/// Evenly spaced samples; they come last in priority, after the marks below.
const SPREAD: u64 = 16;
/// Never test more spots than this: on a slow stick every spot costs real time.
const MAX_SAMPLES: usize = 56;
/// The most telling spots (the end, the start, power-of-two marks) are written
/// first, so a time-limited check still covers them.
const FIRST_TIER: usize = 20;
/// How long the writing may take before the check stops with what it has.
pub const DEFAULT_BUDGET: Duration = Duration::from_secs(60);

/// Spots to test, most telling first (at most `MAX_SAMPLES`).
fn prioritized(size: u64) -> Vec<u64> {
    let blocks = size / BLOCK;
    let mut v: Vec<u64> = Vec::new();
    if blocks == 0 {
        return v;
    }
    let mut add = |o: u64| {
        if o + BLOCK <= size && o % 512 == 0 && !v.contains(&o) {
            v.push(o);
        }
    };
    add((blocks - 1) * BLOCK);
    add(0);
    // 1 MiB, 2 MiB, 4 MiB, ... : fakes made from a small real chip wrap here
    let mut p = 1u64 << 20;
    while p < size {
        add(p);
        p <<= 1;
    }
    // Round decimal sizes too (1 GB, 8 GB, 64 GB, ...): flash chips are sold in
    // those, and a counterfeit usually wraps exactly at its chip's size. Biggest
    // scales first, since big claimed sizes are where fakes are common. These
    // marks are multiples of 512 bytes, the sector size such drives wrap on.
    const DIGITS: [u64; 22] = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 1024,
    ];
    let mut scales = Vec::new();
    let mut scale = 1_000_000u64;
    while scale < size {
        scales.push(scale);
        scale *= 10;
    }
    for scale in scales.into_iter().rev() {
        for d in DIGITS {
            add(d * scale);
        }
    }
    for i in 1..=SPREAD {
        add((blocks * i / (SPREAD + 1)) * BLOCK);
    }
    v.truncate(MAX_SAMPLES);
    v
}

/// Where to test: block-aligned offsets, sorted, unique.
pub fn sample_offsets(size: u64) -> Vec<u64> {
    let mut v = prioritized(size);
    v.sort_unstable();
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

/// How much of the planned test actually ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub checked: usize,
    pub total: usize,
}

/// Check `size` bytes of `io`. `flush` must push the writes to the device and
/// drop any cached copy, so the read-back really comes from the stick. It is
/// called after every write, which also makes slow drives visible: `progress`
/// gets ("writing" | "reading", done, total), and the writing stops once
/// `budget` has passed (the spots already written are still verified).
pub fn check<T: Read + Write + Seek>(
    io: &mut T,
    size: u64,
    nonce: u64,
    flush: &mut dyn FnMut(&mut T) -> std::io::Result<()>,
    progress: &mut dyn FnMut(&str, usize, usize),
    budget: Duration,
) -> Result<Coverage> {
    let prio = prioritized(size);
    let total = prio.len();
    // Highest offsets first inside each tier: on a wrapping drive a later write
    // to the aliased low address then damages the earlier one, which the
    // read-back catches.
    let split = total.min(FIRST_TIER);
    let mut order: Vec<u64> = prio[..split].to_vec();
    order.sort_unstable_by(|a, b| b.cmp(a));
    let mut rest: Vec<u64> = prio[split..].to_vec();
    rest.sort_unstable_by(|a, b| b.cmp(a));
    order.extend(rest);

    let start = Instant::now();
    let mut written: Vec<u64> = Vec::new();
    for &o in &order {
        if !written.is_empty() && start.elapsed() > budget {
            break;
        }
        io.seek(SeekFrom::Start(o))?;
        io.write_all(&pattern(o, nonce))?;
        flush(io)?;
        written.push(o);
        progress("writing", written.len(), total);
    }
    flush(io)?;
    let mut buf = vec![0u8; BLOCK as usize];
    let mut first_bad: Option<u64> = None;
    let mut sorted = written.clone();
    sorted.sort_unstable();
    for (i, &o) in sorted.iter().enumerate() {
        io.seek(SeekFrom::Start(o))?;
        io.read_exact(&mut buf)?;
        if first_bad.is_none() && buf != pattern(o, nonce) {
            first_bad = Some(o);
        }
        progress("reading back", i + 1, sorted.len());
    }
    match first_bad {
        None => Ok(Coverage {
            checked: written.len(),
            total,
        }),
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

    const LONG: Duration = Duration::from_secs(3600);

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
        let c = check(&mut d, size, 7, &mut |_| Ok(()), &mut |_, _, _| {}, LONG).unwrap();
        assert_eq!(c.checked, c.total);
    }

    #[test]
    fn big_drive_gets_a_bounded_number_of_spots() {
        for size in [32u64 << 30, 128 << 30, 2 << 40] {
            let v = sample_offsets(size);
            assert!(v.len() <= MAX_SAMPLES, "{} spots for {size}", v.len());
            assert_eq!(*v.last().unwrap(), (size / BLOCK - 1) * BLOCK);
            assert_eq!(v[0], 0);
        }
    }

    #[test]
    fn out_of_time_still_verifies_what_was_written() {
        let size = 64u64 << 20;
        let mut d = Cursor::new(vec![0u8; size as usize]);
        // no time at all: only the first spot is written, and it is verified
        let c = check(
            &mut d,
            size,
            7,
            &mut |_| Ok(()),
            &mut |_, _, _| {},
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(c.checked, 1);
        assert!(c.total > 1);
    }

    #[test]
    fn progress_is_reported() {
        let size = 16u64 << 20;
        let mut d = Cursor::new(vec![0u8; size as usize]);
        let mut seen = Vec::new();
        check(
            &mut d,
            size,
            7,
            &mut |_| Ok(()),
            &mut |ph, n, t| seen.push((ph.to_string(), n, t)),
            LONG,
        )
        .unwrap();
        assert!(seen.iter().any(|(p, _, _)| p == "writing"));
        assert!(seen.iter().any(|(p, _, _)| p == "reading back"));
    }

    #[test]
    fn wrapping_fake_is_caught() {
        // claims 64 MiB, really 8 MiB
        let mut d = Fake {
            data: vec![0u8; 8 << 20],
            pos: 0,
        };
        let e = check(
            &mut d,
            64 << 20,
            7,
            &mut |_| Ok(()),
            &mut |_, _, _| {},
            LONG,
        )
        .unwrap_err();
        assert!(e.to_string().contains("fake-capacity"), "{e}");
    }

    #[test]
    fn decimal_size_wrap_is_caught() {
        // really 8 MB (decimal), claims 64 MiB
        let mut d = Fake {
            data: vec![0u8; 8_000_000],
            pos: 0,
        };
        assert!(check(
            &mut d,
            64 << 20,
            1,
            &mut |_| Ok(()),
            &mut |_, _, _| {},
            LONG
        )
        .is_err());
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
        assert!(check(
            &mut d,
            100 << 20,
            1,
            &mut |_| Ok(()),
            &mut |_, _, _| {},
            LONG
        )
        .is_err());
    }
}
