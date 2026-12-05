use crate::config::NormalizerConfig;
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::{path::Path, sync::OnceLock};

fn patterns() -> &'static [(Regex, usize)] {
    static PATTERNS: OnceLock<Vec<(Regex, usize)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let date = r"(?:\d{4}[-_.]\d{2}[-_.]\d{2}|\d{8}|\d{2}[-_.]\d{2}[-_.]\d{4})(?:[Tt _.-]?(?:\d{6}|\d{2}[-:]\d{2}[-:]\d{2}))?";
        let semver = r"v\d+\.\d+(?:\.\d+)?";
        let duplicate = r"(?:\s*\(\d+\)|\s*[-_]\s*(?:copy|copia))";
        let hash = r"[0-9a-f]{7,40}";
        [
            (format!(r"(?i)^{date}(?:[-_.\s]+|$)"), 0),
            (format!(r"(?i)(?:^|[-_.\s]+){date}$"), 0),
            (format!(r"(?i)^{semver}(?:[-_.\s]+|$)"), 1),
            (format!(r"(?i)(?:^|[-_.\s]+){semver}$"), 1),
            (format!(r"(?i){duplicate}$"), 2),
            (format!(r"(?i)^{hash}(?:[-_.\s]+|$)"), 3),
            (format!(r"(?i)(?:^|[-_.\s]+){hash}$"), 3),
        ]
        .into_iter()
        .map(|(pattern, kind)| (Regex::new(&pattern).expect("valid normalization regex"), kind))
        .collect()
    })
}

pub fn key(path: &Path, config: &NormalizerConfig, explicit: Option<&str>) -> Result<String> {
    if path.is_dir() {
        bail!("Input is a directory, not a file: {}", path.display());
    }
    if let Some(key) = explicit {
        if key.trim().is_empty() {
            bail!("The project key must not be empty");
        }
        return Ok(key.to_owned());
    }
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .with_context(|| format!("File name is not valid Unicode: {}", path.display()))?;
    let lower = filename.to_ascii_lowercase();
    let compound = [
        ".tar.gz",
        ".tar.bz2",
        ".tar.xz",
        ".tar.zst",
        ".tar.lz",
        ".tar.lzma",
    ];
    let stem = if let Some(ext) = compound.iter().find(|ext| lower.ends_with(**ext)) {
        &filename[..filename.len() - ext.len()]
    } else {
        Path::new(filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(filename)
    };
    if stem.is_empty() {
        bail!("Cannot derive a project key from {}", path.display());
    }
    let trim = |s: &str| {
        s.trim_matches(|c: char| c == '-' || c == '_' || c == '.' || c.is_whitespace())
            .to_owned()
    };
    let mut result = stem.to_owned();
    loop {
        let mut changed = false;
        for (regex, kind) in patterns() {
            let enabled = match kind {
                0 => config.strip_dates,
                1 => config.strip_semver,
                2 => config.strip_duplicates,
                3 => config.strip_git_hashes,
                _ => unreachable!(),
            };
            if !enabled {
                continue;
            }
            if let Some(matched) = regex.find(&result) {
                if *kind == 3 && !matched.as_str().chars().any(|c| c.is_ascii_digit()) {
                    continue;
                }
                result.replace_range(matched.range(), "");
                result = trim(&result);
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(if result.is_empty() {
        stem.to_owned()
    } else {
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn normalize(name: &str, config: &NormalizerConfig) -> String {
        key(Path::new(name), config, None).unwrap()
    }
    #[test]
    fn dates_versions_and_compound_extensions() {
        let c = NormalizerConfig::default();
        for name in [
            "my-web-project-2026-12-05.zip",
            "2026-12-05_my-web-project.zip",
            "20261205-161800_my-web-project-v1.2.zip",
            "my-web-project-05-12-2026T161800.tar.gz",
            "my-web-project-2026_12_05_16-18-00.7z",
            "v1.0.0_my-web-project.zip",
        ] {
            assert_eq!(normalize(name, &c), "my-web-project", "{name}");
        }
    }
    #[test]
    fn hashes_require_a_digit_and_are_opt_in() {
        let mut c = NormalizerConfig::default();
        assert_eq!(normalize("project-a1b2c3d.zip", &c), "project-a1b2c3d");
        c.strip_git_hashes = true;
        assert_eq!(normalize("project-2026-12-05-a1b2c3d.zip", &c), "project");
        assert_eq!(normalize("project-defaced.zip", &c), "project-defaced");
        assert_eq!(normalize("defaced-project.zip", &c), "defaced-project");
        assert_eq!(normalize("1234567-project.zip", &c), "project");
    }
    #[test]
    fn duplicates_overrides_and_empty_fallback() {
        let mut c = NormalizerConfig::default();
        for name in [
            "project (1).zip",
            "project - Copy.zip",
            "project - copia.zip",
        ] {
            assert_eq!(normalize(name, &c), "project");
        }
        assert_eq!(normalize("2026-12-05.zip", &c), "2026-12-05");
        c.strip_dates = false;
        c.strip_semver = false;
        c.strip_duplicates = false;
        assert_eq!(
            normalize("project-2026-12-05-v1.2 (1).zip", &c),
            "project-2026-12-05-v1.2 (1)"
        );
    }
}
