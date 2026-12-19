// SPDX-License-Identifier: GPL-3.0-or-later
//! Writing Marsa to a disk image or a real device, and refreshing it later
//! without touching the ISOs.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use crate::assets::{self, Assets};
use crate::blockio::Slice;
use crate::diag;
use crate::partition::{self, DataFs, Layout, PartKind, Table, SECTOR};
use crate::profile::ProfileSet;
use crate::secureboot::{self, SbKey};
use crate::settings::Settings;
use crate::{bios, capacity, ext4, fat, grubgen, theme, tools, Error, Result};

pub const ESP_LABEL: &str = "MARSAEFI";

/// Which boot paths to put on the stick. One stick can hold all of them.
#[derive(Debug, Clone, Copy)]
pub struct Targets {
    pub efi_x86_64: bool,
    pub efi_arm64: bool,
    pub bios: bool,
}

impl Targets {
    /// Everything the assets provide.
    pub fn all_available(a: &Assets, table: Table) -> Self {
        Self {
            efi_x86_64: a.has(assets::X86_64_EFI),
            efi_arm64: a.has(assets::ARM64_EFI),
            bios: a.has_bios(table),
        }
    }
    pub fn any(&self) -> bool {
        self.efi_x86_64 || self.efi_arm64 || self.bios
    }
}

/// Whether the stick should work with UEFI Secure Boot turned on.
pub enum SbChoice {
    /// Plain GRUB; Secure Boot has to be off on the computer.
    Off,
    /// Shim + GRUB signed with this (new) key.
    On(Box<SbKey>),
    /// `update` only: leave a stick as it is (Secure Boot or not).
    Keep,
}

pub struct Options {
    pub table: Table,
    pub fs: DataFs,
    pub esp_mib: u64,
    pub settings: Settings,
    pub profiles: ProfileSet,
    pub assets: Assets,
    pub targets: Targets,
    /// ISOs to copy onto the stick while creating it (ext4 only).
    pub isos: Vec<PathBuf>,
    pub secure_boot: SbChoice,
    /// Write and read back test blocks over the whole stick first, to catch fake-capacity drives.
    pub check_capacity: bool,
}

/// Write one CPU type's EFI boot files into `boot`. With a key: Microsoft-signed
/// shim as the removable-media loader, then our GRUB signed with the stick's key.
#[allow(clippy::too_many_arguments)]
fn stage_efi_set(
    boot: &Path,
    o: &Options,
    key: Option<&SbKey>,
    suffix: &str,
    grub_asset: &str,
    shim_asset: &str,
    mm_asset: &str,
) -> Result<()> {
    let grub = o.assets.read(grub_asset)?;
    let up = suffix.to_uppercase();
    match key {
        None => std::fs::write(boot.join(format!("BOOT{up}.EFI")), grub)?,
        Some(k) => {
            std::fs::write(
                boot.join(format!("BOOT{up}.EFI")),
                o.assets.read(shim_asset)?,
            )?;
            std::fs::write(
                boot.join(format!("mm{suffix}.efi")),
                o.assets.read(mm_asset)?,
            )?;
            std::fs::write(boot.join(format!("grub{suffix}.efi")), k.sign_pe(&grub)?)?;
        }
    }
    Ok(())
}

