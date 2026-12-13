// SPDX-License-Identifier: GPL-3.0-or-later
//! Boot assets: the prebuilt GRUB images Marsa writes to the stick.
//!
//! They are produced by `scripts/build-boot-assets.sh` (run in CI) and shipped
//! next to the `marsa` binary. A `SHA256SUMS` file lets Marsa refuse assets
//! that were modified after they were built.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::partition::Table;
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Assets {
    root: PathBuf,
}

pub const X86_64_EFI: &str = "x86_64-efi/BOOTX64.EFI";
pub const ARM64_EFI: &str = "arm64-efi/BOOTAA64.EFI";
pub const BIOS_BOOT: &str = "i386-pc/boot.img";
pub const BIOS_CORE_MBR: &str = "i386-pc/core-msdos.img";
pub const BIOS_CORE_GPT: &str = "i386-pc/core-gpt.img";
pub const FONT: &str = "fonts/unicode.pf2";

impl Assets {
    /// Find the assets: explicit path, `$MARSA_ASSETS`, then next to the binary
    /// and the usual system locations.
    pub fn locate(explicit: Option<&Path>) -> Result<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(p) = explicit {
            candidates.push(p.to_path_buf());
        }
        if let Some(p) = std::env::var_os("MARSA_ASSETS") {
            candidates.push(PathBuf::from(p));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("assets"));
                candidates.push(dir.join("../share/marsa/assets"));
            }
        }
        candidates.push("/usr/local/share/marsa/assets".into());
        candidates.push("/usr/share/marsa/assets".into());
        for c in &candidates {
            if c.join("SHA256SUMS").is_file() || c.join(FONT).is_file() {
                return Ok(Self { root: c.clone() });
            }
        }
        Err(Error::Assets(format!(
            "boot assets not found. Build them with scripts/build-boot-assets.sh, or pass --assets DIR. Looked in: {}",
            candidates.iter().map(|c| c.display().to_string()).collect::<Vec<_>>().join(", ")
        )))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn has(&self, rel: &str) -> bool {
        self.root.join(rel).is_file()
    }

    pub fn read(&self, rel: &str) -> Result<Vec<u8>> {
        std::fs::read(self.root.join(rel)).map_err(|e| Error::Assets(format!("{rel}: {e}")))
    }

    pub fn has_bios(&self, table: Table) -> bool {
        self.has(BIOS_BOOT) && self.has(Self::core_name(table))
    }

    pub fn core_name(table: Table) -> &'static str {
        match table {
            Table::Mbr => BIOS_CORE_MBR,
            Table::Gpt => BIOS_CORE_GPT,
        }
    }

    /// Check every file listed in `SHA256SUMS`. Returns the number verified.
    pub fn verify(&self) -> Result<usize> {
        let sums = std::fs::read_to_string(self.root.join("SHA256SUMS")).map_err(|_| {
            Error::Assets("SHA256SUMS is missing; refusing unverifiable boot assets".into())
        })?;
        let mut n = 0;
        for line in sums.lines().filter(|l| !l.trim().is_empty()) {
            let (hash, name) = line
                .split_once("  ")
                .ok_or_else(|| Error::Assets(format!("malformed SHA256SUMS line: {line}")))?;
            let name = name.trim_start_matches("./");
            if name.contains("..") {
                return Err(Error::Assets(format!(
                    "suspicious path in SHA256SUMS: {name}"
                )));
            }
            let data = self.read(name)?;
            let got = hex(&Sha256::digest(&data));
            if got != hash {
                return Err(Error::Assets(format!(
                    "{name}: checksum mismatch (expected {hash}, found {got})"
                )));
            }
            n += 1;
        }
        if n == 0 {
            return Err(Error::Assets("SHA256SUMS lists no files".into()));
        }
        Ok(n)
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_detects_tampering() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("fonts")).unwrap();
        std::fs::write(d.path().join(FONT), b"font").unwrap();
        let h = hex(&Sha256::digest(b"font"));
        std::fs::write(d.path().join("SHA256SUMS"), format!("{h}  {FONT}\n")).unwrap();
        let a = Assets::locate(Some(d.path())).unwrap();
        assert_eq!(a.verify().unwrap(), 1);
        std::fs::write(d.path().join(FONT), b"evil").unwrap();
        assert!(a.verify().is_err());
    }

    #[test]
    fn missing_sums_is_refused() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("fonts")).unwrap();
        std::fs::write(d.path().join(FONT), b"x").unwrap();
        let a = Assets::locate(Some(d.path())).unwrap();
        assert!(a.verify().is_err());
    }
}
