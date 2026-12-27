use crate::config::NormalizerConfig;
#[cfg(windows)]
use clap::ValueEnum;
use clap::{ArgGroup, Args, CommandFactory, Parser, Subcommand, error::ErrorKind};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "ferricp",
    version,
    about = "Learn and repeat file copies to local and network destinations",
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    #[command(flatten)]
    pub send: SendArgs,
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Clone, Args)]
pub struct NormalizationArgs {
    /// Use an exact project key instead of deriving one from the filename.
    #[arg(long)]
    pub key: Option<String>,
    #[command(flatten)]
    pub strip: StripArgs,
}

impl NormalizationArgs {
    pub fn apply(&self, config: NormalizerConfig) -> NormalizerConfig {
        self.strip.apply(config)
    }
}

// A plain comment: clap would turn a doc comment here into the flattening command's help.
#[derive(Clone, Args)]
pub struct StripArgs {
    #[arg(long, conflicts_with = "no_strip_dates")]
    pub strip_dates: bool,
    #[arg(long, conflicts_with = "strip_dates")]
    pub no_strip_dates: bool,
    #[arg(long, conflicts_with = "no_strip_semver")]
    pub strip_semver: bool,
    #[arg(long, conflicts_with = "strip_semver")]
    pub no_strip_semver: bool,
    #[arg(long, conflicts_with = "no_strip_duplicates")]
    pub strip_duplicates: bool,
    #[arg(long, conflicts_with = "strip_duplicates")]
    pub no_strip_duplicates: bool,
    #[arg(long, conflicts_with = "no_strip_git_hashes")]
    pub strip_git_hashes: bool,
    #[arg(long, conflicts_with = "strip_git_hashes")]
    pub no_strip_git_hashes: bool,
}

impl StripArgs {
    pub fn apply(&self, mut config: NormalizerConfig) -> NormalizerConfig {
        fn choose(on: bool, off: bool) -> Option<bool> {
            if on {
                Some(true)
            } else if off {
                Some(false)
            } else {
                None
            }
        }
        if let Some(value) = choose(self.strip_dates, self.no_strip_dates) {
            config.strip_dates = value;
        }
        if let Some(value) = choose(self.strip_semver, self.no_strip_semver) {
            config.strip_semver = value;
        }
        if let Some(value) = choose(self.strip_duplicates, self.no_strip_duplicates) {
            config.strip_duplicates = value;
        }
        if let Some(value) = choose(self.strip_git_hashes, self.no_strip_git_hashes) {
            config.strip_git_hashes = value;
        }
        config
    }
}

#[derive(Args)]
pub struct SendArgs {
    /// File to distribute; omit to read paths from standard input.
    pub file: Option<PathBuf>,
    /// Add a destination directory (repeatable).
    #[arg(short, long, value_name = "DIR", num_args = 1..)]
    pub to: Vec<PathBuf>,
    #[command(flatten)]
    pub normalization: NormalizationArgs,
    /// Show the key and destinations without writing or copying.
    #[arg(short = 'n', long)]
    pub dry_run: bool,
    #[arg(long, hide = true)]
    pub pause_on_exit: bool,
    /// Print path, routing, progress and replacement diagnostics to standard error.
    #[arg(long)]
    pub debug: bool,
}

