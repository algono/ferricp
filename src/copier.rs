use anyhow::{Context, Result, bail};
use indicatif::{ProgressBar, ProgressStyle};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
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
    probe(path).is_ok()
}

/// Checks that `path` is an accessible directory; the error says why it is not.
fn probe(path: &Path) -> std::result::Result<(), String> {
    let path = path.to_owned();
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(fs::metadata(path).map(|metadata| metadata.is_dir()));
    });
    match receiver.recv_timeout(PROBE_TIMEOUT) {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err("not a directory".to_owned()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("no response within {PROBE_TIMEOUT:?}")),
    }
}

#[cfg(windows)]
fn overwrite_in_place(temp: &Path, destination: &Path) -> Result<()> {
    let mut input =
        fs::File::open(temp).with_context(|| format!("Could not open {}", temp.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(destination)
        .with_context(|| format!("Could not open {} for writing", destination.display()))?;
    std::io::copy(&mut input, &mut output)
        .with_context(|| format!("Could not overwrite {}", destination.display()))?;
    output
        .sync_all()
        .with_context(|| format!("Could not flush {}", destination.display()))?;
    drop(input);
    fs::remove_file(temp)
        .with_context(|| format!("Could not remove temporary file {}", temp.display()))
}

pub fn replace_file(temp: &Path, destination: &Path, debug: bool) -> Result<()> {
    #[cfg(not(windows))]
    let _ = debug;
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
        // OneDrive-synced folders can intermittently report ERROR_PATH_NOT_FOUND.
        const ERROR_PATH_NOT_FOUND: i32 = 3;
        const RETRY_DELAYS_MS: [u64; 2] = [150, 400];
        let restore_attributes = |error: &dyn std::fmt::Display| -> Result<()> {
            // The UTF-16 destination is null-terminated and remains alive for the call.
            if let Some(attributes) = attributes
                && unsafe { SetFileAttributesW(to.as_ptr(), attributes) } == 0
            {
                let restore_error = std::io::Error::last_os_error();
                bail!(
                    "{error}; could not restore attributes of {}: {restore_error}",
                    destination.display()
                );
            }
            Ok(())
        };
        let mut attempt = 0;
        let error = loop {
            if debug {
                eprintln!(
                    "[debug replace] before MoveFileExW (attempt {}): temp={} dest={} temp_exists={} dest_exists={} attrs={:?}",
                    attempt + 1,
                    temp.display(),
                    destination.display(),
                    temp.exists(),
                    destination.exists(),
                    fs::symlink_metadata(destination)
                        .map(|m| m.file_attributes())
                        .ok()
                );
            }
            // The UTF-16 paths are null-terminated and remain alive for the call.
            if unsafe {
                MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            } != 0
            {
                return Ok(());
            }
            let error = std::io::Error::last_os_error();
            if debug {
                eprintln!(
                    "[debug replace] MoveFileExW failed: raw_os_error={:?} temp={} dest={} temp_exists={} dest_exists_after={}",
                    error.raw_os_error(),
                    temp.display(),
                    destination.display(),
                    temp.exists(),
                    destination.exists()
                );
            }
            if error.raw_os_error() == Some(ERROR_PATH_NOT_FOUND)
                && let Some(delay) = RETRY_DELAYS_MS.get(attempt)
            {
                std::thread::sleep(Duration::from_millis(*delay));
                attempt += 1;
                continue;
            }
            break error;
        };
        if error.raw_os_error() == Some(ERROR_PATH_NOT_FOUND) && temp.exists() {
            if debug {
                eprintln!("[debug replace] falling back to in-place overwrite");
            }
            return match overwrite_in_place(temp, destination) {
                Ok(()) => restore_attributes(&"replaced in place"),
                Err(fallback) => {
                    let message = format!(
                        "Could not replace {}: {error}; fallback failed: {fallback:#}",
                        destination.display()
                    );
                    restore_attributes(&message)?;
                    bail!(message)
                }
            };
        }
        let message = format!("Could not replace {}: {error}", destination.display());
        restore_attributes(&message)?;
        Err(error).with_context(|| format!("Could not replace {}", destination.display()))
    }
    #[cfg(not(windows))]
    {
        fs::rename(temp, destination)
            .with_context(|| format!("Could not replace {}", destination.display()))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CopyOutcome {
    Copied,
    SameFile,
    Offline,
}

const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
const BUFFER_SIZE: usize = 128 * 1024;
const PROGRESS_MIN_BYTES: u64 = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Debug, PartialEq, Eq)]
enum ProgressMode {
    Terminal,
    Fallback,
    Disabled,
}

fn progress_decision(
    is_terminal: bool,
    total: u64,
    force: Option<&OsStr>,
) -> (ProgressMode, &'static str) {
    if total <= PROGRESS_MIN_BYTES {
        (ProgressMode::Disabled, "file <= 1 MiB")
    } else if is_terminal {
        (ProgressMode::Terminal, "TTY detected")
    } else if force == Some(OsStr::new("1")) {
        (
            ProgressMode::Fallback,
            "forced via FERRICP_FORCE_PROGRESS=1",
        )
    } else if force.is_none() {
        (
            ProgressMode::Disabled,
            "FERRICP_FORCE_PROGRESS unset and stderr is not a TTY",
        )
    } else {
        (
            ProgressMode::Disabled,
            "FERRICP_FORCE_PROGRESS is not 1 and stderr is not a TTY",
        )
    }
}

fn progress_diagnostic(is_terminal: bool, total: u64, force: Option<&OsStr>) -> String {
    let (mode, reason) = progress_decision(is_terminal, total, force);
    let value = force.map_or_else(|| "<unset>".to_owned(), |value| format!("{value:?}"));
    format!(
        "[debug progress] FERRICP_FORCE_PROGRESS={value}, stderr_terminal={is_terminal}, size={total} bytes, threshold={PROGRESS_MIN_BYTES} bytes (1 MiB), {}: {reason}",
        if mode == ProgressMode::Disabled {
            "disabled"
        } else {
            "enabled"
        }
    )
}

struct FallbackProgress<W: Write> {
    output: W,
    filename: String,
    total: u64,
    copied: u64,
    started: Instant,
    last_draw: Option<Instant>,
    error: Option<io::Error>,
}

impl<W: Write> FallbackProgress<W> {
    fn new(output: W, filename: &OsStr, total: u64) -> Self {
        Self {
            output,
            filename: filename.to_string_lossy().into_owned(),
            total,
            copied: 0,
            started: Instant::now(),
            last_draw: None,
            error: None,
        }
    }

    fn advance(&mut self, bytes: u64) {
        self.copied = self.copied.saturating_add(bytes);
        let now = Instant::now();
        if self.error.is_some()
            || self
                .last_draw
                .is_some_and(|last| now.duration_since(last) < PROGRESS_INTERVAL)
        {
            return;
        }
        self.last_draw = Some(now);
        let filled =
            ((u128::from(self.copied.min(self.total)) * 25) / u128::from(self.total)) as usize;
        let percent = (u128::from(self.copied.min(self.total)) * 100) / u128::from(self.total);
        let mib = 1024.0 * 1024.0;
        let rate =
            self.copied as f64 / mib / now.duration_since(self.started).as_secs_f64().max(0.001);
        let result = write!(
            self.output,
            "\r\x1b[2K{} [{}{}] {}% ({:.2}/{:.2} MiB) {:.2} MiB/s",
            self.filename,
            "=".repeat(filled),
            "-".repeat(25 - filled),
            percent,
            self.copied as f64 / mib,
            self.total as f64 / mib,
            rate,
        );
        let flush = self.output.flush();
        self.error = result.and(flush).err();
    }

    fn finish(mut self) -> Option<io::Error> {
        let result = self.output.write_all(b"\r\x1b[2K");
        let flush = self.output.flush();
        self.error.or_else(|| result.and(flush).err())
    }
}

fn copy_chunks(
    input: &mut impl Read,
    output: &mut impl Write,
    progress: &ProgressBar,
    mut fallback: Option<&mut FallbackProgress<impl Write>>,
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
        if let Some(fallback) = &mut fallback {
            fallback.advance(read as u64);
        }
    }
}

