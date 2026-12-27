//! Project-key-or-file resolution and the `clone` command.

use crate::{
    cli::CloneArgs,
    config::NormalizerConfig,
    copier::paths_equal,
    normalizer,
    store::{self, Routes, Store, Target},
};
use anyhow::{Result, bail};
use std::{io::Write, path::Path};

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

/// Resolves the key to clone into, which may not exist yet, and describes how it was resolved.
fn target_key(
    routes: &Routes,
    input: &str,
    config: &NormalizerConfig,
) -> Result<(String, &'static str)> {
    if routes.projects.contains_key(input) {
        return Ok((input.to_owned(), "literal match"));
    }
    let path = Path::new(input);
    if input.contains(['/', '\\']) || path.extension().is_some() || path.is_file() {
        Ok((
            normalizer::key(path, config, None)?,
            "normalized from input path",
        ))
    } else {
        Ok((explicit_key(input, config)?, "literal key"))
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
fn apply(routes: &mut Routes, args: &CloneArgs, config: &NormalizerConfig) -> Result<(Plan, bool)> {
    let input = &args.source;
    let Some(source) = find(routes, input, config) else {
        bail!("No learned project matches source '{input}'; see `list` for the known keys");
    };
    if args.debug {
        let origin = if source == *input {
            "literal match"
        } else {
            "normalized from input path"
        };
        eprintln!("[debug clone] source input={input} key={source} ({origin})");
    }
    let (input, (target, origin)) = match (&args.normalization.key, &args.target) {
        (Some(key), _) => (key, (explicit_key(key, config)?, "explicit --key")),
        (None, Some(input)) => (input, target_key(routes, input, config)?),
        (None, None) => bail!("A target project is required"),
    };
    if args.debug {
        eprintln!("[debug clone] target input={input} key={target} ({origin})");
    }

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
) -> Result<()> {
    let config = args.normalization.apply(config.clone());
    if args.debug {
        crate::debug_paths(store)?;
    }
    let plan = if args.dry_run {
        apply(&mut store.read_only()?, args, &config)?.0
    } else {
        store.try_update(|routes| apply(routes, args, &config))?
    };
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
                target_key(&routes, input, &config).unwrap().0,
                expected,
                "{input}"
            );
        }
        assert!(target_key(&routes, "  ", &config).is_err());
    }
}
