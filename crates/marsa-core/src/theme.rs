// SPDX-License-Identifier: GPL-3.0-or-later
//! Boot menu themes, rendered as GRUB gfxmenu themes.
//!
//! Themes: the four Catppuccin flavours (Latte, Frappé, Macchiato, Mocha) with
//! every accent selectable, a pure-black AMOLED theme, and two Marsa originals
//! (Harbour, a dark navy theme; Dawn, a warm light theme).
//!
//! The Catppuccin colour values are the public palette published by the
//! Catppuccin project (MIT licensed); see THIRD_PARTY.md. Everything else here
//! is original to Marsa.

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(h: u32) -> Self {
        Rgb(
            ((h >> 16) & 0xff) as u8,
            ((h >> 8) & 0xff) as u8,
            (h & 0xff) as u8,
        )
    }
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    /// WCAG relative luminance, 0.0 (black) to 1.0 (white).
    pub fn luminance(self) -> f32 {
        fn lin(c: u8) -> f32 {
            let c = c as f32 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }
}

pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub default_accent: &'static str,
    pub base: Rgb,
    pub mantle: Rgb,
    pub crust: Rgb,
    pub surface0: Rgb,
    pub overlay: Rgb,
    pub text: Rgb,
    pub subtext: Rgb,
    pub accents: &'static [(&'static str, Rgb)],
}

macro_rules! accents_catppuccin {
    ($rosewater:expr, $flamingo:expr, $pink:expr, $mauve:expr, $red:expr, $maroon:expr, $peach:expr,
     $yellow:expr, $green:expr, $teal:expr, $sky:expr, $sapphire:expr, $blue:expr, $lavender:expr) => {
        &[
            ("rosewater", Rgb::hex($rosewater)),
            ("flamingo", Rgb::hex($flamingo)),
            ("pink", Rgb::hex($pink)),
            ("mauve", Rgb::hex($mauve)),
            ("red", Rgb::hex($red)),
            ("maroon", Rgb::hex($maroon)),
            ("peach", Rgb::hex($peach)),
            ("yellow", Rgb::hex($yellow)),
            ("green", Rgb::hex($green)),
            ("teal", Rgb::hex($teal)),
            ("sky", Rgb::hex($sky)),
            ("sapphire", Rgb::hex($sapphire)),
            ("blue", Rgb::hex($blue)),
            ("lavender", Rgb::hex($lavender)),
        ]
    };
}

const MOCHA_ACCENTS: &[(&str, Rgb)] = accents_catppuccin!(
    0xf5e0dc, 0xf2cdcd, 0xf5c2e7, 0xcba6f7, 0xf38ba8, 0xeba0ac, 0xfab387, 0xf9e2af, 0xa6e3a1,
    0x94e2d5, 0x89dceb, 0x74c7ec, 0x89b4fa, 0xb4befe
);

