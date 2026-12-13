// SPDX-License-Identifier: GPL-3.0-or-later
//! A small, read-only ISO 9660 (ECMA-119) reader with Rock Ridge (IEEE P1282)
//! long-name support.
//!
//! Written from the public specifications. It exists so Marsa can look inside
//! an ISO (volume label, which files exist, small file contents) without
//! mounting it, which needs no root and works on every platform.
//!
//! Not supported yet: Joliet names, UDF-only images (Windows installers),
//! multi-extent files and Rock Ridge deep-directory relocation. Those are
//! reported honestly instead of being guessed at.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::{Error, Result};

const SECTOR: u64 = 2048;
const MAX_DIR_BYTES: u32 = 32 * 1024 * 1024;
const MAX_CE_DEPTH: usize = 8;

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub extent: u32,
    pub size: u32,
    /// True when `name` came from a Rock Ridge NM entry (case-sensitive).
    rock_ridge: bool,
}

/// An opened ISO 9660 image.
pub struct Iso<R: Read + Seek> {
    r: R,
    block: u64,
    label: String,
    modified: [u8; 16],
    root: Entry,
    volume_blocks: u64,
    udf_present: bool,
    cache: HashMap<u32, Vec<Entry>>,
}

impl<R: Read + Seek> Iso<R> {
    /// Open an image and parse its primary volume descriptor.
    pub fn open(mut r: R) -> Result<Self> {
        let mut udf_present = false;
        let mut pvd: Option<Vec<u8>> = None;

        for n in 16u64..16 + 64 {
            let mut buf = vec![0u8; SECTOR as usize];
            r.seek(SeekFrom::Start(n * SECTOR))?;
            if r.read_exact(&mut buf).is_err() {
                break;
            }
            match &buf[1..6] {
                b"CD001" => match buf[0] {
                    1 if pvd.is_none() => pvd = Some(buf),
                    255 => break,
                    _ => {}
                },
                b"BEA01" | b"NSR02" | b"NSR03" => udf_present = true,
                b"TEA01" => {}
                _ if pvd.is_none() && n == 16 => {
                    return Err(Error::NotIso(
                        "no ISO 9660 volume descriptor at sector 16".into(),
                    ))
                }
                _ => {}
            }
        }

        let pvd = pvd.ok_or_else(|| {
            if udf_present {
                Error::NotIso(
                    "UDF-only image (typical for Windows installers); not supported yet".into(),
                )
            } else {
                Error::NotIso("no primary volume descriptor found".into())
            }
        })?;

        let block = u16::from_le_bytes([pvd[128], pvd[129]]) as u64;
        if !(512..=8192).contains(&block) || !block.is_power_of_two() {
            return Err(Error::Iso(format!(
                "unsupported logical block size {block}"
            )));
        }
        let label = String::from_utf8_lossy(&pvd[40..72]).trim_end().to_string();
        let volume_blocks = u32::from_le_bytes(pvd[80..84].try_into().unwrap()) as u64;
        let mut modified = [0u8; 16];
        modified.copy_from_slice(&pvd[830..846]);

        let rec = &pvd[156..190];
        let root = Entry {
            name: String::new(),
            is_dir: true,
            extent: u32::from_le_bytes(rec[2..6].try_into().unwrap()),
            size: u32::from_le_bytes(rec[10..14].try_into().unwrap()),
            rock_ridge: false,
        };

        Ok(Self {
            r,
            block,
            label,
            modified,
            root,
            volume_blocks,
            udf_present,
            cache: HashMap::new(),
        })
    }

    /// Volume identifier (what distros call the "label", e.g. `Fedora-WS-Live-42`).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Size of the image as declared by the volume descriptor, in bytes.
    pub fn declared_size(&self) -> u64 {
        self.volume_blocks * self.block
    }

    /// True when the image also carries UDF structures (hybrid ISO/UDF).
    pub fn has_udf(&self) -> bool {
        self.udf_present
    }

