use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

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

pub fn load_read_only() -> Result<Config> {
    load_path_read_only(&config_path()?)
}

fn load_path_read_only(path: &Path) -> Result<Config> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => {
            return Err(error).with_context(|| format!("Could not read {}", path.display()));
        }
    };
    toml::from_str(&contents)
        .with_context(|| format!("Invalid configuration in {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_load_defaults_without_creating_config() {
        let path = std::env::temp_dir()
            .join(format!(
                "ferricp-config-read-only-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .join("config.toml");
        assert!(load_path_read_only(&path).unwrap().normalizer.strip_dates);
        assert!(!path.parent().unwrap().exists());
    }
}
