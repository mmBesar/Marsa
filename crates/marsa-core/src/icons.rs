// SPDX-License-Identifier: GPL-3.0-or-later
//! Menu icons, drawn from scratch (no logos): a coloured badge with the distro's
//! initial for ISOs, and plain line glyphs for the system entries. They are
//! 32x32 PNGs named after the `--class` the menu gives each entry.

use crate::theme::{png_rgba, Rgb, ThemeFile};

const N: usize = 32;
const SS: usize = 4; // supersampling per axis

/// ISO classes: (class name, initial, colour). Matched from the file name by the menu.
const BADGES: &[(&str, char, u32)] = &[
    ("ubuntu", 'U', 0xE9692C),
    ("mint", 'M', 0x5FA85A),
    ("pop", 'P', 0x48B9C7),
    ("debian", 'D', 0xD70A53),
    ("fedora", 'F', 0x3C6EB4),
    ("arch", 'A', 0x1793D1),
    ("manjaro", 'J', 0x35BF5C),
    ("opensuse", 'S', 0x73BA25),
    ("nixos", 'N', 0x5277C3),
    ("alpine", 'L', 0x0D597F),
    ("void", 'V', 0x478061),
    ("kali", 'K', 0x367BF0),
    ("tails", 'T', 0x56347C),
    ("gentoo", 'G', 0x7A6AB8),
    ("rocky", 'R', 0x10B981),
    ("alma", 'Z', 0xE0457B),
    ("centos", 'C', 0x932279),
    ("proxmox", 'X', 0xE57000),
    ("windows", 'W', 0x0078D4),
];