pub const PALETTES: &[Palette] = &[
    Palette {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        dark: true,
        default_accent: "mauve",
        base: Rgb::hex(0x1e1e2e),
        mantle: Rgb::hex(0x181825),
        crust: Rgb::hex(0x11111b),
        surface0: Rgb::hex(0x313244),
        overlay: Rgb::hex(0x6c7086),
        text: Rgb::hex(0xcdd6f4),
        subtext: Rgb::hex(0xa6adc8),
        accents: MOCHA_ACCENTS,
    },
    Palette {
        id: "catppuccin-macchiato",
        name: "Catppuccin Macchiato",
        dark: true,
        default_accent: "mauve",
        base: Rgb::hex(0x24273a),
        mantle: Rgb::hex(0x1e2030),
        crust: Rgb::hex(0x181926),
        surface0: Rgb::hex(0x363a4f),
        overlay: Rgb::hex(0x6e738d),
        text: Rgb::hex(0xcad3f5),
        subtext: Rgb::hex(0xa5adcb),
        accents: accents_catppuccin!(
            0xf4dbd6, 0xf0c6c6, 0xf5bde6, 0xc6a0f6, 0xed8796, 0xee99a0, 0xf5a97f, 0xeed49f,
            0xa6da95, 0x8bd5ca, 0x91d7e3, 0x7dc4e4, 0x8aadf4, 0xb7bdf8
        ),
    },
    Palette {
        id: "catppuccin-frappe",
        name: "Catppuccin Frappé",
        dark: true,
        default_accent: "mauve",
        base: Rgb::hex(0x303446),
        mantle: Rgb::hex(0x292c3c),
        crust: Rgb::hex(0x232634),
        surface0: Rgb::hex(0x414559),
        overlay: Rgb::hex(0x737994),
        text: Rgb::hex(0xc6d0f5),
        subtext: Rgb::hex(0xa5adce),
        accents: accents_catppuccin!(
            0xf2d5cf, 0xeebebe, 0xf4b8e4, 0xca9ee6, 0xe78284, 0xea999c, 0xef9f76, 0xe5c890,
            0xa6d189, 0x81c8be, 0x99d1db, 0x85c1dc, 0x8caaee, 0xbabbf1
        ),
    },
    Palette {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        dark: false,
        default_accent: "mauve",
        base: Rgb::hex(0xeff1f5),
        mantle: Rgb::hex(0xe6e9ef),
        crust: Rgb::hex(0xdce0e8),
        surface0: Rgb::hex(0xccd0da),
        overlay: Rgb::hex(0x9ca0b0),
        text: Rgb::hex(0x4c4f69),
        subtext: Rgb::hex(0x6c6f85),
        accents: accents_catppuccin!(
            0xdc8a78, 0xdd7878, 0xea76cb, 0x8839ef, 0xd20f39, 0xe64553, 0xfe640b, 0xdf8e1d,
            0x40a02b, 0x179299, 0x04a5e5, 0x209fb5, 0x1e66f5, 0x7287fd
        ),
    },
    Palette {
        id: "amoled",
        name: "AMOLED black",
        dark: true,
        default_accent: "mauve",
        base: Rgb::hex(0x000000),
        mantle: Rgb::hex(0x0a0a0a),
        crust: Rgb::hex(0x000000),
        surface0: Rgb::hex(0x171717),
        overlay: Rgb::hex(0x6b6b6b),
        text: Rgb::hex(0xf2f2f2),
        subtext: Rgb::hex(0xb3b3b3),
        accents: MOCHA_ACCENTS,
    },
    Palette {
        id: "marsa-harbour",
        name: "Marsa Harbour",
        dark: true,
        default_accent: "sand",
        base: Rgb::hex(0x0b1a2a),
        mantle: Rgb::hex(0x08131f),
        crust: Rgb::hex(0x050d15),
        surface0: Rgb::hex(0x12293e),
        overlay: Rgb::hex(0x5f86a3),
        text: Rgb::hex(0xdcebf5),
        subtext: Rgb::hex(0x9fbbd0),
        accents: &[
            ("sand", Rgb::hex(0xe9c79b)),
            ("coral", Rgb::hex(0xff8a73)),
            ("seafoam", Rgb::hex(0x7fd8c4)),
            ("lantern", Rgb::hex(0xffd36b)),
            ("sky", Rgb::hex(0x7cc4f5)),
            ("lilac", Rgb::hex(0xb9a6f2)),
            ("rose", Rgb::hex(0xf59ab5)),
            ("mint", Rgb::hex(0x9be59d)),
        ],
    },
    Palette {
        id: "marsa-dawn",
        name: "Marsa Dawn",
        dark: false,
        default_accent: "terracotta",
        base: Rgb::hex(0xfbf4ea),
        mantle: Rgb::hex(0xf3e9da),
        crust: Rgb::hex(0xeadcc8),
        surface0: Rgb::hex(0xe2d3bd),
        overlay: Rgb::hex(0x8f7d63),
        text: Rgb::hex(0x3a2f26),
        subtext: Rgb::hex(0x6b5b4a),
        accents: &[
            ("terracotta", Rgb::hex(0xc8553d)),
            ("teal", Rgb::hex(0x1f8a8a)),
            ("indigo", Rgb::hex(0x4a5bd0)),
            ("olive", Rgb::hex(0x7a8f2b)),
            ("plum", Rgb::hex(0x9b4fa0)),
            ("gold", Rgb::hex(0xc98a0b)),
            ("rose", Rgb::hex(0xd1517a)),
            ("sky", Rgb::hex(0x2f8fd1)),
        ],
    },
];

pub fn palette(id: &str) -> Result<&'static Palette> {
    PALETTES.iter().find(|p| p.id == id).ok_or_else(|| {
        Error::Theme(format!(
            "unknown theme `{id}` (available: {})",
            PALETTES.iter().map(|p| p.id).collect::<Vec<_>>().join(", ")
        ))
    })
}

