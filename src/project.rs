//! Project-key-or-file resolution and the `clone` and `forget` commands.

use crate::{
    cli::{CloneArgs, ForgetArgs, Input},
    config::NormalizerConfig,
    copier::paths_equal,
    normalizer,
    prompt::Prompt,
    store::{self, Routes, Store, Target},
};
use anyhow::{Result, bail};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
};

/// Finds the learned project named by `input`: the literal key first, then the key derived from
/// `input` as a file name or path, which does not need to exist.
pub fn find(routes: &Routes, input: &str, config: &NormalizerConfig) -> Option<String> {
    if routes.projects.contains_key(input) {
        return Some(input.to_owned());
    }
    normalizer::key(Path::new(input), config, None)
        .ok()
        .filter(|key| routes.projects.contains_key(key))
}

struct Resolved {
    key: String,
    origin: &'static str,
    /// Why the user may have meant another key, if so.
    caveat: Option<Caveat>,
}

impl Resolved {
    fn new(key: String, origin: &'static str) -> Self {
        Self {
            key,
            origin,
            caveat: None,
        }
    }
}

/// What to tell the user about a key that was derived from a positional `clone` argument.
enum Caveat {
    /// Nothing says that the value is a file, so it needs confirmation.
    Ambiguous(String),
    /// The value names a file in the current directory, so it only needs to be reported.
    ExistingFile(String),
}

fn caveat(side: &str, input: &str, key: &str) -> Option<Caveat> {
    if !is_ambiguous(input, key) {
        return None;
    }
    let flag = side.to_ascii_lowercase();
    // An ambiguous value has no separator, so this only looks in the current directory.
    Some(if Path::new(input).is_file() {
        Caveat::ExistingFile(format!(
            "[EXISTING FILE] {side} '{input}' is a file in the current directory, so it was read \
             as a file name, giving '{key}'. Use --{flag}-key <KEY> to give a literal key instead."
        ))
    } else {
        Caveat::Ambiguous(format!(
            "[AMBIGUOUS] {side} '{input}' is not a learned key; read as a file name it gives \
             '{key}'. Use --{flag}-key <KEY> or --{flag}-file <PATH> to be explicit."
        ))
    })
}

/// Whether deriving `key` from the positional `input` may not be what the user meant: it changed
/// the value, and nothing in it says that it is a path.
fn is_ambiguous(input: &str, key: &str) -> bool {
    input != key && !input.contains(['/', '\\'])
}

fn resolve_source(routes: &Routes, input: Input, config: &NormalizerConfig) -> Result<Resolved> {
    const HINT: &str = "see `list` for the known keys";
    match input {
        Input::Key(key) => {
            if !routes.projects.contains_key(key) {
                bail!("No learned project has the key '{key}' given by --source-key; {HINT}");
            }
            Ok(Resolved::new(key.to_owned(), "--source-key"))
        }
        Input::File(path) => {
            let key = normalizer::key(path, config, None)?;
            if !routes.projects.contains_key(&key) {
                bail!(
                    "No learned project matches --source-file '{}' (key '{key}'); {HINT}",
                    path.display()
                );
            }
            Ok(Resolved::new(key, "--source-file"))
        }
        Input::Positional(input) => {
            let Some(key) = find(routes, input, config) else {
                bail!("No learned project matches source '{input}'; {HINT}");
            };
            if key == input {
                return Ok(Resolved::new(key, "positional, literal match"));
            }
            let caveat = caveat("Source", input, &key);
            Ok(Resolved {
                key,
                origin: "positional, normalized from input path",
                caveat,
            })
        }
    }
}

/// Resolves the key to clone into, which may not exist yet.
fn resolve_target(routes: &Routes, input: Input, config: &NormalizerConfig) -> Result<Resolved> {
    match input {
        Input::Key(key) => Ok(Resolved::new(explicit_key(key, config)?, "--target-key")),
        Input::File(path) => Ok(Resolved::new(
            normalizer::key(path, config, None)?,
            "--target-file",
        )),
        Input::Positional(input) => {
            if routes.projects.contains_key(input) {
                return Ok(Resolved::new(input.to_owned(), "positional, literal match"));
            }
            let path = Path::new(input);
            if !(input.contains(['/', '\\']) || path.extension().is_some() || path.is_file()) {
                let key = explicit_key(input, config)?;
                return Ok(Resolved::new(key, "positional, literal key"));
            }
            let key = normalizer::key(path, config, None)?;
            let caveat = caveat("Target", input, &key);
            Ok(Resolved {
                key,
                origin: "positional, normalized from input path",
                caveat,
            })
        }
    }
}

