// SPDX-License-Identifier: GPL-3.0-or-later
//! Marsa core library.
//!
//! * [`iso9660`] looks inside ISO images without mounting them.
//! * [`profile`] knows how to recognise and boot Linux distributions.
//! * [`settings`] holds every user option; [`theme`] renders boot menu themes.
//! * [`grubgen`] turns settings and profiles into GRUB scripts.
//! * [`partition`], [`bios`], [`assets`] and [`install`] write a bootable disk
//!   or disk image.

pub mod assets;
pub mod bios;
pub mod blockio;
pub mod capacity;
pub mod diag;
pub mod error;
pub mod ext4;
pub mod fat;
pub mod grubgen;
pub mod icons;
pub mod install;
pub mod iso9660;
pub mod partition;
pub mod profile;
pub mod secureboot;
pub mod settings;
pub mod theme;
pub mod tools;

pub use error::{Error, Result};