pub fn default_accent(theme: &str) -> Result<String> {
    Ok(palette(theme)?.default_accent.to_string())
}

/// Validate a theme and optional accent.
pub fn check(theme: &str, accent: Option<&str>) -> Result<()> {
    let p = palette(theme)?;
    if let Some(a) = accent {
        if !p.accents.iter().any(|(n, _)| *n == a) {
            return Err(Error::Theme(format!(
                "theme `{theme}` has no accent `{a}` (available: {})",
                p.accents
                    .iter()
                    .map(|(n, _)| *n)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Rendering

/// A file to place under `themes/<id>/` on the boot partition.
pub struct ThemeFile {
    pub name: String,
    pub data: Vec<u8>,
}

const FONT: &str = "Unifont Regular 16";
const RADIUS: u32 = 8;

/// Render the theme as `theme.txt` plus the small PNG pieces it references.
pub fn render(theme: &str, accent: &str, title: &str) -> Result<Vec<ThemeFile>> {
    check(theme, Some(accent))?;
    let p = palette(theme)?;
    let acc = p
        .accents
        .iter()
        .find(|(n, _)| *n == accent)
        .map(|(_, c)| *c)
        .expect("checked");
    // Text on the accent bar: whichever of near-black / near-white reads better.
    let dark_ink = Rgb::hex(0x0d0d12);
    let light_ink = Rgb::hex(0xfafafa);
    let sel_text = if acc.luminance() > 0.35 {
        dark_ink
    } else {
        light_ink
    };

    let mut files = Vec::new();
    push_style(&mut files, "select", acc, RADIUS);
    push_style(&mut files, "box", p.mantle, RADIUS + 4);
    push_style(&mut files, "scroll_frame", p.surface0, 3);
    push_style(&mut files, "scroll_thumb", acc, 3);

    let txt = format!(
        "# Generated by marsa. Theme: {name}, accent: {accent}\n\
desktop-color: \"{base}\"\n\
title-text: \"\"\n\
title-color: \"{text}\"\n\
message-font: \"{FONT}\"\n\
message-color: \"{text}\"\n\
message-bg-color: \"{surface}\"\n\
terminal-font: \"{FONT}\"\n\
\n\
+ label {{\n  left = 0\n  top = 7%\n  width = 100%\n  align = \"center\"\n  font = \"{FONT}\"\n  color = \"{acc}\"\n  text = \"{title}\"\n}}\n\
\n\
+ boot_menu {{\n  left = 14%\n  top = 15%\n  width = 72%\n  height = 68%\n  item_font = \"{FONT}\"\n  selected_item_font = \"{FONT}\"\n  item_color = \"{text}\"\n  selected_item_color = \"{sel}\"\n  item_height = 32\n  item_padding = 8\n  item_spacing = 14\n  icon_width = 32\n  icon_height = 32\n  item_icon_space = 14\n  menu_pixmap_style = \"box_*.png\"\n  selected_item_pixmap_style = \"select_*.png\"\n  scrollbar = true\n  scrollbar_width = 14\n  scrollbar_frame = \"scroll_frame_*.png\"\n  scrollbar_thumb = \"scroll_thumb_*.png\"\n}}\n\
\n\
+ label {{\n  id = \"__timeout__\"\n  left = 0\n  top = 86%\n  width = 100%\n  align = \"center\"\n  font = \"{FONT}\"\n  color = \"{sub}\"\n  text = \"Booting in %d seconds\"\n}}\n\
\n\
+ label {{\n  left = 0\n  top = 91%\n  width = 100%\n  align = \"center\"\n  font = \"{FONT}\"\n  color = \"{over}\"\n  text = \"Up/Down select   Enter boot   B internal drive   R reboot   P power off   F firmware\"\n}}\n",
        name = p.name,
        accent = accent,
        base = p.base.to_hex(),
        text = p.text.to_hex(),
        surface = p.surface0.to_hex(),
        acc = acc.to_hex(),
        sel = sel_text.to_hex(),
        sub = p.subtext.to_hex(),
        over = p.overlay.to_hex(),
        title = title,
    );
    files.extend(crate::icons::files(p.text, p.crust));
    files.push(ThemeFile {
        name: "theme.txt".into(),
        data: txt.into_bytes(),
    });
    Ok(files)
}

/// Nine-slice pixmap style `<prefix>_{c,n,ne,e,se,s,sw,w,nw}.png`.
fn push_style(out: &mut Vec<ThemeFile>, prefix: &str, color: Rgb, r: u32) {
    let solid = |w: u32, h: u32| -> Vec<u8> {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            px.extend_from_slice(&[color.0, color.1, color.2, 255]);
        }
        png_rgba(w, h, &px)
    };
    let corner = |flip_x: bool, flip_y: bool| -> Vec<u8> {
        let mut px = Vec::with_capacity((r * r * 4) as usize);
        for y in 0..r {
            for x in 0..r {
                let (cx, cy) = (
                    if flip_x { r - 1 - x } else { x },
                    if flip_y { r - 1 - y } else { y },
                );
                let dx = r as f32 - (cx as f32 + 0.5);
                let dy = r as f32 - (cy as f32 + 0.5);
                let dist = (dx * dx + dy * dy).sqrt();
                let a = if cx >= r || cy >= r {
                    1.0
                } else {
                    (r as f32 - dist + 0.5).clamp(0.0, 1.0)
                };
                px.extend_from_slice(&[color.0, color.1, color.2, (a * 255.0).round() as u8]);
            }
        }
        png_rgba(r, r, &px)
    };
    let mut add = |suffix: &str, data: Vec<u8>| {
        out.push(ThemeFile {
            name: format!("{prefix}_{suffix}.png"),
            data,
        });
    };
    add("c", solid(1, 1));
    add("n", solid(1, r));
    add("s", solid(1, r));
    add("e", solid(r, 1));
    add("w", solid(r, 1));
    add("nw", corner(false, false));
    add("ne", corner(true, false));
    add("sw", corner(false, true));
    add("se", corner(true, true));
}

/// Minimal PNG encoder: 8-bit RGBA, stored (uncompressed) deflate blocks.
/// Tiny images only; keeps the dependency list short.
pub fn png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), (w * h * 4) as usize);
    let mut raw = Vec::with_capacity((h * (w * 4 + 1)) as usize);
    for row in rgba.chunks((w * 4) as usize) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65_535).peekable();
    while let Some(c) = chunks.next() {
        z.push(u8::from(chunks.peek().is_none()));
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut h = crc32fast::Hasher::new();
    h.update(kind);
    h.update(data);
    out.extend_from_slice(&h.finalize().to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &d in data {
        a = (a + d as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_renders_with_every_accent() {
        for p in PALETTES {
            for (acc, _) in p.accents {
                let f = render(p.id, acc, "Marsa").unwrap();
                assert!(f.iter().any(|x| x.name == "theme.txt"));
                // 4 styles x 9 pieces + theme.txt + the icons
                let icons = crate::icons::classes().len() + 5;
                assert_eq!(f.len(), 37 + icons, "{} / {acc}", p.id);
            }
        }
    }

    #[test]
    fn catppuccin_has_all_14_accents_in_every_flavour() {
        for id in [
            "catppuccin-latte",
            "catppuccin-frappe",
            "catppuccin-macchiato",
            "catppuccin-mocha",
        ] {
            assert_eq!(palette(id).unwrap().accents.len(), 14, "{id}");
        }
    }

    #[test]
    fn unknown_names_are_rejected() {
        assert!(render("nope", "mauve", "x").is_err());
        assert!(render("catppuccin-mocha", "sand", "x").is_err());
        assert!(check("marsa-harbour", Some("sand")).is_ok());
    }

    #[test]
    fn png_has_valid_structure() {
        let png = png_rgba(2, 2, &[255; 16]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.ends_with(&[0xae, 0x42, 0x60, 0x82])); // IEND crc
    }

    #[test]
    fn selected_text_contrast() {
        // A light accent on a dark theme gets dark text.
        let f = render("catppuccin-mocha", "yellow", "x").unwrap();
        let t = String::from_utf8(
            f.iter()
                .find(|x| x.name == "theme.txt")
                .unwrap()
                .data
                .clone(),
        )
        .unwrap();
        assert!(t.contains("selected_item_color = \"#0d0d12\""));
        let f = render("catppuccin-latte", "mauve", "x").unwrap();
        let t = String::from_utf8(
            f.iter()
                .find(|x| x.name == "theme.txt")
                .unwrap()
                .data
                .clone(),
        )
        .unwrap();
        assert!(t.contains("selected_item_color = \"#fafafa\""));
    }
}
