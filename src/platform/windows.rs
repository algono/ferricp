use crate::cli::Language;
use anyhow::{Context, Result};
use regex::Regex;
use std::path::PathBuf;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const PASTE: &str = r"Software\Classes\Directory\Background\shell\ferricp_paste";
const SEND: &str = r"Software\Classes\*\shell\ferricp_send";
const CLASSIC: &str = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";

pub fn clipboard_files() -> Result<Vec<PathBuf>> {
    if !clipboard_win::is_format_avail(clipboard_win::formats::CF_HDROP) {
        return Ok(Vec::new());
    }
    clipboard_win::get_clipboard(clipboard_win::formats::FileList)
        .map_err(|error| anyhow::anyhow!("Could not read files from the clipboard: {error}"))
}

fn stable_exe(path: &str) -> String {
    let pattern =
        Regex::new(r"(?i)(\\scoop\\apps\\ferricp\\)([^\\]+)(\\)").expect("valid Scoop regex");
    pattern
        .replace(path, |captures: &regex::Captures<'_>| {
            format!("{}current{}", &captures[1], &captures[3])
        })
        .into_owned()
}

pub fn install_menu(classic: bool, language: Option<Language>) -> Result<()> {
    let spanish = match language {
        Some(Language::Es) => true,
        Some(Language::En) => false,
        None => sys_locale::get_locale()
            .is_some_and(|locale| locale.to_ascii_lowercase().starts_with("es")),
    };
    let exe = std::env::current_exe().context("Could not resolve the executable path")?;
    let exe = stable_exe(
        exe.to_str()
            .context("Executable path is not valid Unicode")?,
    );
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let paste_label = if spanish {
        "&Pegar y recordar (ferricp)"
    } else {
        "&Paste and remember (ferricp)"
    };
    let send_label = if spanish {
        "&Distribuir a destinos recordados (ferricp)"
    } else {
        "&Distribute to remembered targets (ferricp)"
    };
    for (path, label, command) in [
        (
            PASTE,
            paste_label,
            format!("\"{exe}\" paste-remember --pause-on-exit \"%V.\""),
        ),
        (
            SEND,
            send_label,
            format!("\"{exe}\" send --pause-on-exit \"%1\""),
        ),
    ] {
        let (key, _) = root
            .create_subkey(path)
            .with_context(|| format!("Could not create registry key {path}"))?;
        key.set_value("", &label)?;
        let (command_key, _) = key.create_subkey("command")?;
        command_key.set_value("", &command)?;
    }
    if classic {
        let (key, _) = root.create_subkey(format!(r"{CLASSIC}\InprocServer32"))?;
        key.set_value("", &"")?;
        println!("Restart explorer.exe for the classic Windows 11 menu to take effect.");
    }
    println!("Explorer menu entries installed for the current user.");
    Ok(())
}

pub fn uninstall_menu() -> Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    for path in [PASTE, SEND, CLASSIC] {
        if let Err(error) = root.delete_subkey_all(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error).with_context(|| format!("Could not remove registry key {path}"));
        }
    }
    println!(
        "Explorer menu entries removed. Restart explorer.exe if the classic menu was enabled."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoop_path_uses_current_without_changing_other_paths() {
        assert_eq!(
            stable_exe(r"C:\Users\alice\scoop\apps\ferricp\1.2.3\ferricp.exe"),
            r"C:\Users\alice\scoop\apps\ferricp\current\ferricp.exe"
        );
        assert_eq!(stable_exe(r"C:\tools\ferricp.exe"), r"C:\tools\ferricp.exe");
        assert_eq!(
            stable_exe(r"C:\SCOOP\APPS\FERRICP\current\fcp.exe"),
            r"C:\SCOOP\APPS\FERRICP\current\fcp.exe"
        );
    }
}
