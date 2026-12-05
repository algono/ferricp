use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct NormalizerConfig {
    pub strip_dates: bool,
    pub strip_semver: bool,
    pub strip_duplicates: bool,
    pub strip_git_hashes: bool,
}

impl Default for NormalizerConfig {
    fn default() -> Self {
        Self {
            strip_dates: true,
            strip_semver: true,
            strip_duplicates: true,
            strip_git_hashes: false,
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub normalizer: NormalizerConfig,
}

pub fn config_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("Could not determine the configuration directory")?
        .join("ferricp")
        .join("config.toml"))
}

pub fn load() -> Result<Config> {
    let path = config_path()?;
    let parent = path.parent().context("Invalid configuration path")?;
    fs::create_dir_all(parent)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("config.lock"))?;
    lock.lock().context("Could not lock configuration")?;
    if !path.exists() {
        let contents = toml::to_string_pretty(&Config::default())?;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(contents.as_bytes())
                    .with_context(|| format!("Could not write {}", path.display()))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| format!("Could not create {}", path.display()));
            }
        }
    }
    let contents =
        fs::read_to_string(&path).with_context(|| format!("Could not read {}", path.display()))?;
    toml::from_str(&contents)
        .with_context(|| format!("Invalid configuration in {}", path.display()))
}