/// Write the ESP content (menu scripts, theme, GRUB images) into `dir`.
/// `efi` false leaves the boot loaders out (used when they cannot be signed).
fn stage_esp(o: &Options, dir: &Path, key: Option<&SbKey>, efi: bool) -> Result<()> {
    let grub = dir.join("marsa/grub");
    std::fs::create_dir_all(grub.join("fonts"))?;
    std::fs::create_dir_all(grub.join("theme"))?;
    std::fs::write(grub.join("grub.cfg"), grubgen::main_cfg())?;
    std::fs::write(
        grub.join("settings.cfg"),
        grubgen::settings_cfg(&o.settings)?,
    )?;
    std::fs::write(
        grub.join("profiles.cfg"),
        grubgen::profiles_cfg(&o.profiles)?,
    )?;
    std::fs::write(grub.join("fonts/unicode.pf2"), o.assets.read(assets::FONT)?)?;
    std::fs::write(grub.join("hook.sh"), include_str!("../hooks/marsa-hook.sh"))?;
    let accent = o.settings.accent()?;
    for f in theme::render(&o.settings.menu.theme, &accent, &o.settings.menu.title)? {
        let path = grub.join("theme").join(&f.name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, f.data)?;
    }
    std::fs::write(dir.join("marsa/marsa.toml"), o.settings.to_toml())?;
    std::fs::write(dir.join("marsa/VERSION"), env!("CARGO_PKG_VERSION"))?;
    if let Some(k) = key {
        std::fs::write(dir.join(secureboot::KEY_FILE), k.cert_der())?;
        std::fs::write(
            dir.join("READ-ME-FIRST.txt"),
            secureboot::readme_text(&k.name(), &k.fingerprint()),
        )?;
        std::fs::write(
            dir.join(secureboot::INFO_FILE),
            secureboot::info_text(&k.fingerprint()),
        )?;
        // The stick carries its own signing key, so it can be updated from any
        // computer (see secureboot::STICK_KEY_DIR for why this is acceptable).
        let kd = dir.join(secureboot::STICK_KEY_DIR);
        std::fs::create_dir_all(&kd)?;
        std::fs::write(kd.join("key.pem"), k.key_pem()?)?;
        std::fs::write(kd.join("cert.pem"), k.cert_pem())?;
    }
    if efi {
        let boot = dir.join("EFI/BOOT");
        std::fs::create_dir_all(&boot)?;
        if o.targets.efi_x86_64 {
            stage_efi_set(
                &boot,
                o,
                key,
                "x64",
                assets::X86_64_EFI,
                assets::SHIM_X64,
                assets::MOKMANAGER_X64,
            )?;
        }
        if o.targets.efi_arm64 {
            stage_efi_set(
                &boot,
                o,
                key,
                "aa64",
                assets::ARM64_EFI,
                assets::SHIM_ARM64,
                assets::MOKMANAGER_ARM64,
            )?;
        }
    }
    Ok(())
}

/// The signing key stored on the stick itself; `None` unless it is there and its
/// fingerprint matches the one the stick says it uses.
fn key_from_stick(
    f: &mut std::fs::File,
    esp: &partition::Part,
    fingerprint: &str,
) -> Option<SbKey> {
    let mut read = |name: &str| -> Option<String> {
        let slice = Slice::new(&mut *f, esp.offset_bytes(), esp.size_bytes());
        let b = fat::read_file(slice, &format!("{}/{name}", secureboot::STICK_KEY_DIR)).ok()??;
        String::from_utf8(b).ok()
    };
    let key = read("key.pem")?;
    let cert = read("cert.pem")?;
    let k = SbKey::from_pem(&key, &cert).ok()?;
    (k.fingerprint() == fingerprint).then_some(k)
}

fn write_at<W: Write + Seek>(w: &mut W, offset: u64, data: &[u8]) -> Result<()> {
    w.seek(SeekFrom::Start(offset))?;
    w.write_all(data)?;
    Ok(())
}

/// Partition table, BIOS boot code and core image.
fn write_boot_structures<W: Write + Seek>(w: &mut W, layout: &Layout, o: &Options) -> Result<()> {
    let sig = u32::from_le_bytes(
        *uuid::Uuid::new_v4()
            .as_bytes()
            .first_chunk::<4>()
            .expect("4 bytes"),
    );
    let (sector0, gpt) = match layout.table {
        Table::Mbr => (partition::build_mbr(layout, &[], sig)?, None),
        Table::Gpt => {
            let g = partition::build_gpt(layout, &[])?;
            (g.protective_mbr, Some(g))
        }
    };
    let mut final0 = sector0;
    if o.targets.bios {
        let (lba, room) = layout.bios_embed().ok_or_else(|| {
            Error::Layout("this layout has no room for the BIOS boot code".into())
        })?;
        let boot_img = o.assets.read(assets::BIOS_BOOT)?;
        let core_img = o.assets.read(Assets::core_name(layout.table))?;
        let patched = bios::patch(&boot_img, &core_img, lba, &sector0)?;
        if (patched.core.len() as u64 / SECTOR) > room {
            return Err(Error::Layout(format!(
                "BIOS core image ({} sectors) does not fit in the {room} sectors available",
                patched.core.len() as u64 / SECTOR
            )));
        }
        write_at(w, lba * SECTOR, &patched.core)?;
        final0 = patched.boot_sector;
    }
    write_at(w, 0, &final0)?;
    if let Some(g) = gpt {
        write_at(w, SECTOR, &g.primary_header)?;
        write_at(w, 2 * SECTOR, &g.entries)?;
        write_at(w, g.backup_entries_lba * SECTOR, &g.entries)?;
        write_at(w, (layout.total_sectors - 1) * SECTOR, &g.backup_header)?;
    }
    Ok(())
}

