use crate::cli::Language;
use anyhow::{Result, bail};
use std::path::PathBuf;

pub fn clipboard_files() -> Result<Vec<PathBuf>> {
    bail!("Clipboard file integration is only available on Windows")
}

pub fn install_menu(_classic: bool, _language: Option<Language>) -> Result<()> {
    bail!("Explorer context menus are only available on Windows")
}

pub fn uninstall_menu() -> Result<()> {
    bail!("Explorer context menus are only available on Windows")
}
