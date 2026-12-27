use crate::copier::{paths_equal, replace_file};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Target {
    pub path: PathBuf,
    pub hits: u64,
    pub last_used: u64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Routes {
    pub projects: BTreeMap<String, Vec<Target>>,
    pub global_targets: Vec<PathBuf>,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    #[cfg(test)]
    pub fn for_test(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn new() -> Result<Self> {
        Ok(Self {
            dir: dirs::data_local_dir()
                .context("Could not determine the local data directory")?
                .join("ferricp"),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("routes.json")
    }

    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("routes.lock"))?;
        file.lock().context("Could not lock route database")?;
        Ok(file)
    }

    fn read_unlocked(&self) -> Result<Routes> {
        let path = self.path();
        match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)
                .with_context(|| format!("Invalid route database {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Routes::default()),
            Err(error) => Err(error).with_context(|| format!("Could not read {}", path.display())),
        }
    }

    fn write_unlocked(&self, routes: &Routes) -> Result<()> {
        let temp = self.dir.join(format!("routes.{}.tmp", std::process::id()));
        let destination = self.path();
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)
            .with_context(|| format!("Could not create {}", temp.display()))?;
        let result = (|| -> Result<()> {
            serde_json::to_writer_pretty(&mut file, routes)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            replace_file(&temp, &destination, false)
        })();
        if result.is_err()
            && let Err(error) = fs::remove_file(&temp)
        {
            eprintln!(
                "Could not remove temporary file {}: {error}",
                temp.display()
            );
        }
        result
    }

    pub fn read(&self) -> Result<Routes> {
        let _lock = self.lock()?;
        self.read_unlocked()
    }

    pub fn read_only(&self) -> Result<Routes> {
        self.read_unlocked()
    }

    pub fn update<T>(&self, f: impl FnOnce(&mut Routes) -> T) -> Result<T> {
        let _lock = self.lock()?;
        let mut routes = self.read_unlocked()?;
        let result = f(&mut routes);
        self.write_unlocked(&routes)?;
        Ok(result)
    }

    /// Like `update`, but writes only if `f` succeeds and reports a change.
    pub fn try_update<T>(&self, f: impl FnOnce(&mut Routes) -> Result<(T, bool)>) -> Result<T> {
        let _lock = self.lock()?;
        let mut routes = self.read_unlocked()?;
        let (result, changed) = f(&mut routes)?;
        if changed {
            self.write_unlocked(&routes)?;
        }
        Ok(result)
    }
}

pub fn remember(routes: &mut Routes, key: &str, path: &Path, used: bool) {
    let targets = routes.projects.entry(key.to_owned()).or_default();
    if let Some(target) = targets
        .iter_mut()
        .find(|target| paths_equal(&target.path, path))
    {
        if used {
            target.hits = target.hits.saturating_add(1);
            target.last_used = now();
        }
    } else {
        targets.push(Target {
            path: path.to_owned(),
            hits: u64::from(used),
            last_used: if used { now() } else { 0 },
        });
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn sorted_targets(targets: &[Target]) -> Vec<Target> {
    let mut result = targets.to_vec();
    let current = now();
    result.sort_by(|a, b| {
        let score = |target: &Target| {
            (target.hits as f64) / (1.0 + current.saturating_sub(target.last_used) as f64 / 86400.0)
        };
        score(b)
            .total_cmp(&score(a))
            .then_with(|| b.last_used.cmp(&a.last_used))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deduplicates_targets_and_increments_usage() {
        let mut routes = Routes::default();
        let path = std::path::absolute("backup").unwrap();
        remember(&mut routes, "project", &path, false);
        remember(&mut routes, "project", &path.join("."), true);
        assert_eq!(routes.projects["project"].len(), 1);
        assert_eq!(routes.projects["project"][0].hits, 1);
    }

    #[test]
    fn concurrent_updates_do_not_lose_routes() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-store-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let threads: Vec<_> = (0..12)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let store = Store::for_test(dir);
                    let path = std::path::absolute(format!("target-{i}")).unwrap();
                    store
                        .update(|routes| remember(routes, "project", &path, true))
                        .unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let routes = Store::for_test(dir.clone()).read().unwrap();
        assert_eq!(routes.projects["project"].len(), 12);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn process_lock_worker() {
        let Some(dir) = std::env::var_os("FERRICP_TEST_ROUTE_DIR") else {
            return;
        };
        let index = std::env::var("FERRICP_TEST_ROUTE_INDEX").unwrap();
        let store = Store::for_test(PathBuf::from(dir));
        let path = std::path::absolute(format!("worker-{index}")).unwrap();
        store
            .update(|routes| remember(routes, "project", &path, true))
            .unwrap();
    }

    #[test]
    fn concurrent_processes_do_not_lose_routes() {
        let dir = std::env::temp_dir().join(format!(
            "ferricp-process-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut children: Vec<_> = (0..12)
            .map(|i| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "store::tests::process_lock_worker"])
                    .env("FERRICP_TEST_ROUTE_DIR", &dir)
                    .env("FERRICP_TEST_ROUTE_INDEX", i.to_string())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for child in &mut children {
            assert!(child.wait().unwrap().success());
        }
        let routes = Store::for_test(dir.clone()).read().unwrap();
        assert_eq!(routes.projects["project"].len(), 12);
        fs::remove_dir_all(dir).unwrap();
    }
}
