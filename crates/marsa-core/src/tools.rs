// SPDX-License-Identifier: GPL-3.0-or-later
//! Thin wrappers around the standard Linux filesystem tools. They are called
//! with explicit argument lists (never through a shell), and a missing tool is
//! reported with the package that provides it.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::partition::DataFs;
use crate::{Error, Result};

fn hint(tool: &str) -> &'static str {
    match tool {
        "mke2fs" | "debugfs" => "install e2fsprogs",
        "mkfs.fat" => "install dosfstools",
        "mkfs.exfat" => "install exfatprogs",
        "mkntfs" => "install ntfs-3g",
        "mcopy" | "mdeltree" | "mtype" | "mmd" => "install mtools",
        "blockdev" | "udevadm" => "install util-linux / udev",
        _ => "install the package that provides it",
    }
}

/// Run a tool and return its stdout. Stderr is folded into the error.
pub fn run(tool: &str, args: &[OsString]) -> Result<Vec<u8>> {
    let out = Command::new(tool)
        .args(args)
        .env("MTOOLS_SKIP_CHECK", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Error::MissingTool(tool.into(), hint(tool).into())
            } else {
                Error::Io(e)
            }
        })?;
    if !out.status.success() {
        return Err(Error::Tool {
            tool: tool.into(),
            status: out.status.to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(out.stdout)
}

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// Format `target` (a file or block device) with the data filesystem.
pub fn mkfs_data(fs: DataFs, target: &Path, label: &str) -> Result<()> {
    let mut a: Vec<OsString>;
    let tool = match fs {
        DataFs::Ext4 => {
            a = os(&[
                "-q",
                "-t",
                "ext4",
                "-F",
                "-m",
                "0",
                "-L",
                label,
                "-E",
                "lazy_itable_init=1",
            ]);
            "mke2fs"
        }
        DataFs::Exfat => {
            a = os(&["-L", label]);
            "mkfs.exfat"
        }
        DataFs::Ntfs => {
            a = os(&["-F", "-Q", "-L", label]);
            "mkntfs"
        }
    };
    a.push(target.into());
    run(tool, &a).map(|_| ())
}

/// Format the EFI system partition as FAT32.
pub fn mkfs_esp(target: &Path, label: &str) -> Result<()> {
    let mut a = os(&["-F", "32", "-n", label]);
    a.push(target.into());
    run("mkfs.fat", &a).map(|_| ())
}

/// Copy every top-level entry of `src` into the root of the FAT image `spec`
/// (`path` or `path@@byte-offset`).
pub fn mcopy_dir(spec: &str, src: &Path) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(src)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let mut a = os(&["-i", spec, "-s", "-o", "-Q"]);
        a.push(e.path().into());
        a.push("::/".into());
        run("mcopy", &a)?;
    }
    Ok(())
}

/// Remove directories from a FAT image; missing ones are ignored.
pub fn mdeltree(spec: &str, paths: &[&str]) {
    for p in paths {
        let mut a = os(&["-i", spec]);
        a.push(format!("::/{p}").into());
        let _ = run("mdeltree", &a);
    }
}

/// Read a file out of a FAT image; `None` when it does not exist.
pub fn mtype(spec: &str, path: &str) -> Option<Vec<u8>> {
    let mut a = os(&["-i", spec]);
    a.push(format!("::/{path}").into());
    run("mtype", &a).ok()
}

/// Copy ISO files into a freshly formatted ext4 image or device under `/isos`.
pub fn ext4_seed_isos(target: &Path, isos: &[std::path::PathBuf]) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cmds = dir.path().join("cmds");
    let mut script = String::from("mkdir /isos\n");
    for iso in isos {
        let name = iso
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Error::Refused(format!("{}: unusable file name", iso.display())))?;
        let src = iso
            .canonicalize()
            .map_err(|e| Error::Refused(format!("{}: {e}", iso.display())))?;
        let src = src.to_string_lossy();
        let ok = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._+-/".contains(c))
        };
        if !ok(name) || !ok(&src) {
            return Err(Error::Refused(format!(
                "{}: to copy ISOs while creating the stick, names and paths may only use letters, digits and ._+-/ (copy it after mounting instead)",
                iso.display()
            )));
        }
        script.push_str(&format!("write {src} /isos/{name}\n"));
    }
    std::fs::write(&cmds, script)?;
    let mut a = os(&["-w", "-f"]);
    a.push(cmds.into());
    a.push(target.into());
    run("debugfs", &a)?;
    // debugfs exits 0 even when a command failed, so check each file arrived.
    for iso in isos {
        let name = iso.file_name().unwrap().to_string_lossy().to_string();
        let mut a = os(&["-R"]);
        a.push(format!("stat /isos/{name}").into());
        a.push(target.into());
        let out = run("debugfs", &a)?;
        if !String::from_utf8_lossy(&out).contains("Size:") {
            return Err(Error::Tool {
                tool: "debugfs".into(),
                status: "write failed".into(),
                stderr: format!("/isos/{name} was not written (disk too small?)"),
            });
        }
    }
    Ok(())
}