    /// The identifier GRUB's `probe --fs-uuid` reports for an ISO: the volume
    /// modification date as `YYYY-MM-DD-HH-MM-SS-CC`. Best effort.
    pub fn grub_uuid(&self) -> Option<String> {
        let d = &self.modified;
        if !d.iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let s = std::str::from_utf8(d).ok()?;
        Some(format!(
            "{}-{}-{}-{}-{}-{}-{}",
            &s[0..4],
            &s[4..6],
            &s[6..8],
            &s[8..10],
            &s[10..12],
            &s[12..14],
            &s[14..16]
        ))
    }

    fn read_bytes(&mut self, extent: u32, size: u32) -> Result<Vec<u8>> {
        if size > MAX_DIR_BYTES {
            return Err(Error::Iso(format!(
                "directory of {size} bytes is implausibly large"
            )));
        }
        let mut v = vec![0u8; size as usize];
        self.r.seek(SeekFrom::Start(extent as u64 * self.block))?;
        self.r.read_exact(&mut v)?;
        Ok(v)
    }

    /// List a directory.
    pub fn list_dir(&mut self, dir: &Entry) -> Result<Vec<Entry>> {
        if !dir.is_dir {
            return Err(Error::Iso(format!("`{}` is not a directory", dir.name)));
        }
        if let Some(hit) = self.cache.get(&dir.extent) {
            return Ok(hit.clone());
        }
        let buf = self.read_bytes(dir.extent, dir.size)?;
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < buf.len() {
            let len = buf[pos] as usize;
            if len == 0 {
                // Records never straddle a block; skip the padding.
                let b = self.block as usize;
                pos = (pos / b + 1) * b;
                continue;
            }
            if len < 34 || pos + len > buf.len() {
                break;
            }
            let rec = &buf[pos..pos + len];
            pos += len;

            let name_len = rec[32] as usize;
            if 33 + name_len > rec.len() {
                break;
            }
            let ident = &rec[33..33 + name_len];
            if ident == [0u8] || ident == [1u8] {
                continue; // "." and ".."
            }
            let is_dir = rec[25] & 0x02 != 0;
            let su_start = 33 + name_len + usize::from(name_len % 2 == 0);
            let su = if su_start < rec.len() {
                &rec[su_start..]
            } else {
                &[][..]
            };

            let (name, rock_ridge) = match self.rock_ridge_name(su)? {
                Some(n) if !n.is_empty() => (n, true),
                _ => (iso_name(ident, is_dir), false),
            };
            out.push(Entry {
                name,
                is_dir,
                extent: u32::from_le_bytes(rec[2..6].try_into().unwrap()),
                size: u32::from_le_bytes(rec[10..14].try_into().unwrap()),
                rock_ridge,
            });
        }
        self.cache.insert(dir.extent, out.clone());
        Ok(out)
    }

    /// Rock Ridge alternate name (NM), following continuation areas (CE).
    fn rock_ridge_name(&mut self, su: &[u8]) -> Result<Option<String>> {
        let mut name = Vec::new();
        let mut found = false;
        let mut queue: Vec<u8> = su.to_vec();
        let mut depth = 0usize;
        loop {
            let mut next: Option<Vec<u8>> = None;
            let mut p = 0usize;
            while p + 4 <= queue.len() {
                let len = queue[p + 2] as usize;
                if len < 4 || p + len > queue.len() {
                    break;
                }
                let sig = &queue[p..p + 2];
                let body = &queue[p + 4..p + len];
                match sig {
                    b"NM" if !body.is_empty() => {
                        let flags = body[0];
                        // bit1 = CURRENT (.), bit2 = PARENT (..): not real names
                        if flags & 0b110 == 0 {
                            name.extend_from_slice(&body[1..]);
                            found = true;
                        }
                    }
                    b"CE" if body.len() >= 24 && depth < MAX_CE_DEPTH => {
                        let blk = u32::from_le_bytes(body[0..4].try_into().unwrap());
                        let off = u32::from_le_bytes(body[8..12].try_into().unwrap());
                        let ln = u32::from_le_bytes(body[16..20].try_into().unwrap());
                        if ln as u64 + off as u64 <= (self.block * 4) {
                            let area = self.read_bytes(blk, off + ln)?;
                            next = Some(area[off as usize..].to_vec());
                        }
                    }
                    b"ST" => break,
                    _ => {}
                }
                p += len;
            }
            match next {
                Some(n) => {
                    queue = n;
                    depth += 1;
                }
                None => break,
            }
        }
        Ok(found.then(|| String::from_utf8_lossy(&name).into_owned()))
    }