fn explicit_key(key: &str, config: &NormalizerConfig) -> Result<String> {
    // The empty path keeps a directory named like the key from being mistaken for the input.
    normalizer::key(Path::new(""), config, Some(key))
}

struct Plan {
    source: String,
    target: String,
    action: Action,
    targets: Vec<Target>,
}

#[derive(Clone, Copy)]
enum Action {
    SameKey,
    Create,
    Merge,
    Replace,
}

/// Applies the clone to `routes`; the flag tells whether they changed.
fn apply(
    routes: &mut Routes,
    args: &CloneArgs,
    source: &str,
    target: &str,
) -> Result<(Plan, bool)> {
    let (source, target) = (source.to_owned(), target.to_owned());
    let copied = routes.projects[&source].clone();
    let (action, targets, changed) = if source == target {
        (Action::SameKey, copied, false)
    } else {
        match routes.projects.get(&target) {
            None => (Action::Create, copied, true),
            Some(_) if args.force => (Action::Replace, copied, true),
            Some(existing) if args.merge => {
                let mut merged = existing.clone();
                for entry in copied {
                    if !merged
                        .iter()
                        .any(|other| paths_equal(&other.path, &entry.path))
                    {
                        merged.push(entry);
                    }
                }
                let changed = merged.len() != existing.len();
                (Action::Merge, merged, changed)
            }
            Some(_) => bail!(
                "Target project '{target}' already exists; use --merge to add the missing \
                 destinations or --force to replace them"
            ),
        }
    };
    if changed {
        routes.projects.insert(target.clone(), targets.clone());
    }
    let plan = Plan {
        source,
        target,
        action,
        targets,
    };
    Ok((plan, changed))
}

pub fn clone(
    args: &CloneArgs,
    config: &NormalizerConfig,
    store: &Store,
    output: &mut impl Write,
    prompt: &mut Prompt<impl BufRead, impl Write>,
) -> Result<()> {
    let config = args.strip.apply(config.clone());
    let (source_input, target_input) = args.inputs()?;
    if args.debug {
        crate::debug_paths(store)?;
    }
    // Resolved from a snapshot, so that the route lock is not held while waiting for an answer.
    let mut routes = if args.dry_run {
        store.read_only()?
    } else {
        store.read()?
    };
    let source = resolve_source(&routes, source_input, &config)?;
    if args.debug {
        debug_resolution("source", source_input, &source);
    }
    // Reported as soon as it is resolved, so that no later skip or refusal can hide it.
    if let Some(Caveat::ExistingFile(notice)) = &source.caveat {
        writeln!(prompt.err, "{notice}")?;
    }
    let target = resolve_target(&routes, target_input, &config)?;
    if args.debug {
        debug_resolution("target", target_input, &target);
    }
    if let Some(Caveat::ExistingFile(notice)) = &target.caveat {
        writeln!(prompt.err, "{notice}")?;
    }
    let ambiguities: Vec<String> = [source.caveat, target.caveat]
        .into_iter()
        .filter_map(|caveat| match caveat {
            Some(Caveat::Ambiguous(explanation)) => Some(explanation),
            _ => None,
        })
        .collect();
    let (source, target) = (source.key, target.key);
    let planned = apply(&mut routes, args, &source, &target);
    // A refusal such as "already exists", or a skip, may name a key the user did not type, so
    // explain it even when there is nothing to confirm.
    if args.dry_run || planned.is_err() || source == target {
        for ambiguity in &ambiguities {
            writeln!(prompt.err, "{ambiguity}")?;
        }
    }
    let mut plan = planned?.0;
    if !args.dry_run {
        // Cloning a project onto itself never writes, so there is nothing to confirm.
        if !ambiguities.is_empty() && source != target {
            let explanation = ambiguities.join("\n");
            if !prompt.is_tty {
                bail!(
                    "Confirmation requires an interactive terminal; nothing was written.\n\
                     {explanation}"
                );
            }
            writeln!(prompt.err, "{explanation}")?;
            if !prompt.confirm(&format!("Clone '{source}' into '{target}'?"))? {
                bail!("Aborted; nothing was written");
            }
        }
        plan = store.try_update(|routes| {
            if resolve_source(routes, source_input, &config)?.key != source
                || resolve_target(routes, target_input, &config)?.key != target
            {
                bail!("The route database changed meanwhile; nothing was written, try again");
            }
            apply(routes, args, &source, &target)
        })?;
    }
    let Plan {
        source,
        target,
        action,
        targets,
    } = plan;
    if args.dry_run {
        writeln!(output, "[DRY RUN] Source key: {source}")?;
        writeln!(output, "[DRY RUN] Target key: {target}")?;
        let action = match action {
            Action::SameKey => "none (source and target are the same project)",
            Action::Create => "create",
            Action::Merge => "merge",
            Action::Replace => "replace",
        };
        writeln!(output, "[DRY RUN] Action: {action}")?;
        for entry in store::sorted_targets(&targets) {
            writeln!(output, "[DRY RUN] {}", entry.path.display())?;
        }
    } else {
        let label = match action {
            Action::SameKey => {
                writeln!(
                    output,
                    "[SAME KEY / SKIPPED] Source and target are both '{source}'"
                )?;
                return Ok(());
            }
            Action::Create => "CLONED",
            Action::Merge => "MERGED",
            Action::Replace => "REPLACED",
        };
        writeln!(
            output,
            "[{label}] {source} -> {target} (destinations: {})",
            targets.len()
        )?;
    }
    Ok(())
}

