// SPDX-License-Identifier: GPL-3.0-or-later
//! Dev helper: run the fake-capacity check on a file or device (DESTROYS its content).
//!   cargo run -p marsa-core --example capcheck -- <path> [size-bytes]
use marsa_core::capacity;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&a[1])
        .unwrap();
    let size = a
        .get(2)
        .map(|s| s.parse().unwrap())
        .unwrap_or_else(|| f.metadata().unwrap().len());
    let t = std::time::Instant::now();
    let r = capacity::check(
        &mut f,
        size,
        42,
        &mut |f| capacity::flush_device(f),
        &mut |ph, n, total| eprintln!("{ph}: {n}/{total} ({:?})", t.elapsed()),
        capacity::DEFAULT_BUDGET,
    );
    println!("{r:?} in {:?}", t.elapsed());
}
