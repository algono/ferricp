use std::process::Command;

#[test]
fn config_prints_resolved_path() {
    let path = dirs::config_dir()
        .unwrap()
        .join("ferricp")
        .join("config.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_fcp"))
        .arg("config")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, format!("{}\n", path.display()).as_bytes());
    assert!(output.stderr.is_empty());
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn config_prints_path_without_loading_or_creating_config() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "ferricp-config-command-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config_dir = root.join("config");
    let data_dir = root.join("data");
    let path = config_dir.join("ferricp").join("config.toml");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_fcp"))
            .arg("config")
            .env("XDG_CONFIG_HOME", &config_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .output()
            .unwrap()
    };

    let output = run();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, format!("{}\n", path.display()).as_bytes());
    assert!(output.stderr.is_empty());
    assert!(!root.exists());

    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "invalid = [").unwrap();
    let output = run();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, format!("{}\n", path.display()).as_bytes());
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "invalid = [");
    assert!(!path.parent().unwrap().join("config.lock").exists());
    assert!(!data_dir.exists());
    fs::remove_dir_all(root).unwrap();
}