fn debug_resolution(side: &str, input: Input, resolved: &Resolved) {
    let input = match input {
        Input::Positional(value) | Input::Key(value) => value.to_owned(),
        Input::File(path) => path.display().to_string(),
    };
    eprintln!(
        "[debug clone] {side} input={input} key={} ({})",
        resolved.key, resolved.origin
    );
}

/// The destinations that forgetting would remove, or `None` if nothing matches.
fn removal(routes: &Routes, key: &str, target: Option<&Path>) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = store::sorted_targets(routes.projects.get(key)?)
        .into_iter()
        .map(|entry| entry.path)
        .filter(|path| target.is_none_or(|target| paths_equal(path, target)))
        .collect();
    (target.is_none() || !paths.is_empty()).then_some(paths)
}

fn write_paths(output: &mut impl Write, paths: &[PathBuf]) -> std::io::Result<()> {
    for path in paths {
        writeln!(output, "  {}", path.display())?;
    }
    Ok(())
}

pub fn forget(
    args: &ForgetArgs,
    config: &NormalizerConfig,
    store: &Store,
    prompt: &mut Prompt<impl BufRead, impl Write>,
) -> Result<()> {
    let config = args.strip.apply(config.clone());
    let target = args.target.as_ref().map(std::path::absolute).transpose()?;
    let target = target.as_deref();
    // A snapshot: the route lock must not be held while waiting for an answer.
    let routes = store.read()?;
    // `note` says how the key was derived; `hint` how to avoid an unintended derivation.
    let (key, note, hint) = match args.project() {
        Input::Key(key) => (key.to_owned(), None, None),
        Input::File(path) => {
            let key = normalizer::key(path, &config, None)?;
            let note = format!("[FORGET] '{}' resolved to project '{key}'", path.display());
            (key, Some(note), None)
        }
        Input::Positional(input) => {
            let key = find(&routes, input, &config).unwrap_or_else(|| input.to_owned());
            let note =
                (key != input).then(|| format!("[FORGET] '{input}' resolved to project '{key}'"));
            let hint = is_ambiguous(input, &key).then(|| {
                format!(
                    "[AMBIGUOUS] '{input}' is not a learned key and was read as a file name. \
                     Use --key <KEY> or --file <PATH> to be explicit."
                )
            });
            (key, note, hint)
        }
    };
    let explanation: Vec<String> = [note, hint].into_iter().flatten().collect();
    let nothing_matched = |routes: &Routes| match target {
        Some(target) if routes.projects.contains_key(&key) => format!(
            "[FORGET] Nothing matched: project '{key}' has no destination {}",
            target.display()
        ),
        _ => format!("[FORGET] Nothing matched: there is no project '{key}'"),
    };
    let Some(listed) = removal(&routes, &key, target) else {
        for line in &explanation {
            writeln!(prompt.err, "{line}")?;
        }
        writeln!(prompt.err, "{}", nothing_matched(&routes))?;
        return Ok(());
    };

    if !args.yes {
        if !prompt.is_tty {
            let mut message = "Confirmation requires an interactive terminal or --yes (-y); \
                               nothing was removed"
                .to_owned();
            for line in &explanation {
                message.push('\n');
                message.push_str(line);
            }
            bail!(message);
        }
        for line in &explanation {
            writeln!(prompt.err, "{line}")?;
        }
        let scope = if target.is_some() {
            "only the --target destination of"
        } else {
            "the whole"
        };
        writeln!(
            prompt.err,
            "[FORGET] This removes {scope} project '{key}' (destinations: {}):",
            listed.len()
        )?;
        write_paths(&mut prompt.err, &listed)?;
        if target.is_some() && listed.len() == routes.projects[&key].len() {
            writeln!(
                prompt.err,
                "[FORGET] No destinations would be left, so the project is removed too."
            )?;
        }
        if !prompt.confirm("Proceed?")? {
            bail!("Aborted; nothing was removed");
        }
    }

    let removed = store.try_update(|routes| {
        let Some(paths) = removal(routes, &key, target) else {
            return Ok((Err(nothing_matched(routes)), false));
        };
        // What was confirmed must still be what gets removed; the order may differ.
        if !args.yes
            && (paths.len() != listed.len() || !paths.iter().all(|path| listed.contains(path)))
        {
            bail!("Project '{key}' changed meanwhile; nothing was removed, try again");
        }
        let project_removed = match (target, routes.projects.get_mut(&key)) {
            (Some(target), Some(entries)) => {
                entries.retain(|entry| !paths_equal(&entry.path, target));
                entries.is_empty()
            }
            _ => true,
        };
        if project_removed {
            routes.projects.remove(&key);
        }
        Ok((Ok((paths, project_removed)), true))
    })?;
    let (paths, project_removed) = match removed {
        Ok(removed) => removed,
        Err(message) => {
            writeln!(prompt.err, "{message}")?;
            return Ok(());
        }
    };
    if args.quiet {
        return Ok(());
    }
    // An interactive user has already read the explanation.
    if args.yes {
        for line in &explanation {
            writeln!(prompt.err, "{line}")?;
        }
    }
    let from = if target.is_some() {
        "From project"
    } else {
        "Project"
    };
    writeln!(
        prompt.err,
        "[FORGOT] {from} '{key}' (destinations: {}):",
        paths.len()
    )?;
    write_paths(&mut prompt.err, &paths)?;
    if target.is_some() && project_removed {
        writeln!(
            prompt.err,
            "[FORGOT] Project '{key}' had no destinations left and was removed"
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routes(keys: &[&str]) -> Routes {
        let mut routes = Routes::default();
        for key in keys {
            routes.projects.insert((*key).to_owned(), Vec::new());
        }
        routes
    }

    #[test]
    fn lookups_prefer_literal_keys_then_derive_from_missing_files() {
        let config = NormalizerConfig::default();
        let routes = routes(&["app", "app.v2", "project"]);
        for (input, expected) in [
            ("app.v2", Some("app.v2")),
            ("app.zip", Some("app")),
            ("project-2026-12-05.zip", Some("project")),
            ("no/such/dir/project-2026-12-05.tar.gz", Some("project")),
            ("unknown.zip", None),
            ("", None),
        ] {
            assert_eq!(
                find(&routes, input, &config).as_deref(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn new_targets_are_normalized_only_when_they_look_like_files() {
        let config = NormalizerConfig::default();
        let routes = routes(&["app.v2"]);
        for (input, expected) in [
            ("app.v2", "app.v2"),
            ("project-2026", "project-2026"),
            ("2026-12-05_project", "2026-12-05_project"),
            ("project-2026-12-05.zip", "project"),
            ("some/project-2026-12-05", "project"),
        ] {
            assert_eq!(
                resolve_target(&routes, Input::Positional(input), &config)
                    .unwrap()
                    .key,
                expected,
                "{input}"
            );
        }
        assert!(resolve_target(&routes, Input::Positional("  "), &config).is_err());
    }

    use crate::cli::{Cli, Commands};
    use clap::Parser;
    use std::{
        fs,
        io::{BufReader, Read},
        time::{SystemTime, UNIX_EPOCH},
    };

    /// Answers a prompt after running `meanwhile`, as another process would while we wait.
    struct Answer<F: FnMut()> {
        text: &'static [u8],
        meanwhile: F,
    }

    impl<F: FnMut()> Read for Answer<F> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            (self.meanwhile)();
            self.text.read(buffer)
        }
    }

    /// A temporary directory, removed on drop so that failed assertions do not leak it.
    struct TempDir {
        dir: PathBuf,
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn sandbox(name: &str) -> (TempDir, Store) {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-prompt-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::for_test(dir.clone());
        let guard = TempDir { dir };
        store
            .update(|routes| store::remember(routes, "app", Path::new("one"), false))
            .unwrap();
        (guard, store)
    }

    /// Runs `clone` or `forget` at an interactive prompt, returning the diagnostics.
    fn interact(
        store: &Store,
        args: &[&str],
        answer: &'static str,
        meanwhile: impl FnMut(),
    ) -> (Result<()>, String) {
        let config = NormalizerConfig::default();
        let mut prompt = Prompt {
            is_tty: true,
            reader: BufReader::new(Answer {
                text: answer.as_bytes(),
                meanwhile,
            }),
            err: Vec::new(),
        };
        let result = match Cli::try_parse_from(args).unwrap().command {
            Some(Commands::Clone(args)) => {
                clone(&args, &config, store, &mut Vec::new(), &mut prompt)
            }
            Some(Commands::Forget(args)) => forget(&args, &config, store, &mut prompt),
            _ => panic!("expected clone or forget"),
        };
        (result, String::from_utf8(prompt.err).unwrap())
    }

    #[test]
    fn declining_leaves_routes_untouched() {
        let (_dir, store) = sandbox("decline");
        let original = fs::read(store.path()).unwrap();
        for args in [
            &["fcp", "forget", "app"][..],
            &["fcp", "clone", "app.v9", "copy"],
        ] {
            for answer in ["n\n", "\n", ""] {
                let (result, err) = interact(&store, args, answer, || {});
                let error = result.unwrap_err().to_string();
                assert!(error.contains("Aborted"), "{error}");
                assert!(err.contains("[y/N]"), "{err}");
                assert_eq!(fs::read(store.path()).unwrap(), original);
            }
        }
    }

    #[test]
    fn accepting_applies_the_listed_change() {
        let (_dir, store) = sandbox("accept");
        let (result, err) = interact(&store, &["fcp", "clone", "app.v9", "copy"], "y\n", || {});
        result.unwrap();
        assert!(err.contains("Clone 'app' into 'copy'? [y/N]"), "{err}");
        let (result, err) = interact(&store, &["fcp", "forget", "app.v9"], "YES\n", || {});
        result.unwrap();
        for expected in [
            "resolved to project 'app'",
            "--key <KEY>",
            "the whole project 'app'",
            "Proceed? [y/N]",
            "[FORGOT] Project 'app' (destinations: 1):\n  one\n",
        ] {
            assert!(err.contains(expected), "{expected}\n{err}");
        }
        let routes = store.read().unwrap();
        assert_eq!(routes.projects.keys().collect::<Vec<_>>(), ["copy"]);
    }

    #[test]
    fn changes_made_while_prompting_are_not_overwritten() {
        let (_dir, store) = sandbox("concurrent");
        // Updating from inside the prompt would deadlock if the lock were held.
        let (result, _) = interact(&store, &["fcp", "forget", "app"], "y\n", || {
            store
                .update(|routes| store::remember(routes, "app", Path::new("two"), false))
                .unwrap();
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("changed meanwhile")
        );
        assert_eq!(store.read().unwrap().projects["app"].len(), 2);

        let (result, _) = interact(&store, &["fcp", "clone", "app.v9", "copy"], "y\n", || {
            store
                .update(|routes| store::remember(routes, "app.v9", Path::new("three"), false))
                .unwrap();
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("changed meanwhile")
        );
        assert!(!store.read().unwrap().projects.contains_key("copy"));

        let (result, err) = interact(&store, &["fcp", "forget", "--key", "app"], "y\n", || {
            store
                .update(|routes| routes.projects.remove("app"))
                .unwrap();
        });
        result.unwrap();
        assert!(err.contains("Nothing matched"), "{err}");
        assert!(!err.contains("[FORGOT]"), "{err}");
    }
}
