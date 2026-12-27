use crate::config::NormalizerConfig;
#[cfg(windows)]
use clap::ValueEnum;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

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

impl NormalizationArgs {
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

#[derive(Args)]
pub struct CloneArgs {
    /// Project key to copy from, or a file name/path it is derived from.
    pub source: String,
    /// Project key to copy to, or a file name/path to derive it from.
    ///
    /// An existing key is used as is. Otherwise, a value with a path separator or an extension,
    /// or naming an existing file, is normalized; use --key to keep such a value literal.
    #[arg(required_unless_present = "key", conflicts_with = "key")]
    pub target: Option<String>,
    /// Keep the target's destinations and add the missing ones from the source.
    #[arg(long, conflicts_with = "force")]
    pub merge: bool,
    /// Replace the target's destinations with the source's.
    #[arg(long)]
    pub force: bool,
    #[command(flatten)]
    pub normalization: NormalizationArgs,
    /// Show the keys and resulting destinations without writing.
    #[arg(short = 'n', long)]
    pub dry_run: bool,
    /// Print path and key resolution diagnostics to standard error.
    #[arg(long)]
    pub debug: bool,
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
    /// do not propagate to the target.
    Clone(CloneArgs),
    /// Forget a project or one of its destinations.
    Forget {
        /// Project key, or a file name/path it is derived from.
        key: String,
        #[arg(long, value_name = "DIR")]
        target: Option<PathBuf>,
    },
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
