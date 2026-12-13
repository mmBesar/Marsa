// SPDX-License-Identifier: GPL-3.0-or-later
// Developer helper: format a file as ext4 with Marsa's formatter.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let size: u64 = a[2].parse().unwrap();
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&a[1])
        .unwrap();
    f.set_len(size).unwrap();
    marsa_core::ext4::format(&mut f, size, "MARSA").unwrap();
}