/// Copy `len` bytes of `src` into `dst` at `dst_off`, skipping all-zero blocks
/// (the image is freshly created, so unwritten means zero).
fn splice_sparse(src: &mut File, len: u64, dst: &mut File, dst_off: u64) -> Result<()> {
    const BLK: usize = 1 << 20;
    let mut buf = vec![0u8; BLK];
    src.seek(SeekFrom::Start(0))?;
    let mut pos = 0u64;
    while pos < len {
        let n = BLK.min((len - pos) as usize);
        src.read_exact(&mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            write_at(dst, dst_off + pos, &buf[..n])?;
        }
        pos += n as u64;
    }
    Ok(())
}

fn require_secure_boot_assets(o: &Options) -> Result<()> {
    let mut missing = Vec::new();
    if o.targets.efi_x86_64 && !o.assets.secure_boot_x64() {
        missing.push("x86_64");
    }
    if o.targets.efi_arm64 && !o.assets.secure_boot_arm64() {
        missing.push("ARM64");
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(Error::Refused(format!(
        "these boot files cannot be made Secure Boot capable for {}: they were built \
         without shim or Marsa's GRUB patch. Use a release build of marsa, or leave \
         Secure Boot off (--secure-boot off)",
        missing.join(" and ")
    )))
}

fn check_assets(o: &Options) -> Result<()> {
    o.assets.verify()?;
    if !o.targets.any() {
        return Err(Error::Assets(
            "no boot targets selected or available in the assets".into(),
        ));
    }
    o.settings.validate()?;
    if matches!(o.secure_boot, SbChoice::On(_)) {
        require_secure_boot_assets(o)?;
    }
    if o.fs != DataFs::Ext4 {
        return Err(Error::Refused(
            "only ext4 is built in for now (exFAT/NTFS for Windows-readable sticks are planned)"
                .into(),
        ));
    }
    Ok(())
}

pub struct Report {
    pub layout: Layout,
    pub targets: Targets,
    /// Fingerprint of the stick's Secure Boot key, when it has one.
    pub secure_boot: Option<String>,
}

/// The key to sign with, saved to the key store first so a stick never exists
/// whose key has been lost.
fn prepare_key<'a>(o: &'a Options, log: &mut dyn FnMut(&str)) -> Result<Option<&'a SbKey>> {
    match &o.secure_boot {
        SbChoice::On(k) => {
            let k: &SbKey = k;
            let dir = secureboot::key_dir()?;
            let d = k.save(&dir)?;
            log(&format!(
                "saved this stick's signing key in {}",
                d.display()
            ));
            Ok(Some(k))
        }
        _ => Ok(None),
    }
}

/// Create a bootable raw disk image (also usable in QEMU / virt-manager).
pub fn create_image(
    path: &Path,
    size_bytes: u64,
    o: &Options,
    log: &mut dyn FnMut(&str),
) -> Result<Report> {
    check_assets(o)?;
    let key = prepare_key(o, log)?;
    let layout = Layout::plan(size_bytes, o.table, o.fs, o.esp_mib)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));

    log(&format!(
        "creating {} ({} MiB, {} partition table)",
        path.display(),
        size_bytes / partition::MIB,
        o.table.as_str()
    ));
    let mut img = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    img.set_len(layout.total_sectors * SECTOR)?;

    write_boot_structures(&mut img, &layout, o)?;
    log("wrote partition table and BIOS boot code");

    let stage = tempfile::tempdir_in(parent)?;
    stage_esp(o, stage.path(), key, true)?;
    let esp = layout.find(PartKind::Esp).expect("planned");
    fat::format(
        Slice::new(&mut img, esp.offset_bytes(), esp.size_bytes()),
        ESP_LABEL,
    )?;
    fat::populate(
        Slice::new(&mut img, esp.offset_bytes(), esp.size_bytes()),
        stage.path(),
    )?;
    log("wrote EFI system partition");

    let data = layout.find(PartKind::Data).expect("planned");
    if o.isos.is_empty() {
        ext4::format(
            &mut Slice::new(&mut img, data.offset_bytes(), data.size_bytes()),
            data.size_bytes(),
            &o.settings.scan.data_label,
        )?;
    } else {
        // Copying files in needs the debugfs tool; build the filesystem in a temp file first.
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.as_file().set_len(data.size_bytes())?;
        ext4::format(
            tmp.as_file_mut(),
            data.size_bytes(),
            &o.settings.scan.data_label,
        )?;
        tools::ext4_seed_isos(tmp.path(), &o.isos)?;
        log(&format!("copied {} ISO file(s) into /isos", o.isos.len()));
        splice_sparse(
            tmp.as_file_mut(),
            data.size_bytes(),
            &mut img,
            data.offset_bytes(),
        )?;
    }
    log(&format!(
        "wrote data partition ({}, label {})",
        o.fs.as_str(),
        o.settings.scan.data_label
    ));
    img.sync_all()?;
    Ok(Report {
        layout,
        targets: o.targets,
        secure_boot: key.map(|k| k.fingerprint()),
    })
}

