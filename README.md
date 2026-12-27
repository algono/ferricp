# ferricp

`ferricp` (`fcp`) learns where you copy project files and repeats those copies. Routes are local to each machine, making it a natural companion for tools like [`garc`](https://github.com/algono/garc) when backing up archives to multiple destinations.

## Features

- **Learned routing:** Remembers destination paths by normalized filename and orders them by usage and recency.
- **Safe, atomic copies:** Uses an exclusive lock for route updates and atomic replacement on each accessible destination, skipping unreachable targets with a warning.
- **Pipeline-ready:** Reads one file path per line from `stdin` (rejecting directories), so you can pipe output directly from tools like `garc | fcp`.
- **Configurable normalization:** Strips dates, semver, duplicate markers, and optionally git hashes, with per-command overrides (`--strip-*` / `--no-strip-*`) or explicit keys.
- **Fast route inspection:** Lists learned routes immediately without network/filesystem probes (opt-in via `--check` / `-c`) and locates or opens `routes.json` (`fcp routes`) and `config.toml` (`fcp config`) cross-platform.
- **Optional Windows Explorer integration:** Adds per-user context menu entries (English or Spanish) to paste-and-remember and redistribute files.
- **WSL progress fallback:** Supports opt-in progress output on non-terminal `stderr` for large files via `FERRICP_FORCE_PROGRESS=1`.

## Usage

```powershell
# Copy a file and teach ferricp its destinations
fcp my-project-2026-12-05.zip --to W:\Backups --to Z:\Archives

# Repeat the copy for a newer file matching the same normalized project key
fcp my-project-2026-12-06.zip

# Override filename normalization with an explicit key
fcp send my-project.zip --key custom-project

# Preview the key and destination files without writing anything
fcp my-project.zip --dry-run
fcp send my-project.zip -n --to W:\Backups

# Pipe generated archive paths directly from garc
garc | fcp

# List learned routes (instant by default; pass --check / -c to probe availability)
fcp list
fcp list my-project
fcp list --check

# Copy a project's destinations to another project (see below)
fcp clone my-project other-project
fcp clone my-project-2026-12-05.zip other-project --dry-run
fcp clone --source-file my-project-2026-12-05.zip --target-key other-project.v2

# Print or open the resolved routes.json path
fcp routes
fcp routes --open

# Print or open the resolved config.toml path
fcp config
fcp config --open

# Forget a single destination or an entire project (lists it and asks first)
fcp forget my-project --target W:\Backups
fcp forget my-project

# Skip the confirmation; add -q to also silence the report
fcp forget --key my-project -y
```

Piped input expects one file path per line; directories are rejected. Each accessible target receives an atomic replacement, and unreachable targets are skipped with a warning.
Dry-run (`-n`) supports the same input, normalization and destination options, includes global targets, and reports when none match. It does not create configuration, lock or route files, update routes, or copy files.

To troubleshoot, add `--debug` to `fcp`, `fcp send`, `fcp paste-remember` or `fcp clone`. It prints to `stderr` the configuration and route paths, project keys, why a destination is unavailable, temporary and final file paths, the progress decision and, on Windows, replacement retries.

### Project keys, file names and cloning

`list`, `forget` and `clone` accept a project key or a file name/path, which does not need to exist. An exact key wins (so `app.v2` works); otherwise the key is derived from the argument using your normalization settings. Note that if there is no `app.v2` project, `app.v2` is read as a file name and matches `app`; `forget` and `clone` point this out, and ask before acting on it (unless `forget` is given `--yes`, or `clone` finds a [file with that name](#cloning)).

To say exactly what you mean, use these flags instead of the positional argument. A `*-key` flag takes the key literally; a `*-file` flag always derives it from the file name or path.

| Command | Literal key | Derived from a file |
| :--- | :--- | :--- |
| `forget` | `--key KEY` | `--file PATH` |
| `clone` (source) | `--source-key KEY` | `--source-file PATH` |
| `clone` (target) | `--target-key KEY` | `--target-file PATH` |

#### Cloning

`fcp clone <source> <target>` copies the source's destinations, including their usage statistics, to the target. It is a one-time independent copy, not an alias: later changes to the source do not propagate. A new positional `<target>` is normalized only if it has a path separator or an extension, or names an existing file; use `--target-key` to set an exact key such as `app.v3`. When one side is given by a flag, the single positional argument is the other side.

`clone` asks for `[y/N]` confirmation when a positional argument without a path separator (`/` or `\`) is normalized into a different key, such as `app.v2` or `app-2026-12-05.zip` becoming `app`. Without an interactive terminal it fails without writing, so scripts should use the flags above. `--dry-run` (`-n`) never prompts and prints the warning to `stderr`. Nothing is asked when source and target are the same project, since nothing would be written.

If such an argument names an existing file in the current directory (e.g., after tab completion), `clone` reads it as a file without asking, even without a terminal, and reports the derived key on `stderr`; use `--source-key` or `--target-key` to give a literal key instead. A learned key still wins over a file of the same name.

An existing target is left alone unless you pass `--merge` (add the missing destinations) or `--force` (replace them all). `clone` also supports `--debug` and the normalization flags below.

#### Forgetting

`fcp forget` lists the project and the destinations it would remove (only the matching one with `--target DIR`), then asks for `[y/N]` confirmation. Removing a project's last destination removes the project too.

- **`--yes` (`-y`):** Skips the confirmation, and is required without an interactive terminal. What was removed is still printed to `stderr`.
- **`--quiet` (`-q`):** Does not print what was removed; only accepted together with `--yes`.

If nothing matches, `forget` says so on `stderr`, does not prompt and exits successfully. Declining the confirmation exits with an error. `forget` also accepts the normalization flags below.

### Configuration & normalization

Configuration is created at `<config_dir>/ferricp/config.toml`:

```toml
[normalizer]
strip_dates = true
strip_semver = true
strip_duplicates = true
strip_git_hashes = false
```

- **`fcp config`:** Prints the resolved `config.toml` path without creating or reading the file, even if it is missing or invalid.
- **`fcp config --open` (`-o`):** Opens the configuration location using the same platform-specific behavior and parent-directory requirement as `fcp routes --open` below.

Override any rule for a single command using its `--strip-*` or `--no-strip-*` flag, or pass an explicit key to bypass filename normalization altogether (`--key NAME` for `send` and `paste-remember`; see above for `clone` and `forget`):

| Config key | Default | CLI override flags |
| :--- | :--- | :--- |
| `strip_dates` | `true` | `--strip-dates` / `--no-strip-dates` |
| `strip_semver` | `true` | `--strip-semver` / `--no-strip-semver` |
| `strip_duplicates` | `true` | `--strip-duplicates` / `--no-strip-duplicates` |
| `strip_git_hashes` | `false` | `--strip-git-hashes` / `--no-strip-git-hashes` |

### Route database & listing

Routes are stored in `<data_local_dir>/ferricp/routes.json`. Its optional `global_targets` array defines destinations used for every project:

```json
{
  "projects": {},
  "global_targets": ["W:\\SharedBackups"]
}
```

Edit `routes.json` only while no `ferricp` process is running. Route updates use an exclusive lock and atomic replacement.

- **`fcp list [key]`:** Orders learned destinations by usage and recency without checking availability by default. Pass `--check` (or `-c`) to probe unique displayed destinations concurrently, with a 1.5-second timeout per destination.
- **`fcp routes`:** Prints the resolved `routes.json` path, even if the file does not exist yet.
- **`fcp routes --open` (`-o`):** Opens the database location. Windows Explorer selects the file and macOS Finder reveals it when it exists; otherwise they open its parent directory. On Linux and other Unix systems, `xdg-open` is invoked from `PATH` on the containing directory rather than highlighting the file, bypassing shell functions and aliases. The parent directory must exist when the file is absent.

### Windows Explorer integration

Run `fcp install-menu` on Windows to add per-user Explorer context menu entries:

- Copy files in Explorer, right-click a destination folder's background, and choose **Paste and remember (ferricp)** (`Shift+F10` then `P` invokes the English menu accelerator when the background is focused).
- Right-click a file and choose **Distribute to remembered targets (ferricp)** to send it again.

Labels follow the OS language (English or Spanish); pass `--lang en` or `--lang es` to override. `--classic-win11` enables the classic Windows 11 context menu for the current user (restart Explorer afterward). Run `fcp uninstall-menu` to remove the entries and the classic-menu setting.

### Progress under WSL interop

When running `ferricp.exe` under WSL interop, set `FERRICP_FORCE_PROGRESS=1` to opt in to progress output on non-terminal `stderr` for files larger than 1 MiB (other values leave piped `stderr` unchanged).
Use `--debug` to print the progress decision, terminal detection, file size, and raw environment value to `stderr`.

Pass it only to `ferricp.exe` via `WSLENV` so it does not affect other Windows executables:

```sh
FERRICP_FORCE_PROGRESS=1 WSLENV="${WSLENV:+$WSLENV:}FERRICP_FORCE_PROGRESS" ferricp.exe ...
```

If you prefer to export it globally in your shell config without duplicating entries on reload:

```sh
export FERRICP_FORCE_PROGRESS=1
case ":${WSLENV:-}:" in
  *:FERRICP_FORCE_PROGRESS:*|*:FERRICP_FORCE_PROGRESS/*:*) ;;
  *) export WSLENV="${WSLENV:+$WSLENV:}FERRICP_FORCE_PROGRESS" ;;
esac
```

### Shell completions

Generate completions for the binary name you use (`fcp` or `ferricp`):

```powershell
# Add to your PowerShell profile
fcp completions powershell | Out-String | Invoke-Expression
```

```bash
# Add to ~/.bashrc
eval "$(fcp completions bash)"
```

```zsh
# Add to ~/.zshrc (after compinit)
source <(fcp completions zsh)
```

## Installation

Every installation method provides both `ferricp` and the `fcp` shorthand. `ferricp` is a standalone compiled binary with no runtime dependencies.

### Windows

#### Using Scoop

If you use [Scoop](https://scoop.sh/), you can install `ferricp` directly from the `algono` bucket:

```powershell
scoop bucket add algono https://github.com/algono/scoop-algono
scoop install algono/ferricp
```

#### Manual install

Download the latest Windows archive from [GitHub Releases](https://github.com/algono/ferricp/releases) and extract both `ferricp.exe` and `fcp.exe` (located at the archive root) into a directory included in your `PATH`.

### Linux, macOS, and WSL

#### Using Nix (Flakes)

If you use [Nix](https://nixos.org/) with Flakes enabled, you can install `ferricp` directly from this repository. On `x86_64-linux` and `aarch64-linux` (e.g., Raspberry Pi 5 with a 64-bit OS), the default package downloads the prebuilt static binary from GitHub Releases (no Rust toolchain required). The `aarch64-linux` binary starts with the v0.3.1 release; on older releases and on `aarch64-darwin`, it falls back to building from source, fetching the Rust toolchain and crate dependencies on the first build.

```bash
# Install into your user profile (prebuilt binary on Linux)
nix profile add github:algono/ferricp

# Or run directly without installing
nix run github:algono/ferricp

# Build from source instead (e.g., to track the latest main commit)
nix profile add github:algono/ferricp#source
nix run github:algono/ferricp#source
```

To update later:

```bash
nix profile upgrade ferricp
```

#### Manual install

On Linux (and WSL), download `ferricp-<version>-linux-<arch>.tar.gz` from [GitHub Releases](https://github.com/algono/ferricp/releases), where `<arch>` is `x86_64` or `aarch64` (Raspberry Pi 5 with a 64-bit OS; available starting from v0.3.1), and extract `ferricp` and `fcp` (located at the archive root alongside the license files) into a directory on your `PATH` (e.g., `~/.local/bin` or `/usr/local/bin`):

```bash
mkdir -p ~/.local/bin
tar -xzf ferricp-<version>-linux-<arch>.tar.gz -C ~/.local/bin ferricp fcp
chmod +x ~/.local/bin/ferricp ~/.local/bin/fcp
```

The Linux release binaries are statically linked against `musl`, so they work across distributions without extra runtime libraries. For other Linux architectures or macOS, install via Nix or Cargo.

### From source (Cargo)

*Requires Rust 1.89 or newer.*

On any platform with a Rust toolchain installed, you can build and install both `ferricp` and `fcp` with Cargo:

```sh
# Directly from GitHub
cargo install --git https://github.com/algono/ferricp

# Or from a local clone
cargo install --path .
```

## Development

### Releasing

#### Interactive (one step)

**Bash / Zsh (Linux, WSL, macOS):**

```bash
bash -euo pipefail <<'EOF'
[ "$(git branch --show-current)" = "main" ] || { echo "Switch to main first." >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "Working tree is not clean." >&2; exit 1; }
git pull --ff-only origin main

cur="$(awk '
  /^\[/ { in_pkg = ($0 ~ /^\[package\][[:space:]]*$/) }
  in_pkg && /^version[[:space:]]*=[[:space:]]*"[^"]+"/ {
    line = $0
    sub(/^version[[:space:]]*=[[:space:]]*"/, "", line)
    sub(/".*$/, "", line)
    print line
    found = 1
    exit
  }
  in_pkg && raw == "" && /^version([[:space:]]*=|\.)/ {
    raw = $0
    sub(/\r$/, "", raw)
  }
  END {
    if (!found) {
      if (raw != "") print "Unsupported version line: " raw > "/dev/stderr"
      exit 1
    }
  }
' Cargo.toml)" || { echo "Could not read [package] version from Cargo.toml." >&2; exit 1; }

if [[ "$cur" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  next="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}.$((10#${BASH_REMATCH[3]} + 1))"
  printf 'Version (current: %s, leave empty for %s): ' "$cur" "$next"
else
  next=""
  printf 'Could not deduce next version from "%s".\n' "$cur" >&2
  printf 'Version (current: %s, enter X.Y.Z): ' "$cur"
fi
read -r v </dev/tty
v="${v#"${v%%[![:space:]]*}"}"
v="${v%"${v##*[![:space:]]}"}"
v="${v:-$next}"
[ -n "$v" ] || { echo "No version entered." >&2; exit 1; }
[[ "$v" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version: $v (expected X.Y.Z)" >&2; exit 1; }
[ "$v" != "$cur" ] || { echo "Cargo.toml is already at version $v." >&2; exit 1; }
[ -z "$(git tag -l "v$v")" ] || { echo "Tag v$v already exists locally." >&2; exit 1; }

printf 'Release v%s (from %s) on main? [y/N]: ' "$v" "$cur"
read -r ok </dev/tty
[[ "$ok" =~ ^[yY]$ ]] || { echo "Aborted."; exit 1; }

tmp="$(mktemp ./Cargo.toml.XXXXXX)"
trap 'rm -f "$tmp"' EXIT
awk -v v="$v" '
  /^\[/ { in_pkg = ($0 ~ /^\[package\][[:space:]]*$/) }
  in_pkg && !done && /^version[[:space:]]*=[[:space:]]*"[^"]+"/ {
    sub(/"[^"]*"/, "\"" v "\"")
    done = 1
  }
  { print }
  END { if (!done) exit 1 }
' Cargo.toml >"$tmp"
cat "$tmp" > Cargo.toml
rm -f "$tmp"

if git diff --quiet Cargo.toml; then
  echo "Cargo.toml is already at version $v." >&2
  exit 1
fi

cargo check
git add Cargo.toml Cargo.lock
git commit -m "chore(release): bump version to $v"
git push origin main
git tag "v$v"
git push origin "v$v"
EOF
```

**PowerShell (`pwsh`):**

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $PSNativeCommandUseErrorActionPreference = $false
    if ((git branch --show-current) -ne 'main') { throw 'Switch to main first.' }
    if (git status --porcelain) { throw 'Working tree is not clean.' }
    git pull --ff-only origin main
    if ($LASTEXITCODE -ne 0) { throw 'git pull failed.' }

    $cargoToml = (Resolve-Path 'Cargo.toml').ProviderPath
    $toml = [System.IO.File]::ReadAllText($cargoToml)
    $rx = [regex]'(?m)(^\[package\][ \t]*\r?\n(?:^(?!\[).*\r?\n)*?^version[ \t]*=[ \t]*")([^"]+)(")'
    $m = $rx.Match($toml)
    if (-not $m.Success) {
        $rawRx = [regex]'(?m)^\[package\][ \t]*\r?\n(?:^(?!\[).*\r?\n)*?(^version(?:[ \t]*=|\.).*)'
        $rm = $rawRx.Match($toml)
        if ($rm.Success) {
            throw "Unsupported version line in [package]: $($rm.Groups[1].Value.TrimEnd("`r"))"
        }
        throw 'Could not find [package] version in Cargo.toml.'
    }
    $cur = $m.Groups[2].Value
    $next = $null
    if ($cur -match '^(\d+)\.(\d+)\.(\d+)$') {
        $next = '{0}.{1}.{2}' -f [int]$Matches[1], [int]$Matches[2], ([int]$Matches[3] + 1)
        $raw = Read-Host "Version (current: $cur, leave empty for $next)"
    } else {
        Write-Warning "Could not deduce next version from '$cur'."
        $raw = Read-Host "Version (current: $cur, enter X.Y.Z)"
    }
    if ($null -eq $raw) { throw 'Aborted (no input).' }
    $inputVer = $raw.Trim()
    $v = if ([string]::IsNullOrEmpty($inputVer)) { $next } else { $inputVer }
    if ([string]::IsNullOrEmpty($v)) { throw 'No version entered.' }
    if ($v -notmatch '^\d+\.\d+\.\d+$') { throw "Invalid version: $v (expected X.Y.Z)" }
    if ($v -eq $cur) { throw "Cargo.toml is already at version $v." }
    if (git tag -l "v$v") { throw "Tag v$v already exists locally." }

    $ok = Read-Host "Release v$v (from $cur) on main? [y/N]"
    if ($ok -notmatch '^[yY]$') { Write-Host 'Aborted.'; return }

    $updated = $rx.Replace($toml, "`${1}$v`${3}", 1)
    if ($updated -eq $toml) { throw "Cargo.toml is already at version $v." }
    [System.IO.File]::WriteAllText($cargoToml, $updated, [System.Text.UTF8Encoding]::new($false))

    cargo check
    if ($LASTEXITCODE -ne 0) { throw 'cargo check failed.' }
    git add Cargo.toml Cargo.lock
    if ($LASTEXITCODE -ne 0) { throw 'git add failed.' }
    git commit -m "chore(release): bump version to $v"
    if ($LASTEXITCODE -ne 0) { throw 'git commit failed.' }
    git push origin main
    if ($LASTEXITCODE -ne 0) { throw 'git push main failed.' }
    git tag "v$v"
    if ($LASTEXITCODE -ne 0) { throw 'git tag failed.' }
    git push origin "v$v"
    if ($LASTEXITCODE -ne 0) { throw 'git push tag failed.' }
}
```

#### Manual

1. Bump `version` in `Cargo.toml`, sync `Cargo.lock` with `cargo check`, commit both files, and push to `main`:

```bash
git add Cargo.toml Cargo.lock
git commit -m "chore(release): bump version to X.Y.Z"
git push origin main
```

2. Create and push a matching `v*` tag to trigger the release workflow:

```bash
git tag vX.Y.Z
git push origin vX.Y.Z
```

The workflow builds and publishes both the Windows `x86_64` ZIP (`ferricp-<version>-windows-x86_64.zip`) and the static Linux `x86_64` and `aarch64` tarballs (`ferricp-<version>-linux-<arch>.tar.gz`, compiled with `musl`), along with their `.sha256` checksum files. Once published, it automatically updates `releaseVersion` and both Linux SRI hashes in `flake.nix` on `main` (pull afterwards). `flake.lock` only pins `nixpkgs` and does not need to be updated for releases.

### Updating your Scoop bucket

If you maintain a Scoop bucket (such as [scoop-algono](https://github.com/algono/scoop-algono)):

> [!IMPORTANT]
> Wait until the release workflow has completed before updating your bucket. The workflow publishes the new release archives (including the Windows ZIP) and their SHA-256 checksum files on the Releases page of this repository.

1. **Only if you haven't already**, add `ferricp.json` to your bucket repository in `bucket/ferricp.json`.
2. Trigger the Excavate workflow to update `version`, `url`, and `hash` in `bucket/ferricp.json` automatically.

## License

Licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option.