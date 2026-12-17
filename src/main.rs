mod cli;
mod config;
mod copier;
mod normalizer;
mod opener;
mod platform;
mod store;

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser};
use cli::{Cli, Commands, NormalizationArgs, SendArgs};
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
    if let Some(Commands::Routes { open }) = &cli.command {
        let path = Store::new()?.path();
        if *open {
            opener::open(&path)?;
        } else {
            println!("{}", path.display());
        }
        return Ok(());
    }
    let config = config::load()?;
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
            let files = platform::clipboard_files()?;
            if files.is_empty() {
                bail!("The clipboard contains no files");
            }
            let normalizer = normalization.apply(config.normalizer);
            for path in files {
                let result = (|| -> Result<()> {
                    validate_source(&path)?;
                    let key = normalizer::key(&path, &normalizer, normalization.key.as_deref())?;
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
        Some(Commands::List { key, check }) => list(&store, key.as_deref(), check),
        Some(Commands::Routes { .. }) => unreachable!("routes is handled before loading config"),
        Some(Commands::Forget { key, target }) => {
            let target = target.map(std::path::absolute).transpose()?;
            store.update(|routes| {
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
    if let Some(file) = args.file {
        send_one(
            &file,
            &targets,
            &args.normalization,
            &normalizer,
            store,
            status,
            args.debug,
        )?;
    } else if !io::stdin().is_terminal() {
        for line in io::stdin().lock().lines() {
            let line = line.context("Could not read a path from standard input")?;
            if line.trim().is_empty() {
                continue;
            }
            if let Err(error) = send_one(
                Path::new(line.trim()),
                &targets,
                &args.normalization,
                &normalizer,
                store,
                status,
                args.debug,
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
    args: &NormalizationArgs,
    config: &config::NormalizerConfig,
    store: &Store,
    status: &mut Status,
    debug: bool,
) -> Result<()> {
    validate_source(path)?;
    let path = std::path::absolute(path)?;
    let key = normalizer::key(&path, config, args.key.as_deref())?;
    let targets = if targets.is_empty() {
        destinations(&store.read()?, &key)
    } else {
        store.update(|routes| {
            for target in targets {
                store::remember(routes, &key, target, false);
            }
            destinations(routes, &key)
        })?
    };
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
        match copier::copy(&path, &target, debug) {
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

fn list(store: &Store, key: Option<&str>, check: bool) -> Result<()> {
    let routes = store.read()?;
    list_routes(
        &routes,
        key,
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
    reachable: impl Fn(&Path) -> bool,
) -> Result<()> {
    let mut printed = false;
    for (name, targets) in &routes.projects {
        if key.is_some_and(|key| key != name) {
            continue;
        }
        if printed {
            writeln!(output)?;
        }
        printed = true;
        writeln!(output, "{name}")?;
        let targets = store::sorted_targets(targets);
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
                    if reachable(&target.path) {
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
                    if reachable(target) {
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
            &cli.send.normalization,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
            false,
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
            &cli.send.normalization,
            &config::NormalizerConfig::default(),
            &store,
            &mut status,
            false,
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
            let calls = std::cell::Cell::new(0);
            let mut output = Vec::new();
            list_routes(&routes, key.as_deref(), parsed, &mut output, |path| {
                calls.set(calls.get() + 1);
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
            assert_eq!(calls.get(), if check { 4 } else { 0 });
        }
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
