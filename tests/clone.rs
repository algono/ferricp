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
    sandbox.ok(&["forget", "app", "--target", "/backup/one", "-y"]);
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
    sandbox.fails(
        &["clone", "app", "copy", "--key", "x"],
        "unexpected argument",
    );
    sandbox.fails(&["clone", "app"], "a target is required");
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
    sandbox.ok(&[
        "clone",
        "/gone/app-2026-12-05.zip",
        "gone/new-2026-12-05.zip",
    ]);
    sandbox.ok(&["clone", "app.v2", "project-2026"]);
    sandbox.ok(&["clone", "app", "--target-key", "app.v3"]);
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
    let args = ["clone", "gone/app-2026-12-05.zip", "copy", "-n"];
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
        "source input=gone/app-2026-12-05.zip key=app (positional, normalized from input path)"
            .to_owned(),
        "target input=copy key=copy (positional, literal key)".to_owned(),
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

    let (stdout, stderr) = sandbox.ok(&["forget", "app.v2", "-y"]);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "[FORGOT] Project 'app.v2' (destinations: 1):\n  /backup/dotted\n"
    );
    assert_eq!(sandbox.keys(), ["app", "other"]);

    let (stdout, stderr) = sandbox.ok(&["forget", "gone/other-2026-12-05.zip", "-y"]);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "[FORGET] 'gone/other-2026-12-05.zip' resolved to project 'other'\n\
         [FORGOT] Project 'other' (destinations: 2):\n  /backup/two/.\n  /backup/three\n"
    );
    assert_eq!(sandbox.keys(), ["app"]);
}

#[test]
fn clone_accepts_explicit_source_and_target_flags() {
    let sandbox = Sandbox::new("flags");
    let (stdout, stderr) = sandbox.ok(&["clone", "--source-key", "app.v2", "--target-key", "a.v9"]);
    assert_eq!(stdout, "[CLONED] app.v2 -> a.v9 (destinations: 1)\n");
    assert_eq!(stderr, "");
    // The only positional is the target or the source, depending on which side has a flag.
    sandbox.ok(&["clone", "--source-file", "app-2026-12-05.zip", "first"]);
    sandbox.ok(&["clone", "app", "--target-file", "second-2026-12-05.zip"]);
    sandbox.ok(&["clone", "--target-key", "third.zip", "app"]);
    for key in ["first", "second", "third.zip"] {
        assert_eq!(sandbox.paths(key), ["/backup/one", "/backup/two"], "{key}");
    }
}

#[test]
fn clone_rejects_conflicting_missing_and_unmatched_flags() {
    let sandbox = Sandbox::new("conflicts");
    for args in [
        &["--source-key", "app", "--source-file", "app.zip", "copy"][..],
        &["app", "--target-key", "a", "--target-file", "b"],
        &["app", "copy", "--source-key", "app"],
        &["app", "copy", "--source-file", "app.zip"],
        &["app", "copy", "--target-key", "x"],
        &["app", "copy", "--target-file", "x.zip"],
    ] {
        sandbox.fails(&[&["clone"], args].concat(), "cannot be used");
    }
    sandbox.fails(&["clone"], "error: a source is required");
    sandbox.fails(&["clone"], "Usage: fcp clone [OPTIONS] [SOURCE] [TARGET]");
    assert_eq!(sandbox.run(&["clone"]).status.code(), Some(2));
    sandbox.fails(&["clone", "--target-key", "x"], "a source is required");
    sandbox.fails(&["clone", "--source-key", "app"], "a target is required");
    sandbox.fails(
        &["clone", "app", "copy", "--key", "x"],
        "unexpected argument",
    );
    // A literal source key is never normalized into `app`.
    sandbox.fails(
        &["clone", "--source-key", "app.v9", "copy"],
        "No learned project",
    );
    sandbox.fails(
        &["clone", "--source-file", "nope.zip", "copy"],
        "No learned project",
    );
}

#[test]
fn clone_requires_confirmation_for_ambiguous_positionals() {
    let sandbox = Sandbox::new("ambiguous");
    for (args, hint) in [
        (["app.v9", "copy"], "--source-key <KEY> or --source-file"),
        (["other", "new.v3"], "--target-key <KEY> or --target-file"),
        (["app-2026-12-05", "copy"], "gives 'app'"),
        (["app-2026-12-05.zip", "copy"], "gives 'app'"),
    ] {
        sandbox.fails(&["clone", args[0], args[1]], hint);
        sandbox.fails(&["clone", args[0], args[1]], "interactive terminal");
        let (stdout, stderr) = sandbox.ok(&["clone", args[0], args[1], "-n"]);
        assert!(stdout.starts_with("[DRY RUN] Source key: "), "{stdout}");
        assert!(
            stderr.contains("[AMBIGUOUS]") && stderr.contains(hint),
            "{stderr}"
        );
        sandbox.assert_untouched();
    }
    // Without a file or an extension, a new target is a literal key.
    let (stdout, stderr) = sandbox.ok(&["clone", "app", "release-2026-12-05", "-n"]);
    assert!(
        stdout.contains("Target key: release-2026-12-05\n"),
        "{stdout}"
    );
    assert_eq!(stderr, "");
    // A refusal about a derived key explains where the key came from.
    sandbox.fails(&["clone", "other", "app.v9"], "gives 'app'");
}

