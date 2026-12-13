// SPDX-License-Identifier: GPL-3.0-or-later
//! Error type shared by all of marsa-core.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not an ISO 9660 image: {0}")]
    NotIso(String),
    #[error("ISO parse error: {0}")]
    Iso(String),
    #[error("profile error: {0}")]
    Profile(String),
    #[error("settings error: {0}")]
    Settings(String),
    #[error("theme error: {0}")]
    Theme(String),
    #[error("disk layout error: {0}")]
    Layout(String),
    #[error("boot assets error: {0}")]
    Assets(String),
    #[error("required tool `{0}` was not found: {1}")]
    MissingTool(String, String),
    #[error("`{tool}` failed ({status}): {stderr}")]
    Tool {
        tool: String,
        status: String,
        stderr: String,
    },
    #[error("refusing to continue: {0}")]
    Refused(String),
}

pub type Result<T> = std::result::Result<T, Error>;
