// SPDX-License-Identifier: GPL-3.0-or-later
//! Dev helper: sign a PE file with a key from the Marsa key store.
//!   cargo run -p marsa-core --example sbsign -- <in.efi> <out.efi> <keydir> [fingerprint]
use marsa_core::secureboot::SbKey;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&a[3]);
    let key = match a.get(4) {
        Some(fp) => SbKey::load(dir, fp).unwrap().expect("key not found"),
        None => {
            let k = SbKey::generate().unwrap();
            k.save(dir).unwrap();
            k
        }
    };
    let out = key.sign_pe(&std::fs::read(&a[1]).unwrap()).unwrap();
    std::fs::write(&a[2], out).unwrap();
    println!("{}", key.fingerprint());
}