    /// Resolve a path like `/casper/vmlinuz` to its entry.
    pub fn lookup(&mut self, path: &str) -> Result<Option<Entry>> {
        let mut cur = self.root.clone();
        for comp in path.split('/').filter(|c| !c.is_empty()) {
            if !cur.is_dir {
                return Ok(None);
            }
            let found = self
                .list_dir(&cur)?
                .into_iter()
                .find(|e| e.name == comp || (!e.rock_ridge && e.name.eq_ignore_ascii_case(comp)));
            match found {
                Some(e) => cur = e,
                None => return Ok(None),
            }
        }
        Ok(Some(cur))
    }

    /// Does the path exist (file or directory)? `*` wildcards are allowed in
    /// the last component.
    pub fn exists(&mut self, path: &str) -> Result<bool> {
        if path.contains('*') {
            return Ok(!self.glob(path)?.is_empty());
        }
        Ok(self.lookup(path)?.is_some())
    }

    /// Expand a pattern with `*` in its last path component. Results are full
    /// paths in ascending order, like GRUB's own wildcard expansion.
    pub fn glob(&mut self, pattern: &str) -> Result<Vec<String>> {
        let (dir, last) = match pattern.rsplit_once('/') {
            Some((d, l)) => (if d.is_empty() { "/" } else { d }, l),
            None => ("/", pattern),
        };
        if dir.contains('*') {
            return Err(Error::Iso(
                "wildcards are only allowed in the last path component".into(),
            ));
        }
        let Some(d) = self.lookup(dir)? else {
            return Ok(vec![]);
        };
        if !d.is_dir {
            return Ok(vec![]);
        }
        let mut names: Vec<String> = self
            .list_dir(&d)?
            .into_iter()
            .filter(|e| wildcard_match(last, &e.name))
            .map(|e| e.name)
            .collect();
        names.sort();
        let base = dir.trim_end_matches('/');
        Ok(names.into_iter().map(|n| format!("{base}/{n}")).collect())
    }

    /// Read up to `limit` bytes of a regular file.
    pub fn read_file(&mut self, path: &str, limit: usize) -> Result<Vec<u8>> {
        let e = self
            .lookup(path)?
            .ok_or_else(|| Error::Iso(format!("`{path}` not found in image")))?;
        if e.is_dir {
            return Err(Error::Iso(format!("`{path}` is a directory")));
        }
        self.read_bytes(e.extent, e.size.min(limit as u32))
    }
}

/// `ABC.TXT;1` -> `ABC.TXT`, `NAME.` -> `NAME`.
fn iso_name(raw: &[u8], is_dir: bool) -> String {
    let mut s = String::from_utf8_lossy(raw).into_owned();
    if !is_dir {
        if let Some((base, ver)) = s.rsplit_once(';') {
            if ver.chars().all(|c| c.is_ascii_digit()) {
                s = base.to_string();
            }
        }
    }
    if s.ends_with('.') && s.len() > 1 {
        s.pop();
    }
    s
}

