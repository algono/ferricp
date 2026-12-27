// Relies on XDG overrides to isolate the configuration and route files.
#![cfg(all(unix, not(target_os = "macos")))]

use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn debug_explains_the_copy_on_stderr_only() {
    let root = std::env::temp_dir().join(format!(
        "ferricp-debug-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let target = root.join("target");
    let missing = root.join("missing");
    fs::create_dir_all(&target).unwrap();
    let source = root.join("project-2026-12-05.zip");
    fs::write(&source, b"archive").unwrap();
    let run = |debug: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fcp"));
        command
            .arg(&source)
            .arg("--to")
            .args([&target, &missing, &source])
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env_remove("FERRICP_FORCE_PROGRESS");
        if debug {
            command.arg("--debug");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        (
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };

    let destination = target.join("project-2026-12-05.zip");
    let copied = format!("[COPIED] {}\n", destination.display());
    let (stdout, stderr) = run(false);
    assert_eq!(stdout, copied);
    assert!(!stderr.contains("[debug"), "{stderr}");

    let (stdout, stderr) = run(true);
    assert_eq!(stdout, copied);
    for expected in [
        format!(
            "[debug paths] config={} routes={}",
            root.join("config/ferricp/config.toml").display(),
            root.join("data/ferricp/routes.json").display()
        ),
        format!(
            "[debug send] source={} key=project destinations=3",
            source.display()
        ),
        format!("[debug copy] source={} temp=", source.display()),
        format!("destination={}\n", destination.display()),
        format!(
            "[debug copy] destination unavailable: {}: No such file or directory",
            missing.display()
        ),
        format!(
            "[debug copy] destination unavailable: {}: not a directory",
            source.display()
        ),
    ] {
        assert!(stderr.contains(&expected), "{expected}\n{stderr}");
    }
    fs::remove_dir_all(root).unwrap();
}
