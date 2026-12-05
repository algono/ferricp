# ferricp

`ferricp` (`fcp`) learns where you copy project files and repeats those copies.
Routes are local to each machine; Windows Explorer integration is optional.
Rust 1.89 or newer is required.

## Install

```text
cargo install --path .
```

Both `ferricp` and `fcp` are installed. For Scoop, customize the version,
release URL, and SHA-256 hash in the `ferricp.json` template, then add it to
your bucket. The release archive must contain both executables at its root.

## Usage

```text
fcp my-project-2026-12-05.zip --to W:\Backups --to Z:\Archives
fcp my-project-2026-12-06.zip
fcp send my-project.zip --key custom-project
garc | fcp
fcp list
fcp list my-project
fcp forget my-project --target W:\Backups
fcp forget my-project
```

Piped input contains one file path per line. Directories are rejected. Targets
are remembered by normalized filename, and each accessible target receives an
atomic replacement. Unreachable targets are skipped with a warning.

On Windows, run `fcp install-menu` to add per-user Explorer menu entries. Copy
files in Explorer, then right-click a destination folder's background and
choose **Paste and remember (ferricp)**; `Shift+F10` then `P` invokes the
English menu accelerator when the background is focused. Right-click a file
and choose **Distribute to remembered targets (ferricp)** to send it again.
Labels follow the OS language (English or Spanish); use `--lang en` or
`--lang es` to override. `--classic-win11` enables the classic Windows 11
context menu for the current user; restart Explorer afterward. Run
`fcp uninstall-menu` to remove the entries and the classic-menu setting.

Configuration is created at `<config_dir>/ferricp/config.toml`:

```toml
[normalizer]
strip_dates = true
strip_semver = true
strip_duplicates = true
strip_git_hashes = false
```

Override any rule for one command with, for example, `--strip-git-hashes` or
`--no-strip-dates`. All four rules have `--strip-*` and `--no-strip-*` forms.
`--key NAME` bypasses filename normalization. Routes are stored in
`<data_local_dir>/ferricp/routes.json`; its optional `global_targets` array
contains paths used for every project:

```json
{
  "projects": {},
  "global_targets": ["W:\\SharedBackups"]
}
```

Edit the database only while no ferricp process is running. Route updates use
an exclusive lock and atomic replacement. The list command orders learned
destinations by usage and recency and checks availability with a 1.5-second
timeout per destination.
