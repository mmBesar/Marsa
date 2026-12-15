// SPDX-License-Identifier: GPL-3.0-or-later
//! Dev helper: run the fake-capacity check on a file or device (DESTROYS its content).
//!   cargo run -p marsa-core --example capcheck -- <path> [size-bytes]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&a[1]).unwrap();
    let size = a.get(2).map(|s| s.parse().unwrap()).unwrap_or_else(|| f.metadata().unwrap().len());
    let t = std::time::Instant::now();
    let r = marsa_core::capacity::check(&mut f, size, 42, &mut |f| marsa_core::capacity::flush_device(f), &mut |_, _| {});
    println!("{:?} in {:?}", r.map(|_| "ok"), t.elapsed());
}
