use anyhow::{Context, Result, bail};
use std::{fs, path::Path};

#[derive(Debug, PartialEq)]
enum Target<'a> {
    File(&'a Path),
    Directory(&'a Path),
}

fn target(path: &Path) -> Result<Target<'_>> {
    match fs::metadata(path) {
        Ok(_) => return Ok(Target::File(path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("Could not access {}", path.display()));
        }
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .with_context(|| format!("No parent directory for {}", path.display()))?;
    let metadata = fs::metadata(parent)
        .with_context(|| format!("Could not access parent directory {}", parent.display()))?;
    if !metadata.is_dir() {
        bail!("Parent is not a directory: {}", parent.display());
    }
    Ok(Target::Directory(parent))
}

pub fn open(path: &Path, label: &str) -> Result<()> {
    let target = target(path)?;
    let mut command = command(&target, label)?;
    let program = command.get_program().to_string_lossy().into_owned();
    command
        .spawn()
        .with_context(|| format!("Could not launch {program} to open {}", path.display()))?;
    Ok(())
}

#[cfg(windows)]
fn command(target: &Target<'_>, _label: &str) -> Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("explorer.exe");
    match target {
        Target::File(path) => {
            command.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        Target::Directory(path) => {
            command.arg(path);
        }
    }
    Ok(command)
}

#[cfg(target_os = "macos")]
fn command(target: &Target<'_>, _label: &str) -> Result<std::process::Command> {
    let mut command = std::process::Command::new("open");
    match target {
        Target::File(path) => {
            command.arg("-R").arg(path);
        }
        Target::Directory(path) => {
            command.arg(path);
        }
    }
    Ok(command)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn command(target: &Target<'_>, _label: &str) -> Result<std::process::Command> {
    use std::process::Stdio;
    let mut command = std::process::Command::new("xdg-open");
    let parent = match target {
        Target::File(path) => path
            .parent()
            .with_context(|| format!("No parent directory for {}", path.display()))?,
        Target::Directory(path) => path,
    };
    command
        .arg(parent)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

#[cfg(not(any(windows, unix)))]
fn command(_target: &Target<'_>, label: &str) -> Result<std::process::Command> {
    bail!("Opening the {label} location is unsupported on this platform")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn selects_existing_file_or_parent_and_reports_missing_parent() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-open-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("routes.json");
        assert_eq!(target(&path).unwrap(), Target::Directory(&dir));
        fs::write(&path, "{}").unwrap();
        assert_eq!(target(&path).unwrap(), Target::File(&path));
        let missing = dir.join("missing").join("routes.json");
        assert!(
            format!("{:#}", target(&missing).unwrap_err())
                .contains(&dir.join("missing").display().to_string())
        );
        assert!(target(Path::new("")).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn explorer_arguments_select_file_or_open_directory() {
        use std::ffi::OsStr;
        let path = Path::new(r"C:\route folder\routes.json");
        let parent = path.parent().unwrap();
        let file = command(&Target::File(path), "route").unwrap();
        assert_eq!(file.get_program(), OsStr::new("explorer.exe"));
        assert_eq!(
            file.get_args().collect::<Vec<_>>(),
            vec![OsStr::new(r#"/select,"C:\route folder\routes.json""#)]
        );
        let directory = command(&Target::Directory(parent), "route").unwrap();
        assert_eq!(
            directory.get_args().collect::<Vec<_>>(),
            vec![parent.as_os_str()]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn open_arguments_reveal_file_or_open_directory() {
        let path = Path::new("/route folder/routes.json");
        let parent = path.parent().unwrap();
        let file = command(&Target::File(path), "route").unwrap();
        assert_eq!(file.get_program(), "open");
        assert_eq!(
            file.get_args().collect::<Vec<_>>(),
            vec!["-R", path.to_str().unwrap()]
        );
        let directory = command(&Target::Directory(parent), "route").unwrap();
        assert_eq!(
            directory.get_args().collect::<Vec<_>>(),
            vec![parent.as_os_str()]
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn xdg_open_always_receives_the_containing_directory() {
        let path = Path::new("/route folder/routes.json");
        let parent = path.parent().unwrap();
        for target in [Target::File(path), Target::Directory(parent)] {
            let command = command(&target, "route").unwrap();
            assert_eq!(command.get_program(), "xdg-open");
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                vec![parent.as_os_str()]
            );
        }
    }
}
