# ferricp

`ferricp` (`fcp`) learns where you copy project files and repeats those copies.
Routes are local to each machine; Windows Explorer integration is optional.
Rust 1.89 or newer is required.

## Install

```text
cargo install --path .
```

Both `ferricp` and `fcp` are installed. The Scoop manifest starts with a
placeholder version and hash; Excavate updates it after a release. Release
archives contain both executables at their root.

## Releasing

1. Bump `version` in `Cargo.toml`, sync `Cargo.lock` with `cargo check`, commit both files, and push to `main`:

```bash
git add Cargo.toml Cargo.lock
git commit -m "chore(release): bump version to X.Y.Z"
git push origin main
```

2. Create and push a matching `v*` tag to trigger the release workflow (which publishes the Windows ZIP and its SHA-256 file):

```bash
git tag vX.Y.Z
git push origin vX.Y.Z
```

### Updating your Scoop bucket

If you maintain a Scoop bucket (e.g. `scoop-algono` in my case), do the following:

> [!IMPORTANT]
> Wait until the release workflow has completed before updating your bucket. The workflow will publish a new ZIP and SHA-256 file on the Releases page of this repository.

1. **Only if you haven't already**, add `ferricp.json` to your bucket repository in `bucket/ferricp.json`.
2. Trigger the Excavate workflow to update `version`, `url`, and `hash` in `bucket/ferricp.json` automatically.

## Usage

```text
fcp my-project-2026-12-05.zip --to W:\Backups --to Z:\Archives
fcp my-project-2026-12-06.zip
fcp send my-project.zip --key custom-project
garc | fcp
fcp list
fcp list my-project
fcp list --check
fcp routes
fcp routes --open
fcp forget my-project --target W:\Backups
fcp forget my-project
```

Piped input contains one file path per line. Directories are rejected. Targets
are remembered by normalized filename, and each accessible target receives an
atomic replacement. Unreachable targets are skipped with a warning.

For progress when running the Windows executable under WSL interop, set
`FERRICP_FORCE_PROGRESS=1`. This opts in to progress on non-terminal stderr
for files larger than 1 MiB; other values leave piped stderr unchanged.
Pass the variable only to `ferricp.exe` via `WSLENV` so it does not affect
other Windows executables:

```sh
FERRICP_FORCE_PROGRESS=1 WSLENV="${WSLENV:+$WSLENV:}FERRICP_FORCE_PROGRESS" ferricp.exe ...
```

If you prefer to export it globally in your shell config without duplicating
entries on reload:

```sh
export FERRICP_FORCE_PROGRESS=1
case ":${WSLENV:-}:" in
  *:FERRICP_FORCE_PROGRESS:*|*:FERRICP_FORCE_PROGRESS/*:*) ;;
  *) export WSLENV="${WSLENV:+$WSLENV:}FERRICP_FORCE_PROGRESS" ;;
esac
```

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
destinations by usage and recency without checking their availability by
default. Pass `--check` (or `-c`) to check availability with a 1.5-second
timeout per destination.

Run `fcp routes` to print the resolved `routes.json` path, even if the file
does not exist. Use `fcp routes --open` (or `-o`) to open its location:
Windows Explorer selects the file and macOS Finder reveals it when it exists;
otherwise they open its parent directory. On Linux and other Unix systems,
`xdg-open` is invoked from `PATH` on the containing directory rather than
highlighting the file, bypassing shell functions and aliases. The parent
directory must exist when the file is absent.
