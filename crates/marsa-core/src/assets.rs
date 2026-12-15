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

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

#[derive(Debug, Clone)]
enum Source {
    /// Compiled into the binary.
    Embedded,
    /// A directory on disk.
    Dir(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Assets {
    source: Source,
}

pub const X86_64_EFI: &str = "x86_64-efi/BOOTX64.EFI";
pub const ARM64_EFI: &str = "arm64-efi/BOOTAA64.EFI";
/// Microsoft-signed shim and its key manager, per CPU type.
pub const SHIM_X64: &str = "shim/x86_64/shimx64.efi";
pub const MOKMANAGER_X64: &str = "shim/x86_64/mmx64.efi";
pub const SHIM_ARM64: &str = "shim/arm64/shimaa64.efi";
pub const MOKMANAGER_ARM64: &str = "shim/arm64/mmaa64.efi";
/// Marker written when the GRUB image was built with Marsa's owner-trust patch.
pub const OWNER_TRUST_X64: &str = "x86_64-efi/OWNER-TRUST";
pub const OWNER_TRUST_ARM64: &str = "arm64-efi/OWNER-TRUST";
pub const BIOS_BOOT: &str = "i386-pc/boot.img";
pub const BIOS_CORE_MBR: &str = "i386-pc/core-msdos.img";
pub const BIOS_CORE_GPT: &str = "i386-pc/core-gpt.img";
pub const FONT: &str = "fonts/unicode.pf2";

impl Assets {
    /// Find the assets: explicit path, `$MARSA_ASSETS`, the ones compiled into
    /// this binary, then next to the binary and the usual system locations.
    pub fn locate(explicit: Option<&Path>) -> Result<Self> {
        if explicit.is_none() && std::env::var_os("MARSA_ASSETS").is_none() && !EMBEDDED.is_empty()
        {
            return Ok(Self {
                source: Source::Embedded,
            });
        }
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
                return Ok(Self {
                    source: Source::Dir(c.clone()),
                });
            }
        }
        Err(Error::Assets(format!(
            "boot assets not found. Build them with scripts/build-boot-assets.sh, or pass --assets DIR. Looked in: {}",
            candidates.iter().map(|c| c.display().to_string()).collect::<Vec<_>>().join(", ")
        )))
    }

    /// Human-readable origin of the assets.
    pub fn describe(&self) -> String {
        match &self.source {
            Source::Embedded => "built into this program".into(),
            Source::Dir(d) => d.display().to_string(),
        }
    }

    pub fn has(&self, rel: &str) -> bool {
        match &self.source {
            Source::Embedded => EMBEDDED.iter().any(|(n, _)| *n == rel),
            Source::Dir(d) => d.join(rel).is_file(),
        }
    }

    pub fn read(&self, rel: &str) -> Result<Vec<u8>> {
        match &self.source {
            Source::Embedded => EMBEDDED
                .iter()
                .find(|(n, _)| *n == rel)
                .map(|(_, d)| d.to_vec())
                .ok_or_else(|| Error::Assets(format!("{rel}: not built in"))),
            Source::Dir(d) => {
                std::fs::read(d.join(rel)).map_err(|e| Error::Assets(format!("{rel}: {e}")))
            }
        }
    }

    /// Can sticks for x86_64 UEFI be made Secure Boot capable with these assets?
    pub fn secure_boot_x64(&self) -> bool {
        self.has(OWNER_TRUST_X64) && self.has(SHIM_X64) && self.has(MOKMANAGER_X64)
    }

    /// Same for ARM64 UEFI.
    pub fn secure_boot_arm64(&self) -> bool {
        self.has(OWNER_TRUST_ARM64) && self.has(SHIM_ARM64) && self.has(MOKMANAGER_ARM64)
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
        let sums = self
            .read("SHA256SUMS")
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .ok_or_else(|| {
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