/// Glob match where `*` matches any run of characters (including none).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::process::Command;

    /// Build a real ISO with xorriso. Tests that need it are skipped (with a
    /// message) where xorriso is not installed; CI installs it.
    fn make_iso(files: &[(&str, &str)], label: &str) -> Option<Vec<u8>> {
        let dir = tempfile::tempdir().ok()?;
        for (p, c) in files {
            let full = dir.path().join("root").join(p.trim_start_matches('/'));
            std::fs::create_dir_all(full.parent()?).ok()?;
            std::fs::write(full, c).ok()?;
        }
        std::fs::create_dir_all(dir.path().join("root")).ok()?;
        let out = dir.path().join("t.iso");
        let st = Command::new("xorriso")
            .args(["-as", "mkisofs", "-quiet", "-R", "-V", label, "-o"])
            .arg(&out)
            .arg(dir.path().join("root"))
            .status()
            .ok()?;
        st.success().then(|| std::fs::read(out).ok()).flatten()
    }

    macro_rules! iso_or_skip {
        ($files:expr, $label:expr) => {
            match make_iso($files, $label) {
                Some(b) => Iso::open(Cursor::new(b)).unwrap(),
                None => {
                    eprintln!("skipping: xorriso not available");
                    return;
                }
            }
        };
    }

    #[test]
    fn wildcard_basics() {
        assert!(wildcard_match("vmlinuz*", "vmlinuz-6.1.0-18-amd64"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("a*c", "abbbc"));
        assert!(!wildcard_match("a*c", "abbbd"));
        assert!(wildcard_match("initrd*.img", "initrd.img"));
        assert!(!wildcard_match("vmlinuz", "vmlinuz-x"));
    }

    #[test]
    fn iso_names() {
        assert_eq!(iso_name(b"README.TXT;1", false), "README.TXT");
        assert_eq!(iso_name(b"CASPER", true), "CASPER");
        assert_eq!(iso_name(b"NOEXT.", false), "NOEXT");
    }

    #[test]
    fn rejects_non_iso() {
        let junk = vec![0u8; 64 * 1024];
        assert!(matches!(
            Iso::open(Cursor::new(junk)),
            Err(Error::NotIso(_))
        ));
    }

    #[test]
    fn reads_label_files_and_long_names() {
        let mut iso = iso_or_skip!(
            &[
                ("/casper/vmlinuz", "KERNEL"),
                ("/casper/initrd.lz", "INITRD"),
                ("/live/vmlinuz-6.1.0-18-amd64", "A"),
                ("/live/vmlinuz-6.1.0-17-amd64", "B"),
                ("/boot/grub/loopback.cfg", "menuentry x {}"),
                ("/A_Very_Long_Mixed_Case_File_Name.txt", "hello"),
            ],
            "UBUNTU_TEST"
        );
        assert_eq!(iso.label(), "UBUNTU_TEST");
        assert!(iso.exists("/casper").unwrap());
        assert!(iso.exists("/casper/vmlinuz").unwrap());
        assert!(!iso.exists("/casper/nothing").unwrap());
        assert_eq!(iso.read_file("/casper/vmlinuz", 100).unwrap(), b"KERNEL");
        // Rock Ridge keeps case and long names.
        assert!(iso.exists("/A_Very_Long_Mixed_Case_File_Name.txt").unwrap());
        assert!(!iso.exists("/a_very_long_mixed_case_file_name.txt").unwrap());
        assert_eq!(
            iso.glob("/live/vmlinuz*").unwrap(),
            vec![
                "/live/vmlinuz-6.1.0-17-amd64",
                "/live/vmlinuz-6.1.0-18-amd64"
            ]
        );
        assert!(iso.exists("/live/vmlinuz*").unwrap());
        assert!(!iso.exists("/live/nothing*").unwrap());
        assert!(iso.grub_uuid().is_some());
    }

    #[test]
    fn many_entries_cross_sector_boundaries() {
        let owned: Vec<(String, String)> = (0..300)
            .map(|i| {
                (
                    format!("/d/file_{i:04}_with_a_longish_name.bin"),
                    "x".into(),
                )
            })
            .collect();
        let files: Vec<(&str, &str)> = owned
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let mut iso = iso_or_skip!(&files, "BIG_DIR");
        for i in [0, 1, 150, 299] {
            assert!(iso
                .exists(&format!("/d/file_{i:04}_with_a_longish_name.bin"))
                .unwrap());
        }
        assert_eq!(iso.glob("/d/file_00*").unwrap().len(), 100);
    }
}
