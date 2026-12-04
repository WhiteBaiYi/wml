# WML (Command-Line Minecraft Launcher)

[简体中文](README.md) | [Changelog](CHANGELOG.md)

A fast, lightweight, cross-platform command-line Minecraft Java Edition launcher written in Rust (Edition 2021).

---

## Features

- **Cross-platform single binary**: Native support for Windows, Linux, and macOS using pure-Rust TLS (`rustls`) and compression crates — zero OpenSSL or OS-specific runtime dependencies.
- **Direct launching**: No `.sh` / `.bat` launch scripts; run `wml` to start your default instance, or launch any instance directly by name, alias, or numeric ID (`wml 1`, `wml nf`).
- **`clig.dev` CLI design**: Intuitive shorthands (`i`, `ls`, `ver`, `r`, `mp`, `al`, `cfg`, `acc`, `log`), automatic help on first run, contextual `--help` error hints, `--json`, `--quiet`, `--verbose`, and `--no-color`.
- **Bilingual UI (Chinese & English)**: Automatically detects system locale (`zh` / `en`), overridable via `--lang zh|en` or `wml cfg set language zh|en|auto`.
- **Full-era vanilla Minecraft support**: Install and launch `release`, `snapshot`, `old_beta`, and `old_alpha` versions, handling both modern `arguments` and legacy `minecraftArguments`, version-scoped native extraction, and `legacy`/`pre-1.6` asset mapping.
- **Mod loaders**: Built-in installation and `inheritsFrom` merging for **Fabric**, **Quilt**, **Forge**, and **NeoForge**.
- **Multi-format modpacks & archives**: Inspect and install `.mrpack` (Modrinth), `.zip` (CurseForge / MultiMC / generic), `.tar.gz` / `.tgz`, `.tar`, and `.7z` archives.
- **Instance IDs & custom aliases**: Stable auto-assigned numeric IDs and custom short aliases (`wml alias`, `-a/--alias`) usable across all instance commands.
- **Segmented install & download progress**: Step-by-step stage display with byte progress bars, concurrent transfer speed, active filename display, and cached vs. downloaded summaries.
- **Platform-standard storage paths**:
  - **Windows default**: `.\.wml` in the current working directory.
  - **Linux default**: XDG Base Directory standard (`~/.config/wml`, `~/.local/share/wml`, `~/.cache/wml`, `~/.local/state/wml/logs`).
  - **macOS default**: Standard `Library/Application Support/wml`, `Library/Caches/wml`, `Library/Logs/wml`.
  - Override anytime with `--dir <PATH>`, `WML_DIR`, or `wml cfg set data_dir <PATH>`.
- **Standardized compressed error bundles & optional game logs**:
  - Pass `--with-log` to stream live Minecraft console output while always logging to disk.
  - Automatically exports a redacted `.zip` diagnostic bundle (`summary.json`, `wml.log`, `game-stdout.log`, `game-stderr.log`, latest `crash-report.txt`) on crash/failure or manually via `wml log export`.
- **Mirrors & accounts**: Switch between `official` and `bmclapi` mirrors; offline accounts by default (standard offline UUIDv3), with Microsoft auth hooks prepared for future Mojang allowlist approval.

---

## Installation & Build

### Option 1: Prebuilt Binary
Download the binary for your platform from Releases (e.g. `wml.exe` on Windows) and place it on your `PATH` or in your working directory.

### Option 2: Build from Source
Requires the Rust toolchain (Edition 2021):

```bash
cargo build --release
```

The binary will be produced at `target/release/wml` (`target\release\wml.exe` on Windows).

---

## Quick Start

```bash
# 1. View help and resolved storage paths
wml --help
wml cfg path

# 2. Optionally switch to BMCLAPI mirror
wml cfg set download_source bmclapi

# 3. List available remote Minecraft and mod loader versions
wml ver --type release --limit 15
wml ver --loader neoforge --mc 1.21.4

# 4. Install Vanilla or modded instances (with optional alias -a and default -s)
wml i 1.21.4 --select
wml i 1.21.4 -l fabric -n fabric-214 -a fab
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select

# 5. Inspect & install modpacks / archives (.mrpack / .zip / .tar.gz / .7z)
wml mp inspect pack.mrpack
wml mp i pack.mrpack -n my-pack -a pack --select

# 6. List instances (with IDs & aliases) and manage aliases
wml ls
wml al add 1 main           # Add alias 'main' to instance #1
wml select 1                # Set instance #1 as default

# 7. Launch directly
wml                         # Launches default instance (or prints help on first run)
wml 1                       # Launches instance #1 by numeric ID
wml nf --with-log           # Launches by alias 'nf' with live console logs
wml nf --dry-run            # Prints the resolved Java command without launching

# 8. Accounts, language, memory, and diagnostic log bundles
wml acc add-offline Steve
wml cfg set language en
wml cfg set max_memory_mb 4096
wml log export
```

---

## Command Reference

| Command | Aliases | Description |
| :--- | :--- | :--- |
| `wml [INSTANCE\|ID\|ALIAS]` | `launch` (`r`, `run`, `start`) | Launch default or specified instance directly |
| `wml install <VERSION>` | `i`, `add` | Install Vanilla, Fabric, Quilt, Forge, or NeoForge instance |
| `wml list` | `ls`, `l` | List local instances (pass `--remote` for remote versions) |
| `wml versions` | `ver`, `v` | List available remote Minecraft or mod loader versions |
| `wml modpack` | `mp`, `pack` | Inspect (`inspect`) or install (`install`) modpacks & archives |
| `wml alias` | `al` | Manage custom instance aliases (`add` / `rm` / `ls`) |
| `wml select <TARGET>` | `use` | Set default instance (by name, alias, or numeric ID) |
| `wml info [TARGET]` | `show` | Show detailed instance information |
| `wml remove <TARGET>` | `rm`, `del` | Remove an instance and its files |
| `wml account` | `acc`, `auth` | Manage offline accounts (Microsoft auth hook reserved) |
| `wml config` | `cfg` | Show, get, set, reset config or display storage paths |
| `wml logs` | `log` | List, export (`.zip`), or clean diagnostic log bundles |

---

## Official Microsoft Login

Offline login is enabled by default. The authentication module includes hooks for Microsoft / Mojang official login, ready to be activated once the project's Azure `msa_client_id` receives Mojang Minecraft Services allowlist approval.

---

## License

WML is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE). GitHub Releases automatically provide `.zip` archives (binary + `LICENSE`) for Windows, Linux, and macOS (`x86_64` / `aarch64`); note that macOS builds are auto-built via GitHub Actions and untested on physical macOS hardware.
