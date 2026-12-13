// SPDX-License-Identifier: GPL-3.0-or-later
//! Optionally embeds the GRUB boot assets into the binary.
//!
//! Set `MARSA_ASSETS_DIR` to a directory made by `scripts/build-boot-assets.sh`
//! (with `SHA256SUMS`) and every file in it is compiled in, so the resulting
//! `marsa` needs no files next to it. Without it the list is empty and the
//! assets are looked up on disk instead.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read assets dir")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            let rel = p
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=MARSA_ASSETS_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    let mut files = Vec::new();
    if let Some(dir) = std::env::var_os("MARSA_ASSETS_DIR") {
        let dir = PathBuf::from(dir)
            .canonicalize()
            .expect("MARSA_ASSETS_DIR must exist");
        assert!(
            dir.join("SHA256SUMS").is_file(),
            "MARSA_ASSETS_DIR has no SHA256SUMS"
        );
        println!("cargo:rerun-if-changed={}", dir.display());
        walk(&dir, &dir, &mut files);
    }
    let mut src = String::from("pub static EMBEDDED: &[(&str, &[u8])] = &[\n");
    for (rel, path) in &files {
        writeln!(
            src,
            "    ({rel:?}, include_bytes!({:?})),",
            path.to_string_lossy()
        )
        .unwrap();
    }
    src.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("embedded.rs");
    std::fs::write(out, src).unwrap();
}
