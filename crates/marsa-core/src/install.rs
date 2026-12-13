// SPDX-License-Identifier: GPL-3.0-or-later
//! Writing Marsa to a disk image or a real device, and refreshing it later
//! without touching the ISOs.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::assets::{self, Assets};
use crate::partition::{self, DataFs, Layout, PartKind, Table, SECTOR};
use crate::profile::ProfileSet;
use crate::settings::Settings;
use crate::{bios, grubgen, theme, tools, Error, Result};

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
}

/// Write the ESP content (menu scripts, theme, GRUB images) into `dir`.
fn stage_esp(o: &Options, dir: &Path) -> Result<()> {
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
    let accent = o.settings.accent()?;
    for f in theme::render(&o.settings.menu.theme, &accent, &o.settings.menu.title)? {
        std::fs::write(grub.join("theme").join(f.name), f.data)?;
    }
    std::fs::write(dir.join("marsa/marsa.toml"), o.settings.to_toml())?;
    std::fs::write(dir.join("marsa/VERSION"), env!("CARGO_PKG_VERSION"))?;
    let boot = dir.join("EFI/BOOT");
    std::fs::create_dir_all(&boot)?;
    if o.targets.efi_x86_64 {
        std::fs::write(boot.join("BOOTX64.EFI"), o.assets.read(assets::X86_64_EFI)?)?;
    }
    if o.targets.efi_arm64 {
        std::fs::write(boot.join("BOOTAA64.EFI"), o.assets.read(assets::ARM64_EFI)?)?;
    }
    Ok(())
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

fn check_assets(o: &Options) -> Result<()> {
    o.assets.verify()?;
    if !o.targets.any() {
        return Err(Error::Assets(
            "no boot targets selected or available in the assets".into(),
        ));
    }
    o.settings.validate()?;
    if !o.isos.is_empty() && o.fs != DataFs::Ext4 {
        return Err(Error::Refused(
            "copying ISOs while creating the stick only works with --fs ext4; for exfat/ntfs copy them after mounting".into(),
        ));
    }
    Ok(())
}

pub struct Report {
    pub layout: Layout,
    pub targets: Targets,
}

/// Create a bootable raw disk image (also usable in QEMU / virt-manager).
pub fn create_image(
    path: &Path,
    size_bytes: u64,
    o: &Options,
    log: &mut dyn FnMut(&str),
) -> Result<Report> {
    check_assets(o)?;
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
    stage_esp(o, stage.path())?;
    let esp = layout.find(PartKind::Esp).expect("planned");
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.as_file().set_len(esp.size_bytes())?;
    tools::mkfs_esp(tmp.path(), ESP_LABEL)?;
    tools::mcopy_dir(&tmp.path().to_string_lossy(), stage.path())?;
    splice_sparse(
        tmp.as_file_mut(),
        esp.size_bytes(),
        &mut img,
        esp.offset_bytes(),
    )?;
    log("wrote EFI system partition");
    drop(tmp);

    let data = layout.find(PartKind::Data).expect("planned");
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.as_file().set_len(data.size_bytes())?;
    tools::mkfs_data(o.fs, tmp.path(), &o.settings.scan.data_label)?;
    if !o.isos.is_empty() {
        tools::ext4_seed_isos(tmp.path(), &o.isos)?;
        log(&format!("copied {} ISO file(s) into /isos", o.isos.len()));
    }
    splice_sparse(
        tmp.as_file_mut(),
        data.size_bytes(),
        &mut img,
        data.offset_bytes(),
    )?;
    log(&format!(
        "wrote data partition ({}, label {})",
        o.fs.as_str(),
        o.settings.scan.data_label
    ));
    img.sync_all()?;
    Ok(Report {
        layout,
        targets: o.targets,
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

/// Look at a block device and refuse anything that is not a whole, unmounted disk.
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
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let p = path.to_string_lossy();
    for line in mounts.lines() {
        let src = line.split_whitespace().next().unwrap_or("");
        let is_part = src.strip_prefix(p.as_ref()).is_some_and(|r| {
            let r = r.strip_prefix('p').unwrap_or(r);
            !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())
        });
        if src == p || is_part {
            return Err(Error::Refused(format!(
                "{src} is mounted; unmount it first"
            )));
        }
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

fn part_node(dev: &Path, index: u8) -> PathBuf {
    let s = dev.to_string_lossy();
    if s.chars().last().is_some_and(|c| c.is_ascii_digit()) {
        PathBuf::from(format!("{s}p{index}"))
    } else {
        PathBuf::from(format!("{s}{index}"))
    }
}

fn wait_for_nodes(dev: &Path, layout: &Layout) -> Result<()> {
    let _ = tools::run("blockdev", &["--rereadpt".into(), dev.into()]);
    // Some devices (loop devices without partscan) only learn about partitions through partx.
    let _ = tools::run("partx", &["--update".into(), dev.into()]);
    let _ = tools::run("partx", &["--add".into(), dev.into()]);
    let _ = tools::run("udevadm", &["settle".into()]);
    for _ in 0..50 {
        if layout
            .parts
            .iter()
            .all(|p| part_node(dev, p.index).exists())
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(Error::Layout(format!(
        "the kernel did not create the partition nodes for {}",
        dev.display()
    )))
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
    let layout = Layout::plan(info.size_bytes, o.table, o.fs, o.esp_mib)?;
    log(&format!(
        "writing partition table to {}",
        info.path.display()
    ));
    let mut dev = OpenOptions::new().read(true).write(true).open(&info.path)?;
    // Clear any old signatures at both ends so stale metadata cannot confuse tools.
    write_at(&mut dev, 0, &vec![0u8; 2 << 20])?;
    let end = info.size_bytes.saturating_sub(1 << 20);
    write_at(&mut dev, end, &vec![0u8; 1 << 20])?;
    write_boot_structures(&mut dev, &layout, o)?;
    dev.sync_all()?;
    drop(dev);
    wait_for_nodes(&info.path, &layout)?;

    let esp = layout.find(PartKind::Esp).expect("planned");
    let esp_node = part_node(&info.path, esp.index);
    tools::mkfs_esp(&esp_node, ESP_LABEL)?;
    let stage = tempfile::tempdir()?;
    stage_esp(o, stage.path())?;
    tools::mcopy_dir(&esp_node.to_string_lossy(), stage.path())?;
    log("wrote EFI system partition");

    let data = layout.find(PartKind::Data).expect("planned");
    let data_node = part_node(&info.path, data.index);
    tools::mkfs_data(o.fs, &data_node, &o.settings.scan.data_label)?;
    if !o.isos.is_empty() {
        tools::ext4_seed_isos(&data_node, &o.isos)?;
    }
    log(&format!(
        "wrote data partition ({}, label {})",
        o.fs.as_str(),
        o.settings.scan.data_label
    ));
    let _ = tools::run("udevadm", &["settle".into()]);
    Ok(Report {
        layout,
        targets: o.targets,
    })
}

// ---------------------------------------------------------------------------
// Update

/// Where the ESP of an existing stick can be reached by mtools.
fn esp_spec(target: &Path, layout: &Layout) -> Result<String> {
    let esp = layout.find(PartKind::Esp).ok_or_else(|| {
        Error::Layout("no EFI system partition found; was this stick made by Marsa?".into())
    })?;
    let md = std::fs::metadata(target)?;
    if md.file_type().is_block_device() {
        Ok(part_node(target, esp.index).to_string_lossy().to_string())
    } else {
        Ok(format!("{}@@{}", target.display(), esp.offset_bytes()))
    }
}

/// Settings stored on an existing Marsa stick, if it has any.
pub fn read_installed_settings(target: &Path) -> Result<Option<Settings>> {
    let mut f = File::open(target)?;
    let layout = partition::read_layout(&mut f)?;
    let spec = esp_spec(target, &layout)?;
    match tools::mtype(&spec, "marsa/marsa.toml") {
        Some(bytes) => Ok(Some(Settings::from_toml(&String::from_utf8_lossy(&bytes))?)),
        None => Ok(None),
    }
}

/// Replace the boot files and menu on an existing stick. ISOs are not touched.
pub fn update(target: &Path, o: &Options, log: &mut dyn FnMut(&str)) -> Result<Layout> {
    check_assets(o)?;
    let md = std::fs::metadata(target)?;
    let is_dev = md.file_type().is_block_device();
    let mut f = OpenOptions::new().read(true).write(true).open(target)?;
    let layout = partition::read_layout(&mut f)?;
    let spec = esp_spec(target, &layout)?;
    if is_dev {
        // Make sure nothing has the ESP mounted while we rewrite it.
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        if mounts
            .lines()
            .any(|l| l.split_whitespace().next() == Some(spec.as_str()))
        {
            return Err(Error::Refused(format!(
                "{spec} is mounted; unmount it first"
            )));
        }
    }

    let stage = tempfile::tempdir()?;
    stage_esp(o, stage.path())?;
    tools::mdeltree(&spec, &["marsa", "EFI"]);
    tools::mcopy_dir(&spec, stage.path())?;
    log("refreshed menu, theme and GRUB images on the EFI partition");

    if o.targets.bios {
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
    f.sync_all()?;
    Ok(layout)
}
