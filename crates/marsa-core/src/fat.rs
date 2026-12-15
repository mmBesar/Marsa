// SPDX-License-Identifier: GPL-3.0-or-later
//! FAT32 for the EFI system partition, using the `fatfs` crate (MIT).

use std::io::{Read, Seek, Write};
use std::path::Path;

use fatfs::{FatType, FileSystem, FormatVolumeOptions, FsOptions};

use crate::{Error, Result};

fn fe(e: impl std::fmt::Display) -> Error {
    Error::Layout(format!("EFI partition: {e}"))
}

fn label11(label: &str) -> [u8; 11] {
    let mut l = [b' '; 11];
    for (i, b) in label.bytes().take(11).enumerate() {
        l[i] = b;
    }
    l
}

/// Create an empty FAT32 filesystem on `io` (the whole partition).
pub fn format<T: Read + Write + Seek>(mut io: T, label: &str) -> Result<()> {
    let opts = FormatVolumeOptions::new()
        .fat_type(FatType::Fat32)
        .bytes_per_sector(512)
        .bytes_per_cluster(512)
        .volume_label(label11(label));
    fatfs::format_volume(&mut io, opts).map_err(fe)
}

fn copy_tree<T: Read + Write + Seek>(dir: &fatfs::Dir<'_, T>, src: &Path) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(src)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type()?.is_dir() {
            let sub = dir.create_dir(&name).map_err(fe)?;
            copy_tree(&sub, &e.path())?;
        } else {
            let mut f = dir.create_file(&name).map_err(fe)?;
            f.truncate().map_err(fe)?;
            f.write_all(&std::fs::read(e.path())?).map_err(fe)?;
            f.flush().map_err(fe)?;
        }
    }
    Ok(())
}

/// Copy the contents of `src` into the root of the filesystem.
pub fn populate<T: Read + Write + Seek>(io: T, src: &Path) -> Result<()> {
    let fs = FileSystem::new(io, FsOptions::new()).map_err(fe)?;
    copy_tree(&fs.root_dir(), src)?;
    fs.unmount().map_err(fe)
}

fn remove_all<T: Read + Write + Seek>(dir: &fatfs::Dir<'_, T>, name: &str) -> Result<()> {
    if let Ok(sub) = dir.open_dir(name) {
        let names: Vec<String> = sub
            .iter()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .filter(|n| n != "." && n != "..")
            .collect();
        for n in names {
            remove_all(&sub, &n)?;
        }
    }
    dir.remove(name).map_err(fe)
}

/// Replace `names` (top-level folders or files) with the contents of `src`.
pub fn replace<T: Read + Write + Seek>(io: T, names: &[&str], src: &Path) -> Result<()> {
    let fs = FileSystem::new(io, FsOptions::new()).map_err(fe)?;
    let root = fs.root_dir();
    for n in names {
        if root.open_dir(n).is_ok() {
            remove_all(&root, n)?;
        } else if root.open_file(n).is_ok() {
            root.remove(n).map_err(fe)?;
        }
    }
    copy_tree(&root, src)?;
    drop(root);
    fs.unmount().map_err(fe)
}

/// Read a file from the filesystem; `None` when it does not exist.
pub fn read_file<T: Read + Write + Seek>(io: T, path: &str) -> Result<Option<Vec<u8>>> {
    let fs = FileSystem::new(io, FsOptions::new()).map_err(fe)?;
    let root = fs.root_dir();
    let out = match root.open_file(path) {
        Ok(mut f) => {
            let mut v = Vec::new();
            f.read_to_end(&mut v).map_err(fe)?;
            Some(v)
        }
        Err(_) => None,
    };
    drop(root);
    Ok(out)
}

/// Names of the entries in a top-level folder (used by tests and `doctor`).
pub fn list<T: Read + Write + Seek>(io: T, path: &str) -> Result<Vec<String>> {
    let fs = FileSystem::new(io, FsOptions::new()).map_err(fe)?;
    let root = fs.root_dir();
    let dir = if path.is_empty() {
        root.clone()
    } else {
        root.open_dir(path).map_err(fe)?
    };
    let v = dir
        .iter()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .filter(|n| n != "." && n != "..")
        .collect();
    Ok(v)
}