/// How the user named a project.
#[derive(Clone, Copy)]
pub enum Input<'a> {
    /// Positional value: a literal key, or a file name/path to derive one from.
    Positional(&'a str),
    /// A literal key.
    Key(&'a str),
    /// A file name or path to derive the key from.
    File(&'a Path),
}

#[derive(Args)]
pub struct CloneArgs {
    /// Project key to copy from, or a file name/path it is derived from.
    ///
    /// An exact key wins; otherwise the key is derived from the value. Deriving a different key
    /// from a value without a path separator asks for confirmation, unless it names an existing
    /// file in the current directory, which is only reported.
    #[arg(value_name = "SOURCE")]
    pub source: Option<String>,
    /// Project key to copy to, or a file name/path to derive it from.
    ///
    /// An existing key is used as is. Otherwise, a value with a path separator or an extension,
    /// or naming an existing file, is normalized; without a path separator, a normalization that
    /// changes the value asks for confirmation, unless it names an existing file in the current
    /// directory, which is only reported. With --source-key or --source-file, the only positional
    /// value is the target.
    #[arg(value_name = "TARGET")]
    pub target: Option<String>,
    /// Copy from exactly this project key, instead of <SOURCE>.
    #[arg(long, value_name = "KEY", conflicts_with = "source_file")]
    pub source_key: Option<String>,
    /// Copy from the key derived from this file name/path, instead of <SOURCE>.
    #[arg(long, value_name = "PATH")]
    pub source_file: Option<PathBuf>,
    /// Copy to exactly this project key, instead of <TARGET>.
    #[arg(long, value_name = "KEY", conflicts_with = "target_file")]
    pub target_key: Option<String>,
    /// Copy to the key derived from this file name/path, instead of <TARGET>.
    #[arg(long, value_name = "PATH")]
    pub target_file: Option<PathBuf>,
    /// Keep the target's destinations and add the missing ones from the source.
    #[arg(long, conflicts_with = "force")]
    pub merge: bool,
    /// Replace the target's destinations with the source's.
    #[arg(long)]
    pub force: bool,
    #[command(flatten)]
    pub strip: StripArgs,
    /// Show the keys and resulting destinations without writing or prompting.
    #[arg(short = 'n', long)]
    pub dry_run: bool,
    /// Print path and key resolution diagnostics to standard error.
    #[arg(long)]
    pub debug: bool,
}

impl CloneArgs {
    /// The source and target inputs. Positionals are assigned here rather than by clap, so that
    /// the only positional is the target when a flag already names the source.
    pub fn inputs(&self) -> Result<(Input<'_>, Input<'_>), clap::Error> {
        let mut positionals = [&self.source, &self.target]
            .into_iter()
            .filter_map(Option::as_deref);
        let source = match (&self.source_key, &self.source_file) {
            (Some(key), _) => Some(Input::Key(key)),
            (None, Some(file)) => Some(Input::File(file)),
            (None, None) => positionals.next().map(Input::Positional),
        };
        let target = match (&self.target_key, &self.target_file) {
            (Some(key), _) => Some(Input::Key(key)),
            (None, Some(file)) => Some(Input::File(file)),
            (None, None) => positionals.next().map(Input::Positional),
        };
        if positionals.next().is_some() {
            return Err(clone_error(
                ErrorKind::ArgumentConflict,
                "a positional <SOURCE> or <TARGET> cannot be used with the --source-key, \
                 --source-file, --target-key or --target-file that replaces it",
            ));
        }
        match (source, target) {
            (Some(source), Some(target)) => Ok((source, target)),
            (None, _) => Err(clone_error(
                ErrorKind::MissingRequiredArgument,
                "a source is required: <SOURCE>, --source-key or --source-file",
            )),
            (_, None) => Err(clone_error(
                ErrorKind::MissingRequiredArgument,
                "a target is required: <TARGET>, --target-key or --target-file",
            )),
        }
    }
}

/// A usage error reported like clap's own, with the usage of `clone` under the invoked name.
fn clone_error(kind: ErrorKind, message: &str) -> clap::Error {
    let mut cli = Cli::command();
    let program = std::env::args_os().next();
    if let Some(name) = program
        .as_deref()
        .and_then(|path| Path::new(path).file_name())
    {
        cli = cli.bin_name(name.to_string_lossy().into_owned());
    }
    // Building gives the subcommand its full name for the usage line.
    cli.build();
    cli.find_subcommand_mut("clone")
        .expect("clone is a subcommand")
        .error(kind, message)
}

#[derive(Args)]
#[command(group(ArgGroup::new("project").required(true).args(["input", "key", "file"])))]
pub struct ForgetArgs {
    /// Project key, or a file name/path it is derived from.
    #[arg(value_name = "KEY")]
    pub input: Option<String>,
    /// Forget exactly this project key.
    #[arg(long)]
    pub key: Option<String>,
    /// Forget the project derived from this file name/path, which does not need to exist.
    #[arg(long, value_name = "PATH")]
    pub file: Option<PathBuf>,
    /// Forget only this destination.
    #[arg(long, value_name = "DIR")]
    pub target: Option<PathBuf>,
    /// Remove without asking for confirmation.
    #[arg(short, long)]
    pub yes: bool,
    /// Do not print what was removed; requires --yes (-y).
    #[arg(short, long, requires = "yes")]
    pub quiet: bool,
    #[command(flatten)]
    pub strip: StripArgs,
}

impl ForgetArgs {
    pub fn project(&self) -> Input<'_> {
        match (&self.key, &self.file) {
            (Some(key), _) => Input::Key(key),
            (None, Some(file)) => Input::File(file),
            // The "project" group guarantees that one of the three is present.
            (None, None) => Input::Positional(self.input.as_deref().unwrap_or_default()),
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, ValueEnum)]
pub enum Language {
    En,
    Es,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Distribute a file to remembered destinations.
    Send(SendArgs),
    #[cfg(windows)]
    /// Copy files from the Windows clipboard and remember the destination.
    PasteRemember {
        target_dir: PathBuf,
        #[command(flatten)]
        normalization: NormalizationArgs,
        #[arg(long, hide = true)]
        pause_on_exit: bool,
        /// Print path, routing, progress and replacement diagnostics to standard error.
        #[arg(long)]
        debug: bool,
    },
    /// List learned routes.
    List {
        /// Project key, or a file name/path it is derived from.
        key: Option<String>,
        /// Check destination availability.
        #[arg(short, long)]
        check: bool,
    },
    /// Generate shell completions.
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Print or open the route database location.
    Routes {
        /// Open the route database location in the file manager.
        #[arg(short, long)]
        open: bool,
    },
    /// Print or open the configuration file location.
    Config {
        /// Open the configuration file location in the file manager.
        #[arg(short, long)]
        open: bool,
    },
    /// Copy a project's destinations to another project.
    ///
    /// The copy is an independent snapshot, not an alias: later changes to the source project
    /// do not propagate to the target. A positional argument without a path separator that is
    /// normalized into a different key asks for [y/N] confirmation, unless it names an existing
    /// file in the current directory, which is only reported.
    Clone(CloneArgs),
    /// Forget a project or one of its destinations.
    ///
    /// Lists what would be removed and asks for confirmation unless --yes (-y) is passed.
    Forget(ForgetArgs),
    #[cfg(windows)]
    /// Install Windows Explorer context-menu entries for the current user.
    InstallMenu {
        #[arg(long)]
        classic_win11: bool,
        #[arg(long, value_enum)]
        lang: Option<Language>,
    },
    #[cfg(windows)]
    /// Remove Windows Explorer context-menu entries.
    UninstallMenu,
}
