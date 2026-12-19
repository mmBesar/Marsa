// SPDX-License-Identifier: GPL-3.0-or-later
//! User-facing settings. Everything that can reasonably go more than one way
//! is an option here, with a sensible default.

use serde::{Deserialize, Serialize};

use crate::{theme, Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    /// Use the ISO's own loopback.cfg when the profile prefers it, else the profile.
    #[default]
    Auto,
    /// Always use the profile's kernel and parameters.
    Profile,
    /// Only ever hand over to the ISO's own loopback.cfg.
    Native,
}

impl Strategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Auto => "auto",
            Strategy::Profile => "profile",
            Strategy::Native => "native",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MenuSettings {
    /// Heading shown above the menu.
    pub title: String,
    /// Theme id, see `marsa themes`.
    pub theme: String,
    /// Accent colour name for the theme (empty = the theme's default).
    pub accent: String,
    /// Seconds before the default entry boots; -1 waits forever, 0 boots at once.
    pub timeout: i32,
    /// ISO path (as on the stick, e.g. `/isos/foo.iso`) to boot by default.
    pub default_iso: String,
    /// Use the serial console instead of the graphical menu (headless boards, VMs).
    pub serial: bool,
    pub serial_speed: u32,
    /// GRUB graphics mode, e.g. `auto` or `1920x1080,auto`.
    pub gfxmode: String,
    /// Show the folder in front of the ISO name.
    pub show_paths: bool,
    /// Order of the ISOs in the menu: `name` (A to Z by path) or `scan` (as found).
    pub sort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ScanSettings {
    /// Folders to look for ISOs in. `/` scans the whole data partition.
    pub dirs: Vec<String>,
    /// How many folder levels below each of `dirs` to descend.
    pub depth: u8,
    /// Label of the data partition holding the ISOs.
    pub data_label: String,
    /// Names of files or folders to skip at any depth.
    pub skip: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BootSettings {
    /// Extra kernel parameters added to every profile-based boot.
    pub extra_params: String,
    pub strategy: Strategy,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    pub menu: MenuSettings,
    pub scan: ScanSettings,
    pub boot: BootSettings,
}

impl Default for MenuSettings {
    fn default() -> Self {
        Self {
            title: "Marsa".into(),
            theme: "catppuccin-mocha".into(),
            accent: String::new(),
            timeout: -1,
            default_iso: String::new(),
            serial: false,
            serial_speed: 115_200,
            gfxmode: "auto".into(),
            show_paths: true,
            sort: "name".into(),
        }
    }
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self {
            dirs: vec!["/".into()],
            depth: 3,
            data_label: "MARSA".into(),
            skip: vec![
                "marsa".into(),
                "lost+found".into(),
                "System Volume Information".into(),
                "$RECYCLE.BIN".into(),
            ],
        }
    }
}

impl Default for BootSettings {
    fn default() -> Self {
        Self {
            extra_params: String::new(),
            strategy: Strategy::Auto,
        }
    }
}

fn plain(s: &str) -> bool {
    !s.chars().any(|c| {
        matches!(
            c,
            '"' | '\\' | '`' | '$' | '\n' | '\r' | '\0' | ';' | '\'' | '{' | '}'
        )
    })
}

impl Settings {
    pub fn from_toml(src: &str) -> Result<Self> {
        let s: Settings = toml::from_str(src).map_err(|e| Error::Settings(e.to_string()))?;
        s.validate()?;
        Ok(s)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("settings always serialise")
    }

    /// The effective accent: the chosen one, or the theme's default.
    pub fn accent(&self) -> Result<String> {
        if self.menu.accent.is_empty() {
            theme::default_accent(&self.menu.theme)
        } else {
            Ok(self.menu.accent.clone())
        }
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::Settings(m));
        let m = &self.menu;
        if !plain(&m.title) || m.title.len() > 60 {
            return bad("menu.title is too long or contains forbidden characters".into());
        }
        if m.sort != "name" && m.sort != "scan" {
            return bad("menu.sort must be \"name\" or \"scan\"".into());
        }
        theme::check(
            &m.theme,
            if m.accent.is_empty() {
                None
            } else {
                Some(&m.accent)
            },
        )?;
        if !(-1..=3600).contains(&m.timeout) {
            return bad("menu.timeout must be between -1 and 3600".into());
        }
        if !m.default_iso.is_empty() && (!m.default_iso.starts_with('/') || !plain(&m.default_iso))
        {
            return bad("menu.default_iso must be an absolute path such as /isos/foo.iso".into());
        }
        if ![
            9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600,
        ]
        .contains(&m.serial_speed)
        {
            return bad("menu.serial_speed must be a standard baud rate".into());
        }
        if m.gfxmode.is_empty()
            || !m
                .gfxmode
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == 'x' || c == ',')
        {
            return bad("menu.gfxmode may only contain letters, digits, `x` and `,`".into());
        }
        let s = &self.scan;
        if s.data_label.is_empty()
            || s.data_label.len() > 11
            || !s
                .data_label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return bad(
                "scan.data_label must be 1-11 characters of letters, digits, `_` or `-`".into(),
            );
        }
        if s.dirs.is_empty() {
            return bad("scan.dirs must list at least one folder".into());
        }
        for d in &s.dirs {
            if !d.starts_with('/') || !plain(d) || d.contains("..") || d.contains(' ') {
                return bad(format!("scan.dirs entry `{d}` must be an absolute folder without spaces, such as /isos"));
            }
        }
        if s.depth > 8 {
            return bad("scan.depth must be 0-8".into());
        }
        for n in &s.skip {
            if n.is_empty() || n.contains('/') || !plain(n) && n != "$RECYCLE.BIN" {
                return bad(format!(
                    "scan.skip entry `{n}` must be a plain file or folder name"
                ));
            }
        }
        let b = &self.boot;
        if b.extra_params.chars().any(|c| {
            matches!(
                c,
                '"' | '\\'
                    | '`'
                    | '$'
                    | '\n'
                    | '\r'
                    | '\0'
                    | ';'
                    | '|'
                    | '&'
                    | '<'
                    | '>'
                    | '\''
                    | '{'
                    | '}'
                    | '('
                    | ')'
            )
        }) {
            return bad("boot.extra_params contains a character that is not allowed".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_round_trip() {
        let s = Settings::default();
        s.validate().unwrap();
        let again = Settings::from_toml(&s.to_toml()).unwrap();
        assert_eq!(again.menu.theme, "catppuccin-mocha");
        assert_eq!(again.scan.data_label, "MARSA");
    }

    #[test]
    fn partial_files_use_defaults() {
        let s = Settings::from_toml("[menu]\ntimeout = 3\n").unwrap();
        assert_eq!(s.menu.timeout, 3);
        assert_eq!(s.scan.depth, 3);
    }

    #[test]
    fn rejects_bad_values() {
        assert!(Settings::from_toml("[menu]\ntheme = \"nope\"").is_err());
        assert!(Settings::from_toml("[menu]\naccent = \"nope\"").is_err());
        assert!(Settings::from_toml("[scan]\ndata_label = \"has space\"").is_err());
        assert!(Settings::from_toml("[boot]\nextra_params = \"a;b\"").is_err());
        assert!(Settings::from_toml("[bogus]\nx = 1").is_err());
        assert!(Settings::from_toml("[menu]\ntitle = \"a\\\"b\"").is_err());
    }
}
