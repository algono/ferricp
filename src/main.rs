mod cli;
mod config;
mod copier;
mod normalizer;
mod opener;
mod platform;
mod project;
mod store;

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser};
use cli::{Cli, Commands, SendArgs};
use copier::CopyOutcome;
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use store::{Routes, Store};

#[derive(Default)]
struct Status {
    warnings: bool,
    errors: bool,
}

fn main() {
    let cli = Cli::parse();
    let pause = match &cli.command {
        None => cli.send.pause_on_exit,
        Some(Commands::Send(args)) => args.pause_on_exit,
        #[cfg(windows)]
        Some(Commands::PasteRemember { pause_on_exit, .. }) => *pause_on_exit,
        _ => false,
    };
    let mut status = Status::default();
    if let Err(error) = run(cli, &mut status) {
        eprintln!("Error: {error:#}");
        status.errors = true;
    }
    if pause {
        if status.errors || status.warnings {
            eprintln!("Press Enter to close...");
            let mut line = String::new();
            if let Err(error) = io::stdin().read_line(&mut line) {
                eprintln!("Could not read from standard input: {error}");
            }
        } else {
            std::thread::sleep(Duration::from_millis(1500));
        }
    }
    if status.errors {
        std::process::exit(1);
    }
}

fn run(cli: Cli, status: &mut Status) -> Result<()> {
    if let Some(Commands::Completions { shell }) = &cli.command {
        let name = std::env::args_os()
            .next()
            .and_then(|path| {
                PathBuf::from(path)
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "fcp".to_owned());
        clap_complete::generate(*shell, &mut Cli::command(), name, &mut io::stdout());
        return Ok(());
    }
    if let Some(Commands::Routes { open }) = &cli.command {
        return show_path(&Store::new()?.path(), *open, "route", &mut io::stdout());
    }
    if let Some(Commands::Config { open }) = &cli.command {
        return show_path(
            &config::config_path()?,
            *open,
            "configuration",
            &mut io::stdout(),
        );
    }
    let dry_run = match &cli.command {
        None => cli.send.dry_run,
        Some(Commands::Send(args)) => args.dry_run,
        Some(Commands::Clone(args)) => args.dry_run,
        _ => false,
    };
    let config = if dry_run {
        config::load_read_only()?
    } else {
        config::load()?
    };
    let store = Store::new()?;
    match cli.command {
        None => send(cli.send, &config.normalizer, &store, status),
        Some(Commands::Send(args)) => send(args, &config.normalizer, &store, status),
        #[cfg(windows)]
        Some(Commands::PasteRemember {
            target_dir,
            normalization,
            debug,
            ..
        }) => {
            let target = std::path::absolute(target_dir)?;
            if debug {
                debug_paths(&store)?;
            }
            let files = platform::clipboard_files()?;
            if files.is_empty() {
                bail!("The clipboard contains no files");
            }
            let normalizer = normalization.apply(config.normalizer);
            for path in files {
                let result = (|| -> Result<()> {
                    validate_source(&path)?;
                    let key = normalizer::key(&path, &normalizer, normalization.key.as_deref())?;
                    if debug {
                        eprintln!("[debug paste-remember] source={} key={key}", path.display());
                    }
                    match copier::copy(&path, &target, debug)? {
                        CopyOutcome::Offline => status.warnings = true,
                        CopyOutcome::Copied | CopyOutcome::SameFile => {
                            store.update(|routes| store::remember(routes, &key, &target, true))?;
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    eprintln!("Error: {error:#}");
                    status.errors = true;
                }
            }
            Ok(())
        }
        Some(Commands::List { key, check }) => {
            list(&store, key.as_deref(), &config.normalizer, check)
        }
        Some(Commands::Clone(args)) => {
            project::clone(&args, &config.normalizer, &store, &mut io::stdout())
        }
        Some(Commands::Completions { .. }) => {
            unreachable!("completions is handled before loading config")
        }
        Some(Commands::Routes { .. }) => unreachable!("routes is handled before loading config"),
        Some(Commands::Config { .. }) => unreachable!("config is handled before loading config"),
        Some(Commands::Forget { key, target }) => {
            let target = target.map(std::path::absolute).transpose()?;
            store.update(|routes| {
                let key = match project::find(routes, &key, &config.normalizer) {
                    Some(found) => {
                        if found != key {
                            eprintln!("[FORGET] '{key}' resolved to project '{found}'");
                        }
                        found
                    }
                    None => key,
                };
                if let Some(target) = target {
                    if let Some(targets) = routes.projects.get_mut(&key) {
                        targets.retain(|entry| !copier::paths_equal(&entry.path, &target));
                        if targets.is_empty() {
                            routes.projects.remove(&key);
                        }
                    }
                } else {
                    routes.projects.remove(&key);
                }
            })?;
            Ok(())
        }
        #[cfg(windows)]
        Some(Commands::InstallMenu {
            classic_win11,
            lang,
        }) => platform::install_menu(classic_win11, lang),
        #[cfg(windows)]
        Some(Commands::UninstallMenu) => platform::uninstall_menu(),
    }
}

fn show_path(path: &Path, open: bool, label: &str, output: &mut impl Write) -> Result<()> {
    if open {
        opener::open(path, label)
    } else {
        writeln!(output, "{}", path.display())?;
        Ok(())
    }
}

fn validate_source(path: &Path) -> Result<()> {
    let metadata = std::fs::metadata(path)
        .with_context(|| format!("Cannot access source {}", path.display()))?;
    if metadata.is_dir() {
        bail!("Input is a directory, not a file: {}", path.display());
    }
    if !metadata.is_file() {
        bail!("Input is not a regular file: {}", path.display());
    }
    Ok(())
}

fn debug_paths(store: &Store) -> Result<()> {
    eprintln!(
        "[debug paths] config={} routes={}",
        config::config_path()?.display(),
        store.path().display()
    );
    Ok(())
}

fn send(
    args: SendArgs,
    config: &config::NormalizerConfig,
    store: &Store,
    status: &mut Status,
) -> Result<()> {
    let targets: Vec<PathBuf> = args
        .to
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<_>>()?;
    let normalizer = args.normalization.apply(config.clone());
    if args.debug {
        debug_paths(store)?;
    }
    if let Some(file) = &args.file {
        send_one(file, &targets, &args, &normalizer, store, status)?;
    } else if !io::stdin().is_terminal() {
        for line in io::stdin().lock().lines() {
            let line = line.context("Could not read a path from standard input")?;
            if line.trim().is_empty() {
                continue;
            }
            if let Err(error) = send_one(
                Path::new(line.trim()),
                &targets,
                &args,
                &normalizer,
                store,
                status,
            ) {
                eprintln!("Error: {error:#}");
                status.errors = true;
            }
        }
    } else {
        Cli::command().print_help()?;
        println!();
    }
    Ok(())
}

fn send_one(
    path: &Path,
    targets: &[PathBuf],
    args: &SendArgs,
    config: &config::NormalizerConfig,
    store: &Store,
    status: &mut Status,
) -> Result<()> {
    validate_source(path)?;
    let path = std::path::absolute(path)?;
    let key = normalizer::key(&path, config, args.normalization.key.as_deref())?;
    let targets = if args.dry_run {
        let mut routes = store.read_only()?;
        for target in targets {
            store::remember(&mut routes, &key, target, false);
        }
        destinations(&routes, &key)
    } else if targets.is_empty() {
        destinations(&store.read()?, &key)
    } else {
        store.update(|routes| {
            for target in targets {
                store::remember(routes, &key, target, false);
            }
            destinations(routes, &key)
        })?
    };
    if args.debug {
        eprintln!(
            "[debug send] source={} key={key} destinations={}",
            path.display(),
            targets.len()
        );
    }
    if args.dry_run {
        println!("[DRY RUN] Key: {key}");
        if targets.is_empty() {
            println!("[DRY RUN] No destinations match.");
        } else {
            for target in targets {
                println!(
                    "[DRY RUN] {}",
                    target
                        .join(path.file_name().context("Source has no file name")?)
                        .display()
                );
            }
        }
        return Ok(());
    }
    if targets.is_empty() {
        #[cfg(windows)]
        eprintln!(
            "[NO ROUTES] No destinations for '{key}'. Add one with --to <DIR> or use paste-remember on Windows."
        );
        #[cfg(not(windows))]
        eprintln!("[NO ROUTES] No destinations for '{key}'. Add one with --to <DIR>.");
        status.warnings = true;
    }
    for target in targets {
        match copier::copy(&path, &target, args.debug) {
            Ok(CopyOutcome::Offline) => status.warnings = true,
            Ok(CopyOutcome::Copied | CopyOutcome::SameFile) => {
                store.update(|routes| {
                    if routes.projects.get(&key).is_some_and(|entries| {
                        entries
                            .iter()
                            .any(|entry| copier::paths_equal(&entry.path, &target))
                    }) {
                        store::remember(routes, &key, &target, true);
                    }
                })?;
            }
            Err(error) => {
                eprintln!("Error: {error:#}");
                status.errors = true;
            }
        }
    }
    Ok(())
}

fn destinations(routes: &Routes, key: &str) -> Vec<PathBuf> {
    let mut result = Vec::new();
    if let Some(targets) = routes.projects.get(key) {
        for target in store::sorted_targets(targets) {
            result.push(target.path);
        }
    }
    for path in &routes.global_targets {
        if !result
            .iter()
            .any(|existing| copier::paths_equal(existing, path))
        {
            result.push(path.clone());
        }
    }
    result
}

fn list(
    store: &Store,
    key: Option<&str>,
    config: &config::NormalizerConfig,
    check: bool,
) -> Result<()> {
    let routes = store.read()?;
    let key = key.map(|key| project::find(&routes, key, config).unwrap_or_else(|| key.to_owned()));
    list_routes(
        &routes,
        key.as_deref(),
        check,
        &mut io::stdout().lock(),
        copier::reachable,
    )
}

fn list_routes(
    routes: &Routes,
    key: Option<&str>,
    check: bool,
    output: &mut impl Write,
    reachable: impl Fn(&Path) -> bool + Sync,
) -> Result<()> {
    let projects: Vec<_> = routes
        .projects
        .iter()
        .filter(|(name, _)| key.is_none_or(|key| key == name.as_str()))
        .map(|(name, targets)| (name, store::sorted_targets(targets)))
        .collect();
    let mut checked: Vec<(PathBuf, bool)> = Vec::new();
    if check {
        let mut unique: Vec<PathBuf> = Vec::new();
        let paths = projects
            .iter()
            .flat_map(|(_, targets)| targets.iter().map(|target| &target.path))
            .chain(routes.global_targets.iter().filter(|_| key.is_none()));
        for path in paths {
            if !unique
                .iter()
                .any(|existing| copier::paths_equal(existing, path))
            {
                unique.push(path.clone());
            }
        }
        checked = std::thread::scope(|scope| {
            let handles: Vec<_> = unique
                .iter()
                .map(|path| {
                    let reachable = &reachable;
                    scope.spawn(move || reachable(path))
                })
                .collect();
            handles
                .into_iter()
                .zip(unique.iter())
                .map(|(handle, path)| {
                    (
                        path.clone(),
                        handle.join().expect("availability probe panicked"),
                    )
                })
                .collect()
        });
    }
    let available = |path: &Path| {
        checked
            .iter()
            .find(|(existing, _)| copier::paths_equal(existing, path))
            .expect("displayed destination was probed")
            .1
    };
    let mut printed = false;
    for (name, targets) in &projects {
        if printed {
            writeln!(output)?;
        }
        printed = true;
        writeln!(output, "{name}")?;
        for (index, target) in targets.iter().enumerate() {
            let connector = if index + 1 == targets.len() {
                "└── "
            } else {
                "├── "
            };
            write!(
                output,
                "{connector}{}  hits: {}",
                target.path.display(),
                target.hits
            )?;
            if check {
                write!(
                    output,
                    "  {}",
                    if available(&target.path) {
                        "ONLINE"
                    } else {
                        "OFFLINE"
                    }
                )?;
            }
            writeln!(output)?;
        }
    }
    if key.is_none() && !routes.global_targets.is_empty() {
        if printed {
            writeln!(output)?;
        }
        writeln!(output, "Global targets")?;
        for (index, target) in routes.global_targets.iter().enumerate() {
            let connector = if index + 1 == routes.global_targets.len() {
                "└── "
            } else {
                "├── "
            };
            write!(output, "{connector}{}", target.display())?;
            if check {
                write!(
                    output,
                    "  {}",
                    if available(target) {
                        "ONLINE"
                    } else {
                        "OFFLINE"
                    }
                )?;
            }
            writeln!(output)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::Write,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn send_remembers_copies_and_handles_missing_and_same_targets() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-copy-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source_dir = dir.join("source");
        let target = dir.join("target");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&target).unwrap();
        let source = source_dir.join("project-2026-12-05.zip");
        fs::write(&source, b"complete archive").unwrap();
        fs::write(target.join(source.file_name().unwrap()), b"old content").unwrap();
        let store = Store::for_test(dir.join("db"));
        let cli = Cli::try_parse_from(["fcp", "--no-strip-git-hashes"]).unwrap();
        let destination = target.join(source.file_name().unwrap());
        let mut permissions = fs::metadata(&destination).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&destination, permissions).unwrap();
        let mut status = Status::default();
        let missing = dir.join("offline");
        send_one(
            &source,
            &[target.clone(), source_dir.clone(), missing],
            &cli.send,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert!(status.warnings);
        assert!(!status.errors);
        assert_eq!(
            fs::read(target.join(source.file_name().unwrap())).unwrap(),
            b"complete archive"
        );
        let routes = store.read().unwrap();
        assert_eq!(routes.projects["project"].len(), 3);
        assert_eq!(
            routes.projects["project"]
                .iter()
                .filter(|target| target.hits == 1)
                .count(),
            2
        );
        let mut status = Status::default();
        send_one(
            &source,
            &[],
            &cli.send,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert!(status.warnings);
        assert_eq!(
            store.read().unwrap().projects["project"]
                .iter()
                .filter(|target| target.hits == 2)
                .count(),
            2
        );
        assert!(validate_source(&source_dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cli_rejects_conflicting_flags_and_root_subcommand_mix() {
        assert!(Cli::try_parse_from(["fcp", "--strip-dates", "--no-strip-dates"]).is_err());
        let parsed = Cli::try_parse_from(["fcp", "--strip-dates", "list"]).unwrap();
        assert!(parsed.command.is_none());
        assert_eq!(parsed.send.file.as_deref(), Some(Path::new("list")));
        assert!(Cli::try_parse_from(["fcp", "send", "file.zip", "--to", "backup"]).is_ok());
        assert!(Cli::try_parse_from(["fcp", "file.zip", "--to", "backup"]).is_ok());
        let parsed = Cli::try_parse_from(["fcp", "file.zip", "--to", "one", "two"]).unwrap();
        assert_eq!(parsed.send.to.len(), 2);
        assert!(
            Cli::try_parse_from([
                "fcp",
                "file.zip",
                "-n",
                "--key",
                "explicit",
                "--no-strip-dates"
            ])
            .unwrap()
            .send
            .dry_run
        );
        assert!(
            matches!(Cli::try_parse_from(["fcp", "send", "file.zip", "--dry-run", "--to", "backup"]).unwrap().command, Some(Commands::Send(args)) if args.dry_run)
        );
    }

    #[test]
    fn dry_run_does_not_write_routes_or_destinations() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-dry-run-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("project-2026-12-05.zip");
        fs::write(&source, b"source").unwrap();
        let store = Store::for_test(dir.join("db"));
        let explicit = dir.join("not-created");
        let args = Cli::try_parse_from(["fcp", "-n", "--key", "custom"])
            .unwrap()
            .send;
        let mut status = Status::default();
        send_one(
            &source,
            std::slice::from_ref(&explicit),
            &args,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert!(!dir.join("db").exists());
        assert!(!explicit.exists());
        assert!(validate_source(&dir).is_err());
        fs::create_dir_all(dir.join("db")).unwrap();
        let routes_path = store.path();
        let global = dir.join("global");
        let learned = dir.join("learned");
        let mut routes = Routes::default();
        store::remember(&mut routes, "custom", &learned, false);
        routes.global_targets.push(global.clone());
        let original = serde_json::to_vec(&routes).unwrap();
        fs::write(&routes_path, &original).unwrap();
        send_one(
            &source,
            std::slice::from_ref(&explicit),
            &args,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert_eq!(fs::read(&routes_path).unwrap(), original);
        assert!(!dir.join("db").join("routes.lock").exists());
        assert!(!explicit.exists() && !global.exists() && !learned.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dry_run_stdin_worker() {
        let Some(dir) = std::env::var_os("FERRICP_TEST_DRY_STDIN_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let store = Store::for_test(dir.join("db"));
        let args = Cli::try_parse_from(["fcp", "send", "-n", "--no-strip-dates"]).unwrap();
        let Some(Commands::Send(mut send_args)) = args.command else {
            panic!("expected send")
        };
        if std::env::var_os("FERRICP_TEST_DRY_NO_TARGET").is_none() {
            send_args.to.push(dir.join("destination"));
        }
        let mut status = Status::default();
        send(
            send_args,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert!(status.errors);
    }

    #[test]
    fn dry_run_stdin_reports_key_and_rejects_directories() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-dry-stdin-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("project-2026-12-05.zip");
        fs::write(&source, b"source").unwrap();
        fs::create_dir(dir.join("db")).unwrap();
        let mut routes = Routes::default();
        routes.global_targets.push(dir.join("global"));
        store::remember(
            &mut routes,
            "project-2026-12-05",
            &dir.join("learned"),
            false,
        );
        let original = serde_json::to_vec(&routes).unwrap();
        fs::write(dir.join("db").join("routes.json"), &original).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::dry_run_stdin_worker", "--nocapture"])
            .env("FERRICP_TEST_DRY_STDIN_DIR", &dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}\n{}", source.display(), dir.display()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.contains("[DRY RUN] Key: project-2026-12-05"),
            "{stdout}"
        );
        assert!(
            stdout.contains(
                &dir.join("destination")
                    .join(source.file_name().unwrap())
                    .display()
                    .to_string()
            ),
            "{stdout}"
        );
        for path in ["learned", "global"] {
            assert!(
                stdout.contains(
                    &dir.join(path)
                        .join(source.file_name().unwrap())
                        .display()
                        .to_string()
                ),
                "{stdout}"
            );
            assert!(!dir.join(path).exists());
        }
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("Input is a directory")
        );
        assert_eq!(
            fs::read(dir.join("db").join("routes.json")).unwrap(),
            original
        );
        assert!(!dir.join("db").join("routes.lock").exists() && !dir.join("destination").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dry_run_reports_when_no_destinations_match() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-dry-empty-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("project.zip");
        fs::write(&source, b"source").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::dry_run_stdin_worker", "--nocapture"])
            .env("FERRICP_TEST_DRY_STDIN_DIR", &dir)
            .env("FERRICP_TEST_DRY_NO_TARGET", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}\n{}", source.display(), dir.display()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("[DRY RUN] No destinations match.")
        );
        assert!(!dir.join("db").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_checks_destinations_only_when_requested() {
        let mut routes = Routes::default();
        routes.projects.insert(
            "project".into(),
            vec![
                store::Target {
                    path: PathBuf::from("learned"),
                    hits: 3,
                    last_used: 0,
                },
                store::Target {
                    path: PathBuf::from("second"),
                    hits: 1,
                    last_used: 0,
                },
            ],
        );
        routes
            .global_targets
            .extend([PathBuf::from("global"), PathBuf::from("second-global")]);
        for (args, check) in [
            (vec!["fcp", "list"], false),
            (vec!["fcp", "list", "--check"], true),
            (vec!["fcp", "list", "-c"], true),
        ] {
            let Some(Commands::List { key, check: parsed }) =
                Cli::try_parse_from(args).unwrap().command
            else {
                panic!("expected list command");
            };
            assert_eq!(parsed, check);
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let mut output = Vec::new();
            list_routes(&routes, key.as_deref(), parsed, &mut output, |path| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                path == Path::new("learned")
            })
            .unwrap();
            let output = String::from_utf8(output).unwrap();
            let expected = if check {
                "project\n├── learned  hits: 3  ONLINE\n└── second  hits: 1  OFFLINE\n\nGlobal targets\n├── global  OFFLINE\n└── second-global  OFFLINE\n"
            } else {
                "project\n├── learned  hits: 3\n└── second  hits: 1\n\nGlobal targets\n├── global\n└── second-global\n"
            };
            assert_eq!(output, expected);
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                if check { 4 } else { 0 }
            );
        }
    }

    #[test]
    fn list_checks_shared_targets_once_concurrently_in_display_order() {
        use std::sync::{
            Condvar, Mutex,
            atomic::{AtomicBool, Ordering},
        };
        let mut routes = Routes::default();
        let target = |path: &str, hits| store::Target {
            path: path.into(),
            hits,
            last_used: 0,
        };
        routes.projects.insert(
            "alpha".into(),
            vec![target("shared", 1), target("first", 3)],
        );
        routes
            .projects
            .insert("beta".into(), vec![target("shared", 2)]);
        routes.global_targets.push("shared".into());
        let calls = Mutex::new(Vec::new());
        let started = Condvar::new();
        let timed_out = AtomicBool::new(false);
        let mut output = Vec::new();
        list_routes(&routes, None, true, &mut output, |path| {
            let mut calls = calls.lock().unwrap();
            calls.push(path.to_owned());
            started.notify_all();
            let (_calls, result) = started
                .wait_timeout_while(calls, Duration::from_secs(2), |calls| calls.len() < 2)
                .unwrap();
            if result.timed_out() {
                timed_out.store(true, Ordering::SeqCst);
            }
            path == Path::new("shared")
        })
        .unwrap();
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(!timed_out.load(Ordering::SeqCst));
        assert_eq!(
            calls
                .iter()
                .filter(|path| path.as_path() == Path::new("shared"))
                .count(),
            1
        );
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "alpha\n├── first  hits: 3  OFFLINE\n└── shared  hits: 1  ONLINE\n\nbeta\n└── shared  hits: 2  ONLINE\n\nGlobal targets\n└── shared  ONLINE\n"
        );
    }

    #[test]
    fn routes_command_accepts_open_flags() {
        for (args, expected) in [
            (vec!["fcp", "routes"], false),
            (vec!["fcp", "routes", "-o"], true),
            (vec!["fcp", "routes", "--open"], true),
        ] {
            assert!(matches!(
                Cli::try_parse_from(args).unwrap().command,
                Some(Commands::Routes { open }) if open == expected
            ));
        }
    }

    #[test]
    fn config_command_accepts_open_flags() {
        for (args, expected) in [
            (vec!["fcp", "config"], false),
            (vec!["fcp", "config", "-o"], true),
            (vec!["fcp", "config", "--open"], true),
        ] {
            assert!(matches!(
                Cli::try_parse_from(args).unwrap().command,
                Some(Commands::Config { open }) if open == expected
            ));
        }
    }

    #[test]
    fn show_path_prints_without_creating_missing_parent_and_open_reports_error() {
        let parent = std::env::temp_dir().join(format!(
            "ferricp-show-path-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = parent.join("config.toml");
        let mut output = Vec::new();
        show_path(&path, false, "configuration", &mut output).unwrap();
        assert_eq!(output, format!("{}\n", path.display()).as_bytes());
        assert!(!parent.exists());

        let error = show_path(&path, true, "configuration", &mut output).unwrap_err();
        assert!(format!("{error:#}").contains(&parent.display().to_string()));
        assert_eq!(output, format!("{}\n", path.display()).as_bytes());
        assert!(!parent.exists());
    }

    #[test]
    fn stdin_worker() {
        let Some(dir) = std::env::var_os("FERRICP_TEST_STDIN_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let store = Store::for_test(dir.join("db"));
        let mut args = Cli::try_parse_from(["fcp"]).unwrap().send;
        args.to.push(dir.join("target"));
        let mut status = Status::default();
        send(
            args,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
        )
        .unwrap();
        assert!(!status.warnings && !status.errors);
    }

    #[test]
    fn stdin_pipeline_copies_multiple_files() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-stdin-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("target")).unwrap();
        let first = dir.join("first.zip");
        let second = dir.join("second.zip");
        fs::write(&first, b"one").unwrap();
        fs::write(&second, b"two").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::stdin_worker"])
            .env("FERRICP_TEST_STDIN_DIR", &dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "  {}  \n\n\t{}  ", first.display(), second.display()).unwrap();
        drop(stdin);
        assert!(child.wait().unwrap().success());
        assert_eq!(
            fs::read(dir.join("target").join("first.zip")).unwrap(),
            b"one"
        );
        assert_eq!(
            fs::read(dir.join("target").join("second.zip")).unwrap(),
            b"two"
        );
        assert_eq!(
            Store::for_test(dir.join("db"))
                .read()
                .unwrap()
                .projects
                .len(),
            2
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
