use anyhow::{Context, Result, bail};
use indicatif::{ProgressBar, ProgressStyle};
use std::{
    fs::{self, OpenOptions},
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

pub fn paths_equal(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (std::path::absolute(a), std::path::absolute(b)) else {
        return false;
    };
    #[cfg(windows)]
    {
        match (a.to_str(), b.to_str()) {
            (Some(a), Some(b)) => {
                a.replace('/', "\\").to_lowercase() == b.replace('/', "\\").to_lowercase()
            }
            _ => a == b,
        }
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

pub fn reachable(path: &Path) -> bool {
    let path = path.to_owned();
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()));
    });
    receiver
        .recv_timeout(Duration::from_millis(1500))
        .unwrap_or(false)
}

pub fn replace_file(temp: &Path, destination: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::{
            iter,
            os::windows::{ffi::OsStrExt, fs::MetadataExt},
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_READONLY, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            MoveFileExW, SetFileAttributesW,
        };
        let from: Vec<u16> = temp
            .as_os_str()
            .encode_wide()
            .chain(iter::once(0))
            .collect();
        let to: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(iter::once(0))
            .collect();
        let attributes = match fs::metadata(destination) {
            Ok(metadata) if metadata.permissions().readonly() => Some(metadata.file_attributes()),
            Ok(_) => None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not inspect {}", destination.display()));
            }
        };
        if let Some(attributes) = attributes {
            // The UTF-16 destination is null-terminated and remains alive for the call.
            if unsafe { SetFileAttributesW(to.as_ptr(), attributes & !FILE_ATTRIBUTE_READONLY) }
                == 0
            {
                return Err(std::io::Error::last_os_error()).with_context(|| {
                    format!(
                        "Could not clear read-only attribute on {}",
                        destination.display()
                    )
                });
            }
        }
        // The UTF-16 paths are null-terminated and remain alive for the call.
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            let error = std::io::Error::last_os_error();
            if let Some(attributes) = attributes
                && unsafe { SetFileAttributesW(to.as_ptr(), attributes) } == 0
            {
                let restore_error = std::io::Error::last_os_error();
                bail!(
                    "Could not replace {}: {error}; could not restore its attributes: {restore_error}",
                    destination.display()
                );
            }
            return Err(error)
                .with_context(|| format!("Could not replace {}", destination.display()));
        }
    }
    #[cfg(not(windows))]
    fs::rename(temp, destination)
        .with_context(|| format!("Could not replace {}", destination.display()))?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum CopyOutcome {
    Copied,
    SameFile,
    Offline,
}

const BUFFER_SIZE: usize = 128 * 1024;
const PROGRESS_MIN_BYTES: u64 = 1024 * 1024;

fn copy_chunks(
    input: &mut impl Read,
    output: &mut impl Write,
    progress: &ProgressBar,
) -> std::io::Result<()> {
    let mut buffer = vec![0u8; BUFFER_SIZE];
    loop {
        let read = match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        output.write_all(&buffer[..read])?;
        progress.inc(read as u64);
    }
}

pub fn copy(source: &Path, target: &Path) -> Result<CopyOutcome> {
    if !reachable(target) {
        eprintln!("\x1b[33m[OFFLINE / SKIPPED]\x1b[0m {}", target.display());
        return Ok(CopyOutcome::Offline);
    }
    let filename = source.file_name().context("Source has no file name")?;
    let destination = std::path::absolute(target.join(filename))?;
    if paths_equal(source, &destination) {
        println!("[SAME FILE / SKIPPED] {}", destination.display());
        return Ok(CopyOutcome::SameFile);
    }
    if !source.is_file() {
        bail!("Source is not a regular file: {}", source.display());
    }
    let mut temp_name = filename.to_os_string();
    temp_name.push(format!(".{}.ferricp.tmp", std::process::id()));
    let temp: PathBuf = target.join(temp_name);
    let mut input =
        fs::File::open(source).with_context(|| format!("Could not open {}", source.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .with_context(|| format!("Could not create temporary file {}", temp.display()))?;
    let result = (|| -> Result<()> {
        let total = input
            .metadata()
            .with_context(|| format!("Could not inspect {}", source.display()))?
            .len();
        let progress = if std::io::stderr().is_terminal() && total > PROGRESS_MIN_BYTES {
            ProgressBar::new(total)
        } else {
            ProgressBar::hidden()
        };
        progress.set_style(
            ProgressStyle::with_template(
                "{msg} [{bar:25.cyan/blue}] {percent}% ({bytes}/{total_bytes}) {bytes_per_sec} ETA {eta}",
            )
            .expect("valid progress template")
            .progress_chars("=>-"),
        );
        progress.set_message(destination.display().to_string());
        let copied = copy_chunks(&mut input, &mut output, &progress);
        progress.finish_and_clear();
        copied.with_context(|| format!("Could not copy {}", source.display()))?;
        output.sync_all()?;
        drop(output);
        replace_file(&temp, &destination)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) = fs::remove_file(&temp)
    {
        eprintln!(
            "Could not remove temporary file {}: {error}",
            temp.display()
        );
    }
    if result.is_ok() {
        println!("[COPIED] {}", destination.display());
    }
    result.map(|()| CopyOutcome::Copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_comparison_respects_platform_case() {
        assert!(paths_equal(
            Path::new("."),
            &std::env::current_dir().unwrap()
        ));
        #[cfg(windows)]
        assert!(paths_equal(
            Path::new("C:\\Backups"),
            Path::new("c:\\backups")
        ));
        #[cfg(not(windows))]
        assert!(!paths_equal(Path::new("/Backups"), Path::new("/backups")));
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_preserves_readonly_destination() {
        use std::os::windows::ffi::OsStrExt;
        use std::time::{SystemTime, UNIX_EPOCH};
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, SetFileAttributesW};
        let dir = std::env::temp_dir().join(format!(
            "ferricp-replace-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let destination = dir.join("archive.zip");
        fs::write(&destination, b"original").unwrap();
        let mut permissions = fs::metadata(&destination).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&destination, permissions).unwrap();
        assert!(replace_file(&dir.join("missing.tmp"), &destination).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        assert!(fs::metadata(&destination).unwrap().permissions().readonly());
        let path: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        assert_ne!(
            unsafe { SetFileAttributesW(path.as_ptr(), FILE_ATTRIBUTE_NORMAL) },
            0
        );
        fs::remove_file(destination).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