// ---------------------------------------------------------------------------
// Real devices

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub model: String,
    pub removable: bool,
    pub usb: bool,
}

fn sys_read(name: &str, rel: &str) -> Option<String> {
    std::fs::read_to_string(format!("/sys/block/{name}/{rel}"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// One mounted file system that lives on the disk being worked on.
#[derive(Debug, Clone)]
struct Mounted {
    /// Device node, for example `/dev/sdc1`.
    src: String,
    /// Partition number, `None` when the whole disk is mounted.
    part: Option<u32>,
    dir: PathBuf,
    fstype: String,
}

/// `/proc/mounts` writes spaces, tabs and backslashes as octal escapes (`\040`).
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mounted entries that belong to this disk: the disk itself or its partitions.
fn mounted_parts(path: &Path) -> Vec<Mounted> {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let p = path.to_string_lossy();
    let mut out = Vec::new();
    for line in mounts.lines() {
        let mut it = line.split_whitespace();
        let src = it.next().unwrap_or("");
        let dir = it.next().unwrap_or("");
        let fstype = it.next().unwrap_or("").to_string();
        let part = if src == p {
            Some(None)
        } else if let Some(r) = src.strip_prefix(p.as_ref()) {
            let r = r.strip_prefix('p').unwrap_or(r);
            r.parse::<u32>().ok().map(Some)
        } else {
            None
        };
        if let Some(part) = part {
            out.push(Mounted {
                src: src.to_string(),
                part,
                dir: PathBuf::from(unescape_mount(dir)),
                fstype,
            });
        }
    }
    out
}

/// Folders that belong to the running system. A real USB stick is never mounted
/// there, so if one of these shows up the "disk" is not what the user thinks.
fn is_system_dir(d: &Path) -> bool {
    const SYSTEM: [&str; 12] = [
        "/",
        "/boot",
        "/boot/efi",
        "/efi",
        "/home",
        "/usr",
        "/var",
        "/etc",
        "/nix",
        "/opt",
        "/srv",
        "/root",
    ];
    SYSTEM.iter().any(|s| d == Path::new(s))
}

/// Unmount the given entries (desktops mount new sticks on their own, and the
/// user should not have to undo that). Only entries on the target disk are ever
/// passed in. Fails with a clear message when a program is still using one.
fn unmount_entries(
    path: &Path,
    only: &dyn Fn(&Mounted) -> bool,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    for _ in 0..3 {
        let list: Vec<Mounted> = mounted_parts(path)
            .into_iter()
            .filter(|m| only(m))
            .collect();
        if list.is_empty() {
            return Ok(());
        }
        for m in list.iter().rev() {
            if is_system_dir(&m.dir) {
                return Err(Error::Refused(format!(
                    "{} is mounted at {}, which is part of the running system. Marsa will not touch it",
                    m.src,
                    m.dir.display()
                )));
            }
            let c = std::ffi::CString::new(m.dir.as_os_str().as_bytes())
                .map_err(|_| Error::Refused("odd mount point name".into()))?;
            // SAFETY: umount2 on a valid NUL-terminated path; flags 0 is a plain,
            // non-forced unmount that fails with EBUSY instead of cutting off users.
            let rc = unsafe { libc::umount2(c.as_ptr(), 0) };
            if rc != 0 {
                let e = std::io::Error::last_os_error();
                return Err(Error::Refused(format!(
                    "could not unmount {} from {} ({e}). A program is probably still using it: close its windows or terminals and try again",
                    m.src,
                    m.dir.display()
                )));
            }
            log(&format!("unmounted {} (was at {})", m.src, m.dir.display()));
        }
    }
    match mounted_parts(path).into_iter().find(|m| only(m)) {
        Some(m) => Err(Error::Refused(format!(
            "{} keeps getting mounted again by your desktop; unmount it and try again",
            m.src
        ))),
        None => Ok(()),
    }
}

/// What is on a drive now, shown before anything is erased.
#[derive(Debug, Clone)]
pub struct Occupant {
    pub node: String,
    pub label: Option<String>,
    pub fstype: Option<String>,
    pub size_bytes: u64,
    pub used_bytes: Option<u64>,
    pub mounted_at: Option<PathBuf>,
}

/// Names in `/dev/disk/by-label` escape odd bytes as `\xNN`.
fn unescape_hex(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' {
            if let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn label_of(node: &Path) -> Option<String> {
    for e in std::fs::read_dir("/dev/disk/by-label").ok()?.flatten() {
        if e.path().canonicalize().ok().as_deref() == Some(node) {
            return Some(unescape_hex(&e.file_name().to_string_lossy()));
        }
    }
    None
}

#[allow(clippy::unnecessary_cast)]
fn used_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs fills a zeroed struct for a valid NUL-terminated path.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    Some((st.f_blocks as u64).saturating_sub(st.f_bfree as u64) * frsize)
}

/// The partitions on a disk, with label, file system and how full they are.
pub fn occupants(info: &DeviceInfo) -> Vec<Occupant> {
    let mounts = mounted_parts(&info.path);
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(format!("/sys/block/{}", info.name)) else {
        return out;
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if !n.starts_with(&info.name) || !e.path().join("partition").exists() {
            continue;
        }
        let node = PathBuf::from(format!("/dev/{n}"));
        let size_bytes = std::fs::read_to_string(e.path().join("size"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
            * 512;
        let m = mounts.iter().find(|m| Path::new(&m.src) == node);
        out.push(Occupant {
            label: label_of(&node),
            fstype: m.map(|m| m.fstype.clone()),
            used_bytes: m.and_then(|m| used_bytes(&m.dir)),
            mounted_at: m.map(|m| m.dir.clone()),
            size_bytes,
            node: n,
        });
    }
    out.sort_by(|a, b| a.node.cmp(&b.node));
    out
}

/// Disks the user might want to install to: USB and removable ones first.
pub fn list_devices() -> Vec<DeviceInfo> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/block") else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if ["loop", "ram", "zram", "dm-", "sr", "md", "nbd", "fd"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            continue;
        }
        let size_bytes = sys_read(&name, "size")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            * 512;
        if size_bytes == 0 {
            continue;
        }
        let link = std::fs::read_link(format!("/sys/block/{name}"))
            .map(|l| l.to_string_lossy().to_string())
            .unwrap_or_default();
        let vendor = sys_read(&name, "device/vendor").unwrap_or_default();
        let model = sys_read(&name, "device/model").unwrap_or_else(|| "unknown".into());
        out.push(DeviceInfo {
            path: PathBuf::from(format!("/dev/{name}")),
            model: format!("{vendor} {model}").trim().to_string(),
            removable: sys_read(&name, "removable").as_deref() == Some("1"),
            usb: link.contains("/usb"),
            size_bytes,
            name,
        });
    }
    out.sort_by_key(|d| (!(d.usb || d.removable), d.name.clone()));
    out
}

/// Look at a block device and refuse anything that is not a whole disk.
pub fn inspect_device(dev: &Path) -> Result<DeviceInfo> {
    let path = dev
        .canonicalize()
        .map_err(|e| Error::Refused(format!("{}: {e}", dev.display())))?;
    let md = std::fs::metadata(&path)?;
    if !md.file_type().is_block_device() {
        return Err(Error::Refused(format!(
            "{} is not a block device",
            path.display()
        )));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    if !Path::new(&format!("/sys/block/{name}")).exists() {
        return Err(Error::Refused(format!(
            "{} looks like a partition; give the whole disk (for example /dev/sdb, not /dev/sdb1)",
            path.display()
        )));
    }
    let size_bytes = sys_read(&name, "size")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
        * 512;
    let link = std::fs::read_link(format!("/sys/block/{name}"))
        .map(|l| l.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(DeviceInfo {
        path,
        model: sys_read(&name, "device/model").unwrap_or_else(|| "unknown".into()),
        removable: sys_read(&name, "removable").as_deref() == Some("1"),
        usb: link.contains("/usb"),
        size_bytes,
        name,
    })
}

#[repr(C)]
struct BlkpgPartition {
    start: i64,
    length: i64,
    pno: libc::c_int,
    devname: [u8; 64],
    volname: [u8; 64],
}

#[repr(C)]
struct BlkpgIoctlArg {
    op: libc::c_int,
    flags: libc::c_int,
    datalen: libc::c_int,
    data: *mut libc::c_void,
}

fn partitions_visible(name: &str, layout: &Layout) -> bool {
    layout.parts.iter().all(|p| {
        let n = if name.ends_with(|c: char| c.is_ascii_digit()) {
            format!("{name}p{}", p.index)
        } else {
            format!("{name}{}", p.index)
        };
        Path::new(&format!("/sys/block/{name}/{n}")).exists()
    })
}

/// Make the kernel notice the new partitions so the stick can be used right away.
/// Best effort: the data is already on the device either way.
fn reread_partitions(dev: &File, name: &str, layout: &Layout) {
    use std::os::unix::io::AsRawFd;
    const BLKRRPART: libc::Ioctl = 0x125F;
    const BLKPG: libc::Ioctl = 0x1269;
    let fd = dev.as_raw_fd();
    // SAFETY: plain ioctls on an open block device file descriptor; the structs
    // match the kernel's `blkpg_ioctl_arg` / `blkpg_partition` layout.
    unsafe {
        libc::ioctl(fd, BLKRRPART);
    }
    for _ in 0..10 {
        if partitions_visible(name, layout) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // Some devices refuse a full re-read; add the partitions one by one instead.
    for p in &layout.parts {
        for op in [2, 1] {
            let mut part = BlkpgPartition {
                start: p.offset_bytes() as i64,
                length: p.size_bytes() as i64,
                pno: p.index as libc::c_int,
                devname: [0; 64],
                volname: [0; 64],
            };
            let mut arg = BlkpgIoctlArg {
                op,
                flags: 0,
                datalen: std::mem::size_of::<BlkpgPartition>() as libc::c_int,
                data: &mut part as *mut _ as *mut libc::c_void,
            };
            // SAFETY: see above.
            unsafe {
                libc::ioctl(fd, BLKPG, &mut arg as *mut BlkpgIoctlArg);
            }
        }
    }
}

/// Fake-capacity test (see `capacity.rs`). The device is about to be erased anyway.
fn check_real_capacity(info: &DeviceInfo, log: &mut dyn FnMut(&str)) -> Result<()> {
    log("checking that the drive really has the space it reports (about a minute on slow drives)");
    let mut dev = OpenOptions::new().read(true).write(true).open(&info.path)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let started = std::time::Instant::now();
    let mut last = started;
    let cov = capacity::check(
        &mut dev,
        info.size_bytes,
        nonce,
        &mut |f| capacity::flush_device(f),
        &mut |phase, done, total| {
            if last.elapsed() >= std::time::Duration::from_secs(5) {
                last = std::time::Instant::now();
                log(&format!(
                    "still {phase}: {done} of {total} spots, {} s so far (this drive is slow)",
                    started.elapsed().as_secs()
                ));
            }
        },
        capacity::DEFAULT_BUDGET,
    )?;
    if cov.checked < cov.total {
        log(&format!(
            "this drive is slow, so {} of {} test spots were checked: no sign of a fake, but it was a shorter test",
            cov.checked, cov.total
        ));
    } else {
        log("the drive holds the space it reports");
    }
    Ok(())
}

/// Erase and install Marsa on a whole device. The caller must already have
/// confirmed with the user; this function re-checks the safety rules.
pub fn install_device(
    info: &DeviceInfo,
    o: &Options,
    allow_fixed: bool,
    log: &mut dyn FnMut(&str),
) -> Result<Report> {
    let is_loop = info.name.starts_with("loop");
    if !(info.removable || info.usb || is_loop || allow_fixed) {
        return Err(Error::Refused(format!(
            "{} does not look like a removable or USB disk; pass --allow-fixed-disk if you are certain",
            info.path.display()
        )));
    }
    if info.size_bytes == 0 {
        return Err(Error::Refused(
            "could not read the size of the device".into(),
        ));
    }
    check_assets(o)?;
    // Desktops mount new sticks by themselves. The user already agreed to erase
    // this drive, so unmount it for them instead of asking them to.
    diag::step("install: unmounting the drive");
    unmount_entries(&info.path, &|_| true, log)?;
    diag::step("install: checking the drive's real capacity");
    if o.check_capacity && !is_loop {
        check_real_capacity(info, log)?;
    }
    let key = prepare_key(o, log)?;
    let layout = Layout::plan(info.size_bytes, o.table, o.fs, o.esp_mib)?;
    log(&format!(
        "writing partition table to {}",
        info.path.display()
    ));
    let mut dev = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&info.path)
        .map_err(|e| {
            Error::Refused(format!(
                "cannot open {}: {e} (run with sudo?)",
                info.path.display()
            ))
        })?;
    // Clear any old signatures at both ends so stale metadata cannot confuse tools.
    write_at(&mut dev, 0, &vec![0u8; 2 << 20])?;
    let end = info.size_bytes.saturating_sub(1 << 20);
    write_at(&mut dev, end, &vec![0u8; 1 << 20])?;
    write_boot_structures(&mut dev, &layout, o)?;

    let esp = layout.find(PartKind::Esp).expect("planned");
    let stage = tempfile::tempdir()?;
    stage_esp(o, stage.path(), key, true)?;
    fat::format(
        Slice::new(&mut dev, esp.offset_bytes(), esp.size_bytes()),
        ESP_LABEL,
    )?;
    fat::populate(
        Slice::new(&mut dev, esp.offset_bytes(), esp.size_bytes()),
        stage.path(),
    )?;
    log("wrote EFI system partition");

    let data = layout.find(PartKind::Data).expect("planned");
    ext4::format(
        &mut Slice::new(&mut dev, data.offset_bytes(), data.size_bytes()),
        data.size_bytes(),
        &o.settings.scan.data_label,
    )?;
    log(&format!(
        "wrote data partition ({}, label {})",
        o.fs.as_str(),
        o.settings.scan.data_label
    ));
    dev.sync_all()?;
    reread_partitions(&dev, &info.name, &layout);
    Ok(Report {
        layout,
        targets: o.targets,
        secure_boot: key.map(|k| k.fingerprint()),
    })
}

// ---------------------------------------------------------------------------
// Update

fn open_target(target: &Path) -> Result<(File, Layout, bool)> {
    let is_dev = std::fs::metadata(target)?.file_type().is_block_device();
    let mut f = OpenOptions::new().read(true).write(true).open(target)?;
    let layout = partition::read_layout(&mut f)?;
    Ok((f, layout, is_dev))
}

fn esp_of(layout: &Layout) -> Result<partition::Part> {
    layout.find(PartKind::Esp).cloned().ok_or_else(|| {
        Error::Layout("no EFI system partition found; was this stick made by Marsa?".into())
    })
}

/// Settings stored on an existing Marsa stick, if it has any.
pub fn read_installed_settings(target: &Path) -> Result<Option<Settings>> {
    let mut f = File::open(target)?;
    let layout = partition::read_layout(&mut f)?;
    let esp = esp_of(&layout)?;
    let slice = Slice::new(&mut f, esp.offset_bytes(), esp.size_bytes());
    match fat::read_file(slice, "marsa/marsa.toml")? {
        Some(bytes) => Ok(Some(Settings::from_toml(&String::from_utf8_lossy(&bytes))?)),
        None => Ok(None),
    }
}

/// Fingerprint of the Secure Boot key a stick was made with (`None`: plain stick).
pub fn installed_secure_boot(target: &Path) -> Result<Option<String>> {
    let mut f = File::open(target)?;
    let layout = partition::read_layout(&mut f)?;
    let esp = esp_of(&layout)?;
    let slice = Slice::new(&mut f, esp.offset_bytes(), esp.size_bytes());
    Ok(fat::read_file(slice, secureboot::INFO_FILE)?
        .and_then(|b| secureboot::parse_info(&String::from_utf8_lossy(&b))))
}

/// Replace the boot files and menu on an existing stick. ISOs are not touched.
pub fn update(target: &Path, o: &Options, log: &mut dyn FnMut(&str)) -> Result<Layout> {
    diag::step("update: starting");
    check_assets(o)?;
    let (mut f, layout, is_dev) = open_target(target)?;
    diag::step("update: read the stick's partition table");
    let esp = esp_of(&layout)?;
    let mut data_mounted = false;
    diag::step("update: unmounting the EFI partition if it is mounted");
    if is_dev {
        // Only what update rewrites has to be unmounted: the EFI partition (and the
        // whole disk). The data partition with your ISOs may stay mounted.
        let esp_idx = esp.index as u32;
        unmount_entries(
            target,
            &|m| m.part.is_none() || m.part == Some(esp_idx),
            log,
        )?;
        if let Some(d) = layout.find(PartKind::Data) {
            data_mounted = mounted_parts(target)
                .iter()
                .any(|m| m.part == Some(d.index as u32));
        }
    }
    // Which signing key (if any) this update uses.
    diag::step("update: reading which signing key the stick uses");
    let installed = {
        let slice = Slice::new(&mut f, esp.offset_bytes(), esp.size_bytes());
        fat::read_file(slice, secureboot::INFO_FILE)?
            .and_then(|b| secureboot::parse_info(&String::from_utf8_lossy(&b)))
    };
    let loaded;
    let mut efi = true;
    let key: Option<&SbKey> = match &o.secure_boot {
        SbChoice::On(_) => prepare_key(o, log)?,
        SbChoice::Off => None,
        SbChoice::Keep => match installed {
            None => None,
            Some(fp) => {
                let mut found = SbKey::load(&secureboot::key_dir()?, &fp)?;
                if found.is_none() {
                    // Not on this computer: the stick carries its own copy.
                    found = key_from_stick(&mut f, &esp, &fp);
                }
                loaded = found;
                if loaded.is_none() {
                    efi = false;
                    log(&format!(
                        "this stick is Secure Boot capable, but its signing key ({}...) is neither on this computer nor on the stick (a stick made by an older Marsa), so the boot files were left as they are. Run update once from the computer that made it, or add --secure-boot on to give the stick a new key",
                        &fp[..12]
                    ));
                }
                loaded.as_ref()
            }
        },
    };
    diag::step("update: preparing and signing the boot files");
    if key.is_some() && efi {
        require_secure_boot_assets(o)?;
    }
    let stage = tempfile::tempdir()?;
    stage_esp(o, stage.path(), key, efi)?;
    diag::step("update: writing the EFI partition");
    let mut names = vec!["marsa", secureboot::KEY_FILE, "READ-ME-FIRST.txt"];
    if efi {
        names.push("EFI");
    }
    fat::replace(
        Slice::new(&mut f, esp.offset_bytes(), esp.size_bytes()),
        &names,
        stage.path(),
    )?;
    if efi {
        log(if key.is_some() {
            "refreshed menu, theme and signed boot files on the EFI partition"
        } else {
            "refreshed menu, theme and GRUB images on the EFI partition"
        });
    } else {
        log("refreshed menu and theme on the EFI partition");
    }
    if data_mounted {
        log("the data partition is mounted, so its permissions were left alone (if you cannot copy files without sudo, run: chmod 777 on the mounted MARSA folder once)");
    } else if let Some(data) = layout.find(PartKind::Data) {
        diag::step("update: making the data partition's top folder writable");
        let mut slice = Slice::new(&mut f, data.offset_bytes(), data.size_bytes());
        if ext4::open_root_folder(&mut slice)? {
            log("made the top folder of the data partition writable by everyone");
        }
    }

    if o.targets.bios {
        diag::step("update: writing the BIOS boot code");
        if let Some((lba, room)) = layout.bios_embed() {
            let mut sector0 = [0u8; 512];
            f.seek(SeekFrom::Start(0))?;
            f.read_exact(&mut sector0)?;
            let boot_img = o.assets.read(assets::BIOS_BOOT)?;
            let core_img = o.assets.read(Assets::core_name(layout.table))?;
            let patched = bios::patch(&boot_img, &core_img, lba, &sector0)?;
            if patched.core.len() as u64 / SECTOR > room {
                return Err(Error::Layout(
                    "new BIOS core image no longer fits in the embedding area".into(),
                ));
            }
            write_at(&mut f, lba * SECTOR, &patched.core)?;
            write_at(&mut f, 0, &patched.boot_sector)?;
            log("refreshed BIOS boot code");
        }
    }
    diag::step("update: flushing and re-reading partitions");
    f.sync_all()?;
    if is_dev {
        if let Some(n) = target.file_name().and_then(|n| n.to_str()) {
            reread_partitions(&f, n, &layout);
        }
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_paths_are_unescaped() {
        assert_eq!(
            unescape_mount("/run/media/me/My\\040Stick"),
            "/run/media/me/My Stick"
        );
        assert_eq!(unescape_mount("/plain"), "/plain");
        assert_eq!(unescape_mount("/odd\\0"), "/odd\\0");
    }

    #[test]
    fn label_names_are_unescaped() {
        assert_eq!(unescape_hex("My\\x20Stick"), "My Stick");
        assert_eq!(unescape_hex("SDU32"), "SDU32");
    }

    #[test]
    fn system_folders_are_never_unmounted() {
        for d in ["/", "/boot", "/boot/efi", "/home", "/usr"] {
            assert!(is_system_dir(Path::new(d)), "{d}");
        }
        assert!(!is_system_dir(Path::new("/run/media/me/SDU32")));
        assert!(!is_system_dir(Path::new("/mnt/test")));
    }
}