/// 5x7 capital letters (original pixel font), one string of 7 rows of 5 columns.
fn glyph(c: char) -> [&'static str; 7] {
    match c {
        'A' => [
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'C' => [
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ],
        'D' => [
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ],
        'F' => [
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ],
        'G' => [
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ],
        'J' => [
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
        'K' => [
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ],
        'L' => [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
        'M' => [
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ],
        'N' => [
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ],
        'P' => [
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
        'R' => [
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ],
        'S' => [
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
        'T' => [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
        'U' => [
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'V' => [
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
        'W' => [
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ],
        'X' => [
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ],
        'Z' => [
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ],
        _ => [
            "#####", "#...#", "#...#", "#...#", "#...#", "#...#", "#####",
        ],
    }
}

/// Shape given as "is this point inside" in a 32x32 space.
fn raster(color: Rgb, inside: &dyn Fn(f32, f32) -> Option<Rgb>) -> Vec<u8> {
    let mut px = Vec::with_capacity(N * N * 4);
    for y in 0..N {
        for x in 0..N {
            let (mut r, mut g, mut b, mut a) = (0f32, 0f32, 0f32, 0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let fx = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    if let Some(c) = inside(fx, fy) {
                        r += c.0 as f32;
                        g += c.1 as f32;
                        b += c.2 as f32;
                        a += 1.0;
                    }
                }
            }
            if a > 0.0 {
                px.extend_from_slice(&[
                    (r / a) as u8,
                    (g / a) as u8,
                    (b / a) as u8,
                    (a / (SS * SS) as f32 * 255.0) as u8,
                ]);
            } else {
                px.extend_from_slice(&[color.0, color.1, color.2, 0]);
            }
        }
    }
    px
}

fn badge(letter: char, color: Rgb) -> Vec<u8> {
    let ink = if color.luminance() > 0.35 {
        Rgb(0x0d, 0x0d, 0x12)
    } else {
        Rgb(0xfa, 0xfa, 0xfa)
    };
    let g = glyph(letter);
    let scale = 2.6f32;
    let (gw, gh) = (5.0 * scale, 7.0 * scale);
    let (ox, oy) = (16.0 - gw / 2.0, 16.0 - gh / 2.0);
    raster(color, &|x, y| {
        let (dx, dy) = (x - 16.0, y - 16.0);
        if dx * dx + dy * dy > 15.0 * 15.0 {
            return None;
        }
        let (gx, gy) = ((x - ox) / scale, (y - oy) / scale);
        if (0.0..5.0).contains(&gx) && (0.0..7.0).contains(&gy) {
            let row = g[gy as usize].as_bytes();
            if row[gx as usize] == b'#' {
                return Some(ink);
            }
        }
        Some(color)
    })
}

fn ring(x: f32, y: f32, cx: f32, cy: f32, outer: f32, inner: f32) -> bool {
    let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
    d2 <= outer * outer && d2 >= inner * inner
}

/// Clockwise angle in degrees from "up" (0..360).
fn angle(x: f32, y: f32) -> f32 {
    let a = (x - 16.0).atan2(16.0 - y).to_degrees();
    if a < 0.0 {
        a + 360.0
    } else {
        a
    }
}

fn rrect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
}

fn tri(x: f32, y: f32, p: [(f32, f32); 3]) -> bool {
    let s = |a: (f32, f32), b: (f32, f32)| (x - b.0) * (a.1 - b.1) - (a.0 - b.0) * (y - b.1);
    let (d1, d2, d3) = (s(p[0], p[1]), s(p[1], p[2]), s(p[2], p[0]));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

fn system_glyph(name: &str, c: Rgb, halo: Rgb) -> Vec<u8> {
    let shape = |x: f32, y: f32| -> bool {
        match name {
            // a disc: ring with a hub
            "iso" => ring(x, y, 16.0, 16.0, 13.0, 9.5) || ring(x, y, 16.0, 16.0, 4.0, 0.0),
            // power symbol: broken ring with a bar
            "shutdown" => {
                let a = angle(x, y);
                (ring(x, y, 16.0, 17.0, 11.5, 8.5) && (32.0..=328.0).contains(&a))
                    || rrect(x, y, 14.5, 3.5, 17.5, 16.0, 1.5)
            }
            // circular arrow
            "reboot" => {
                let a = angle(x, y);
                (ring(x, y, 16.0, 16.0, 11.5, 8.5) && !(20.0..70.0).contains(&a))
                    || tri(x, y, [(16.0, 1.5), (16.0, 11.5), (24.0, 6.5)])
            }
            // a chip with pins
            "firmware" => {
                (rrect(x, y, 8.0, 8.0, 24.0, 24.0, 2.5)
                    && !rrect(x, y, 12.5, 12.5, 19.5, 19.5, 1.0))
                    || [11.0, 15.0, 19.0].iter().any(|&p| {
                        rrect(x, y, p, 3.5, p + 2.0, 8.0, 0.5)
                            || rrect(x, y, p, 24.0, p + 2.0, 28.5, 0.5)
                            || rrect(x, y, 3.5, p, 8.0, p + 2.0, 0.5)
                            || rrect(x, y, 24.0, p, 28.5, p + 2.0, 0.5)
                    })
            }
            // an internal drive
            "internal" => {
                (rrect(x, y, 3.0, 8.0, 29.0, 24.0, 3.0) && !rrect(x, y, 5.5, 10.5, 26.5, 21.5, 1.5))
                    || ring(x, y, 23.5, 19.0, 1.8, 0.0)
                    || rrect(x, y, 7.5, 17.5, 16.0, 19.5, 1.0)
            }
            _ => false,
        }
    };
    // A thin outline in the background colour keeps the glyph readable on the
    // accent-coloured selection bar as well as on the menu panel.
    raster(c, &|x, y| {
        if shape(x, y) {
            return Some(c);
        }
        let d = 1.5f32;
        let near = [
            (d, 0.0),
            (-d, 0.0),
            (0.0, d),
            (0.0, -d),
            (d, d),
            (-d, -d),
            (d, -d),
            (-d, d),
        ]
        .iter()
        .any(|(dx, dy)| shape(x + dx, y + dy));
        near.then_some(halo)
    })
}

/// All icon files for a theme, with the system glyphs in the theme's text colour.
pub fn files(text: Rgb, halo: Rgb) -> Vec<ThemeFile> {
    let mut v = Vec::new();
    for &(name, letter, color) in BADGES {
        v.push(ThemeFile {
            name: format!("icons/{name}.png"),
            data: png_rgba(N as u32, N as u32, &badge(letter, Rgb::hex(color))),
        });
    }
    for name in ["iso", "shutdown", "reboot", "firmware", "internal"] {
        v.push(ThemeFile {
            name: format!("icons/{name}.png"),
            data: png_rgba(N as u32, N as u32, &system_glyph(name, text, halo)),
        });
    }
    v
}

/// The class names the menu script may hand out (kept in step with the script).
pub fn classes() -> Vec<&'static str> {
    BADGES.iter().map(|b| b.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_32px_png_with_some_ink() {
        for f in files(Rgb(200, 200, 220), Rgb(20, 20, 30)) {
            assert!(f.name.starts_with("icons/") && f.name.ends_with(".png"));
            assert_eq!(&f.data[..8], b"\x89PNG\r\n\x1a\n", "{}", f.name);
        }
        for name in ["iso", "shutdown", "reboot", "firmware", "internal"] {
            let px = system_glyph(name, Rgb(255, 255, 255), Rgb(0, 0, 0));
            assert!(px.chunks(4).any(|p| p[3] > 128), "{name} is empty");
        }
        for &(n, l, c) in BADGES {
            let px = badge(l, Rgb::hex(c));
            assert!(px.chunks(4).filter(|p| p[3] > 128).count() > 400, "{n}");
        }
    }
}