#[test]
fn clone_reads_existing_files_without_confirmation() {
    let sandbox = Sandbox::new("existing-file");
    for file in [
        "app-2026-12-05.zip",
        "release-2026-12-05",
        "other-2026-12-05.zip",
        "app.v2",
    ] {
        fs::write(sandbox.0.join(file), b"").unwrap();
    }
    let notice = |side: &str, input: &str, key: &str| {
        format!(
            "[EXISTING FILE] {side} '{input}' is a file in the current directory, so it was read \
             as a file name, giving '{key}'. Use --{}-key <KEY> to give a literal key instead.\n",
            side.to_lowercase()
        )
    };
    let source = notice("Source", "app-2026-12-05.zip", "app");

    let (stdout, stderr) = sandbox.ok(&["clone", "app-2026-12-05.zip", "copy", "-n"]);
    assert!(
        stdout.lines().all(|line| line.starts_with("[DRY RUN] ")),
        "{stdout}"
    );
    assert_eq!(stderr, source);

    let (stdout, stderr) = sandbox.ok(&["clone", "app", "app-2026-12-05.zip"]);
    assert!(stdout.starts_with("[SAME KEY / SKIPPED]"), "{stdout}");
    assert_eq!(stderr, notice("Target", "app-2026-12-05.zip", "app"));

    let refused = notice("Target", "other-2026-12-05.zip", "other");
    sandbox.fails(&["clone", "app", "other-2026-12-05.zip"], &refused);
    sandbox.fails(&["clone", "app", "other-2026-12-05.zip"], "already exists");
    // The source is reported even if the target cannot be resolved.
    sandbox.fails(&["clone", "app-2026-12-05.zip", " "], &source);

    // A literal key wins over a file of the same name, on either side.
    let (_, stderr) = sandbox.ok(&["clone", "app.v2", "app.v2"]);
    assert_eq!(stderr, "");
    let (stdout, stderr) = sandbox.ok(&["clone", "app.v2", "dotted", "-n"]);
    assert!(stdout.contains("Source key: app.v2\n"), "{stdout}");
    assert_eq!(stderr, "");
    // A path needs no notice.
    let (_, stderr) = sandbox.ok(&["clone", "./app-2026-12-05.zip", "copy", "-n"]);
    assert_eq!(stderr, "");
    sandbox.assert_untouched();

    let (stdout, stderr) = sandbox.ok(&["clone", "app-2026-12-05.zip", "copy"]);
    assert_eq!(stdout, "[CLONED] app -> copy (destinations: 2)\n");
    assert_eq!(stderr, source);
    let (stdout, stderr) = sandbox.ok(&["clone", "app", "release-2026-12-05"]);
    assert_eq!(stdout, "[CLONED] app -> release (destinations: 2)\n");
    assert_eq!(stderr, notice("Target", "release-2026-12-05", "release"));
}

#[test]
fn clone_does_not_confirm_paths_or_same_keys() {
    let sandbox = Sandbox::new("unambiguous");
    let (stdout, stderr) = sandbox.ok(&["clone", "app", "app.v9", "--force"]);
    assert!(stdout.starts_with("[SAME KEY / SKIPPED]"), "{stdout}");
    assert!(stderr.contains("[AMBIGUOUS]"), "{stderr}");
    sandbox.assert_untouched();
    for target in ["dir/new.v3", "dir\\new.v3"] {
        // Backslashes separate components only on Windows, but always mark a path.
        let (_, stderr) = sandbox.ok(&["clone", "./app.v9", target, "-n"]);
        assert_eq!(stderr, "", "{target}");
    }
    let (_, stderr) = sandbox.ok(&["clone", "./app.v9", "dir/new.v3"]);
    assert_eq!(stderr, "");
}

#[test]
fn forget_requires_yes_without_a_terminal() {
    let sandbox = Sandbox::new("forget-refuse");
    sandbox.fails(&["forget", "app"], "--yes (-y)");
    sandbox.fails(&["forget", "app.v9"], "resolved to project 'app'");
    sandbox.fails(&["forget", "app.v9"], "--key <KEY> or --file <PATH>");
    sandbox.fails(&["forget", "app", "-q"], "--yes");
    sandbox.fails(&["forget"], "required");
    sandbox.fails(&["forget", "app", "--key", "app"], "cannot be used");
    sandbox.fails(&["forget", "app", "--file", "app.zip"], "cannot be used");
    sandbox.fails(
        &["forget", "--key", "app", "--file", "app.zip"],
        "cannot be used",
    );
}

#[test]
fn forget_skips_confirmation_when_nothing_matches() {
    let sandbox = Sandbox::new("forget-nothing");
    for args in [
        &["nope"][..],
        &["--key", "app.v9"],
        &["--file", "nope.zip"],
        &["app", "--target", "/backup/nope"],
        &["nope", "-y", "-q"],
    ] {
        let (stdout, stderr) = sandbox.ok(&[&["forget"], args].concat());
        assert_eq!(stdout, "", "{args:?}");
        assert!(stderr.contains("Nothing matched"), "{args:?} {stderr}");
        sandbox.assert_untouched();
    }
}

#[test]
fn forget_reports_only_what_it_removes() {
    let sandbox = Sandbox::new("forget-remove");
    let (stdout, stderr) = sandbox.ok(&["forget", "app", "--target", "/backup/one", "--yes"]);
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "[FORGOT] From project 'app' (destinations: 1):\n  /backup/one\n"
    );
    assert_eq!(sandbox.paths("app"), ["/backup/two"]);
    let (_, stderr) = sandbox.ok(&["forget", "app", "--target", "/backup/two", "-y"]);
    assert!(stderr.contains("no destinations left"), "{stderr}");
    assert_eq!(sandbox.keys(), ["app.v2", "other"]);

    let (stdout, stderr) = sandbox.ok(&["forget", "--file", "gone/other-2026-12-05.zip", "-yq"]);
    assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));
    assert_eq!(sandbox.keys(), ["app.v2"]);
    sandbox.ok(&["forget", "--key", "app.v2", "-y", "--quiet"]);
    assert!(sandbox.keys().is_empty());
}
