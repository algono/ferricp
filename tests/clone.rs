// Relies on XDG overrides to isolate the configuration and route files.
#![cfg(all(unix, not(target_os = "macos")))]

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

const ROUTES: &str = r#"{"projects":{
    "app":[{"path":"/backup/one","hits":3,"last_used":7},{"path":"/backup/two"}],
    "app.v2":[{"path":"/backup/dotted"}],
    "other":[{"path":"/backup/two/.","hits":9},{"path":"/backup/three"}]
},"global_targets":["/backup/global"]}"#;

/// Isolated configuration and route directories, removed on drop.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ferricp-clone-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("data/ferricp")).unwrap();
        let sandbox = Self(root);
        fs::write(sandbox.routes_path(), ROUTES).unwrap();
        sandbox
    }

    fn routes_path(&self) -> PathBuf {
        self.0.join("data/ferricp/routes.json")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fcp"))
            .args(args)
            .current_dir(&self.0)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> (String, String) {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?} {output:?}");
        (
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Runs a command that must fail without touching the route database.
    fn fails(&self, args: &[&str], message: &str) {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?} {output:?}");
        assert!(output.stdout.is_empty(), "{args:?} {output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(message), "{args:?} {stderr}");
        self.assert_untouched();
    }

    fn assert_untouched(&self) {
        assert_eq!(fs::read_to_string(self.routes_path()).unwrap(), ROUTES);
    }

    fn keys(&self) -> Vec<String> {
        self.json()["projects"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    fn paths(&self, key: &str) -> Vec<String> {
        self.json()["projects"][key]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| target["path"].as_str().unwrap().to_owned())
            .collect()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&fs::read(self.routes_path()).unwrap()).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn clone_creates_an_independent_snapshot() {
    let sandbox = Sandbox::new("create");
    let (stdout, stderr) = sandbox.ok(&["clone", "app", "copy"]);
    assert_eq!(stdout, "[CLONED] app -> copy (destinations: 2)\n");
    assert_eq!(stderr, "");
    let json = sandbox.json();
    assert_eq!(json["projects"]["copy"], json["projects"]["app"]);
    assert_eq!(json["global_targets"][0], "/backup/global");
    sandbox.ok(&["forget", "app", "--target", "/backup/one"]);
    assert_eq!(sandbox.paths("copy"), ["/backup/one", "/backup/two"]);
}

#[test]
fn clone_refuses_unsafe_requests_without_writing() {
    let sandbox = Sandbox::new("refuse");
    sandbox.fails(&["clone", "app", "other"], "already exists");
    sandbox.fails(&["clone", "app", "other", "-n"], "already exists");
    sandbox.fails(&["clone", "nope", "copy"], "No learned project");
    sandbox.fails(&["clone", "nope.zip", "nope"], "No learned project");
    sandbox.fails(
        &["clone", "app", "other", "--merge", "--force"],
        "cannot be used",
    );
    sandbox.fails(&["clone", "app", "copy", "--key", "x"], "cannot be used");
    sandbox.fails(&["clone", "app"], "required");
    sandbox.fails(&["clone", "app", " "], "must not be empty");
    let (stdout, _) = sandbox.ok(&["clone", "app", "dir/app-2026-12-05.zip", "--force"]);
    assert_eq!(
        stdout,
        "[SAME KEY / SKIPPED] Source and target are both 'app'\n"
    );
    sandbox.assert_untouched();
}

#[test]
fn clone_merges_or_replaces_an_existing_target() {
    let sandbox = Sandbox::new("merge");
    let (stdout, _) = sandbox.ok(&["clone", "app", "other", "--merge"]);
    assert_eq!(stdout, "[MERGED] app -> other (destinations: 3)\n");
    assert_eq!(
        sandbox.paths("other"),
        ["/backup/two/.", "/backup/three", "/backup/one"]
    );
    assert_eq!(sandbox.json()["projects"]["other"][0]["hits"], 9);

    let (stdout, _) = sandbox.ok(&["clone", "app", "other", "--force"]);
    assert_eq!(stdout, "[REPLACED] app -> other (destinations: 2)\n");
    assert_eq!(sandbox.paths("other"), ["/backup/one", "/backup/two"]);
}

#[test]
fn clone_resolves_files_and_literal_keys() {
    let sandbox = Sandbox::new("resolve");
    sandbox.ok(&["clone", "/gone/app-2026-12-05.zip", "new-2026-12-05.zip"]);
    sandbox.ok(&["clone", "app.v2", "project-2026"]);
    sandbox.ok(&["clone", "app", "--key", "app.v3"]);
    assert_eq!(sandbox.paths("new"), ["/backup/one", "/backup/two"]);
    assert_eq!(sandbox.paths("project-2026"), ["/backup/dotted"]);
    assert_eq!(sandbox.paths("app.v3"), ["/backup/one", "/backup/two"]);
    // An existing dotted target is not normalized into another project.
    sandbox.ok(&["clone", "other", "app.v2", "--force"]);
    assert_eq!(sandbox.paths("app.v2"), ["/backup/two/.", "/backup/three"]);
    assert_eq!(sandbox.paths("app"), ["/backup/one", "/backup/two"]);
}

#[test]
fn clone_dry_run_and_debug_keep_streams_separate() {
    let sandbox = Sandbox::new("dry-run");
    let args = ["clone", "app-2026-12-05.zip", "copy", "-n"];
    let (stdout, stderr) = sandbox.ok(&args);
    assert_eq!(
        stdout,
        "[DRY RUN] Source key: app\n[DRY RUN] Target key: copy\n[DRY RUN] Action: create\n\
         [DRY RUN] /backup/one\n[DRY RUN] /backup/two\n"
    );
    assert_eq!(stderr, "");
    let (debug_stdout, stderr) = sandbox.ok(&[&args[..], &["--debug"]].concat());
    assert_eq!(debug_stdout, stdout);
    for expected in [
        format!("routes={}\n", sandbox.routes_path().display()),
        "source input=app-2026-12-05.zip key=app (normalized from input path)".to_owned(),
        "target input=copy key=copy (literal key)".to_owned(),
    ] {
        assert!(stderr.contains(&expected), "{expected}\n{stderr}");
    }
    sandbox.assert_untouched();
    assert!(!sandbox.0.join("config").exists());
    assert!(!sandbox.0.join("data/ferricp/routes.lock").exists());

    fs::remove_file(sandbox.routes_path()).unwrap();
    assert!(!sandbox.run(&args).status.success());
    assert!(!sandbox.routes_path().exists());
}

#[test]
fn forget_and_list_accept_keys_or_missing_files() {
    let sandbox = Sandbox::new("forget");
    let (stdout, _) = sandbox.ok(&["list", "gone/app-2026-12-05.zip"]);
    assert!(stdout.starts_with("app\n"), "{stdout}");

    let (stdout, stderr) = sandbox.ok(&["forget", "app.v2"]);
    assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));
    assert_eq!(sandbox.keys(), ["app", "other"]);

    let (stdout, stderr) = sandbox.ok(&["forget", "gone/other-2026-12-05.zip"]);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "[FORGET] 'gone/other-2026-12-05.zip' resolved to project 'other'\n"
    );
    assert_eq!(sandbox.keys(), ["app"]);
}