pub fn copy(source: &Path, target: &Path, debug: bool) -> Result<CopyOutcome> {
    if let Err(reason) = probe(target) {
        if debug {
            eprintln!(
                "[debug copy] destination unavailable: {}: {reason}",
                target.display()
            );
        }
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
    if debug {
        eprintln!(
            "[debug copy] source={} temp={} destination={}",
            source.display(),
            temp.display(),
            destination.display()
        );
    }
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
        let stderr = std::io::stderr();
        let is_terminal = stderr.is_terminal();
        let force_progress = std::env::var_os("FERRICP_FORCE_PROGRESS");
        let (mode, _) = progress_decision(is_terminal, total, force_progress.as_deref());
        if debug {
            eprintln!(
                "{}",
                progress_diagnostic(is_terminal, total, force_progress.as_deref())
            );
        }
        let progress = if mode == ProgressMode::Terminal {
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
        let mut fallback = (mode == ProgressMode::Fallback)
            .then(|| FallbackProgress::new(stderr.lock(), filename, total));
        let copied = copy_chunks(&mut input, &mut output, &progress, fallback.as_mut());
        progress.finish_and_clear();
        if let Some(error) = fallback.and_then(FallbackProgress::finish) {
            println!("Warning: Could not write progress to stderr: {error}");
        }
        copied.with_context(|| format!("Could not copy {}", source.display()))?;
        output.sync_all()?;
        drop(output);
        replace_file(&temp, &destination, debug)?;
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
    fn fallback_requires_explicit_opt_in_and_non_terminal_large_file() {
        let large = PROGRESS_MIN_BYTES + 1;
        assert_eq!(
            progress_decision(false, large, Some(OsStr::new("1"))).0,
            ProgressMode::Fallback
        );
        assert_eq!(
            progress_decision(true, large, Some(OsStr::new("1"))).0,
            ProgressMode::Terminal
        );
        assert_eq!(
            progress_decision(false, PROGRESS_MIN_BYTES, Some(OsStr::new("1"))).0,
            ProgressMode::Disabled
        );
        for value in [
            None,
            Some(OsStr::new("")),
            Some(OsStr::new("true")),
            Some(OsStr::new("01")),
            Some(OsStr::new(" 1")),
            Some(OsStr::new("1 ")),
        ] {
            assert_eq!(
                progress_decision(false, large, value).0,
                ProgressMode::Disabled
            );
        }
    }

    #[test]
    fn progress_diagnostics_report_inputs_and_reasons() {
        let large = PROGRESS_MIN_BYTES + 1;
        for (tty, size, force, expected) in [
            (false, large, None, "disabled: FERRICP_FORCE_PROGRESS unset"),
            (
                false,
                large,
                Some("true"),
                "disabled: FERRICP_FORCE_PROGRESS is not 1",
            ),
            (
                false,
                large,
                Some("1"),
                "enabled: forced via FERRICP_FORCE_PROGRESS=1",
            ),
            (true, large, None, "enabled: TTY detected"),
            (
                true,
                PROGRESS_MIN_BYTES,
                Some("1"),
                "disabled: file <= 1 MiB",
            ),
        ] {
            let diagnostic = progress_diagnostic(tty, size, force.map(OsStr::new));
            assert!(diagnostic.contains(expected), "{diagnostic}");
            assert!(diagnostic.contains(&format!("stderr_terminal={tty}")));
            assert!(diagnostic.contains(&format!("size={size} bytes, threshold=1048576 bytes")));
            assert!(diagnostic.contains(&format!(
                "FERRICP_FORCE_PROGRESS={}",
                force.map_or("<unset>".to_owned(), |v| format!("{v:?}"))
            )));
        }
    }

    #[test]
    fn progress_copy_worker() {
        let Some(dir) = std::env::var_os("FERRICP_TEST_PROGRESS_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let debug = std::env::var_os("FERRICP_TEST_PROGRESS_DEBUG").is_some();
        assert_eq!(
            copy(&dir.join("source.zip"), &dir.join("target"), debug).unwrap(),
            CopyOutcome::Copied
        );
    }

    #[test]
    fn debug_progress_is_visible_only_when_requested() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-progress-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("target")).unwrap();
        let source = fs::File::create(dir.join("source.zip")).unwrap();
        for (size, force, debug, expected) in [
            (
                PROGRESS_MIN_BYTES + 1,
                None,
                true,
                "disabled: FERRICP_FORCE_PROGRESS unset",
            ),
            (
                PROGRESS_MIN_BYTES + 1,
                Some(" 1"),
                true,
                "disabled: FERRICP_FORCE_PROGRESS is not 1",
            ),
            (
                PROGRESS_MIN_BYTES + 1,
                Some("1"),
                true,
                "enabled: forced via FERRICP_FORCE_PROGRESS=1",
            ),
            (
                PROGRESS_MIN_BYTES,
                Some("1"),
                true,
                "disabled: file <= 1 MiB",
            ),
            (PROGRESS_MIN_BYTES + 1, None, false, ""),
        ] {
            source.set_len(size).unwrap();
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "copier::tests::progress_copy_worker",
                    "--nocapture",
                ])
                .env("FERRICP_TEST_PROGRESS_DIR", &dir)
                .env_remove("FERRICP_FORCE_PROGRESS")
                .env_remove("FERRICP_TEST_PROGRESS_DEBUG");
            if let Some(force) = force {
                command.env("FERRICP_FORCE_PROGRESS", force);
            }
            if debug {
                command.env("FERRICP_TEST_PROGRESS_DEBUG", "1");
            }
            let output = command.output().unwrap();
            assert!(output.status.success());
            let stderr = String::from_utf8(output.stderr).unwrap();
            if debug {
                assert!(stderr.contains(expected), "{stderr:?}");
            } else {
                assert!(stderr.is_empty(), "{stderr:?}");
            }
        }
        drop(source);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fallback_clamps_bar_and_clears_after_copy_error() {
        struct FailingReader(bool);
        impl Read for FailingReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    return Err(io::Error::other("read failed"));
                }
                self.0 = true;
                buf.fill(0);
                Ok(buf.len())
            }
        }

        let mut rendered = Vec::new();
        let mut fallback = FallbackProgress::new(&mut rendered, OsStr::new("archive.zip"), 1);
        let result = copy_chunks(
            &mut FailingReader(false),
            &mut Vec::new(),
            &ProgressBar::hidden(),
            Some(&mut fallback),
        );
        assert_eq!(result.unwrap_err().to_string(), "read failed");
        assert!(fallback.finish().is_none());
        let rendered = String::from_utf8(rendered).unwrap();
        assert!(rendered.starts_with("\r\x1b[2Karchive.zip [=========================] 100%"));
        assert!(rendered.contains("MiB/s"));
        assert!(rendered.ends_with("\r\x1b[2K"));
    }

    #[test]
    fn fallback_throttles_and_flushes_draw_and_clear() {
        #[derive(Default)]
        struct Output {
            bytes: Vec<u8>,
            flushes: usize,
        }
        impl Write for Output {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.bytes.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }

        let mut output = Output::default();
        let mut fallback = FallbackProgress::new(&mut output, OsStr::new("file"), 100);
        fallback.advance(25);
        fallback.advance(25);
        assert!(fallback.finish().is_none());
        assert_eq!(output.flushes, 2);
        let rendered = String::from_utf8(output.bytes).unwrap();
        assert!(rendered.contains("[======-------------------] 25%"));
        assert!(rendered.ends_with("\r\x1b[2K"));
    }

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

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferricp-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replace_file_replaces_existing_destination() {
        let dir = temp_dir("replace-ok");
        let (temp, destination) = (dir.join("b.tmp"), dir.join("b.zip"));
        fs::write(&temp, b"new").unwrap();
        fs::write(&destination, b"old").unwrap();
        replace_file(&temp, &destination, false).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"new");
        assert!(!temp.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn overwrite_in_place_replaces_content_and_removes_temp() {
        let dir = temp_dir("overwrite");
        let (temp, destination) = (dir.join("a.tmp"), dir.join("a.zip"));
        fs::write(&temp, b"new").unwrap();
        fs::write(&destination, b"old content").unwrap();
        overwrite_in_place(&temp, &destination).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"new");
        assert!(!temp.exists());
        fs::remove_dir_all(dir).unwrap();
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
        assert!(replace_file(&dir.join("missing.tmp"), &destination, false).is_err());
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
