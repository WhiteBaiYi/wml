# WML

[简体中文](README.md) | [Changelog](CHANGELOG.md)

A fast, lightweight, cross-platform command-line launcher for Java Edition written in Rust (Edition 2021).

> **Disclaimer**: WML is an independent open-source project. **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**
>
> **Authentication & Ownership Compliance**: In strict compliance with the Mojang EULA and Usage Guidelines, WML requires official Microsoft OAuth2 authentication and verifies Java Edition ownership via `/entitlements/mcstore` and `/minecraft/profile` before enabling gameplay (see [`src/auth/mod.rs`](src/auth/mod.rs) and [`src/launch/args.rs`](src/launch/args.rs)). WML does **not** support offline mode or any mechanism to bypass authentication, ownership, or license checks.

---

## Features

- **Mandatory authentication & game ownership verification**: Implements full official OAuth2 device-code sign-in, Xbox Live & XSTS token exchange, `/entitlements/mcstore` license check, and `/minecraft/profile` verification. Gameplay is strictly blocked unless authentication and ownership are verified (no offline mode).
- **Cross-platform single binary**: Native support for Windows, Linux, and macOS using pure-Rust TLS (`rustls`) and compression crates — zero OpenSSL or OS-specific runtime dependencies.
- **Direct launching**: No `.sh` / `.bat` launch scripts; run `wml` to start your default instance, or launch any instance directly by name, alias, or numeric ID (`wml 1`, `wml nf`).
- **`clig.dev` CLI design**: Intuitive shorthands (`i`, `ls`, `ver`, `r`, `mp`, `al`, `cfg`, `acc`, `log`), automatic help on first run, contextual `--help` error hints, `--json`, `--quiet`, `--verbose`, and `--no-color`.
- **Bilingual UI (Chinese & English)**: Automatically detects system locale (`zh` / `en`), overridable via `--lang zh|en` or `wml cfg set language zh|en|auto`.
- **Full-era vanilla support**: Install and launch `release`, `snapshot`, `old_beta`, and `old_alpha` versions, handling both modern `arguments` and legacy `minecraftArguments`, version-scoped native extraction, and `legacy`/`pre-1.6` asset mapping.
- **Mod loaders**: Built-in installation and `inheritsFrom` merging for **Fabric**, **Quilt**, **Forge**, and **NeoForge**.
- **Multi-format modpacks & archives**: Inspect and install `.mrpack` (Modrinth), `.zip` (CurseForge / MultiMC / generic), `.tar.gz` / `.tgz`, `.tar`, and `.7z` archives.
- **Write-ahead registration, IDs & aliases**: Pre-registers instances with lifecycle states (`installing` / `failed` / `ready`) before downloading so interrupted installs can always be resumed or removed via `wml rm`; auto-assigns stable numeric IDs and custom aliases.
- **Segmented install & download progress**: Step-by-step stage display with byte progress bars, concurrent transfer speed, active filename display, and cached vs. downloaded summaries.
- **Platform-standard storage paths**:
  - **Windows default**: `.\.wml` in the current working directory.
  - **Linux default**: XDG Base Directory standard (`~/.config/wml`, `~/.local/share/wml`, `~/.cache/wml`, `~/.local/state/wml/logs`).
  - **macOS default**: Standard `Library/Application Support/wml`, `Library/Caches/wml`, `Library/Logs/wml`.
  - Override anytime with `--dir <PATH>`, `WML_DIR`, or `wml cfg set data_dir <PATH>`.
- **Standardized compressed error bundles & optional game logs**:
  - Pass `--with-log` to stream live console output while always logging to disk.
  - Automatically exports a redacted `.zip` diagnostic bundle (`summary.json`, `wml.log`, `game-stdout.log`, `game-stderr.log`, latest `crash-report.txt`) on crash/failure or manually via `wml log export`.
- **Official download endpoints only**: Downloads game manifests, client binaries, libraries, assets, and mod loader metadata exclusively from official endpoints.

---

## Installation & Build

### Option 1: Prebuilt Binary
Download the `.zip` archive for your platform from Releases (containing the binary + `LICENSE`), extract it, and place the binary on your `PATH` or in your working directory.

### Option 2: Build from Source
Requires the Rust toolchain (Edition 2021):

```bash
cargo build --release
```

The binary will be produced at `target/release/wml` (`target\release\wml.exe` on Windows).

---

## Quick Start

```bash
# 1. Configure your approved OAuth2 Client ID and sign in (verifies game ownership)
wml cfg set msa_client_id <YOUR_CLIENT_ID>
wml acc login
wml acc status

# 2. View help and resolved storage paths
wml --help
wml cfg path

# 3. List available remote game and mod loader versions
wml ver --type release --limit 15
wml ver --loader neoforge --mc 1.21.4

# 4. Install Vanilla or modded instances (with optional alias -a and default -s)
wml i 1.21.4 --select
wml i 1.21.4 -l fabric -n fabric-214 -a fab
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select

# 5. Inspect & install modpacks / archives (.mrpack / .zip / .tar.gz / .7z)
wml mp inspect pack.mrpack
wml mp i pack.mrpack -n my-pack -a pack --select

# 6. List instances (with IDs, aliases & status) and manage aliases
wml ls
wml al add 1 main           # Add alias 'main' to instance #1
wml select 1                # Set instance #1 as default

# 7. Launch directly (requires verified authentication and ownership)
wml                         # Launches default instance (or prints help on first run)
wml 1                       # Launches instance #1 by numeric ID
wml nf --with-log           # Launches by alias 'nf' with live console logs
wml nf --dry-run            # Prints redacted Java command without launching

# 8. Language, memory, and diagnostic log bundles
wml cfg set language en
wml cfg set max_memory_mb 4096
wml log export
```

---

## Command Reference

| Command | Aliases | Description |
| :--- | :--- | :--- |
| `wml [INSTANCE\|ID\|ALIAS]` | `launch` (`r`, `run`, `start`) | Launch default or specified instance (requires verified ownership) |
| `wml account` | `acc`, `auth` | Official sign-in (`login`), refresh (`refresh`), status, list/select/logout |
| `wml install <VERSION>` | `i`, `add` | Install Vanilla, Fabric, Quilt, Forge, or NeoForge instance |
| `wml list` | `ls`, `l` | List local instances with IDs, aliases & status (`--remote` for remote) |
| `wml versions` | `ver`, `v` | List available remote game or mod loader versions |
| `wml modpack` | `mp`, `pack` | Inspect (`inspect`) or install (`install`) modpacks & archives |
| `wml alias` | `al` | Manage custom instance aliases (`add` / `rm` / `ls`) |
| `wml select <TARGET>` | `use` | Set default instance (by name, alias, or numeric ID) |
| `wml info [TARGET]` | `show` | Show detailed instance information |
| `wml remove <TARGET>` | `rm`, `del` | Remove an instance and its files (including incomplete/failed ones) |
| `wml config` | `cfg` | Show, get, set, reset config or display storage paths |
| `wml logs` | `log` | List, export (`.zip`), or clean diagnostic log bundles |

---

## License

WML is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE). GitHub Releases automatically provide `.zip` archives (binary + `LICENSE`) for Windows, Linux, and macOS (`x86_64` / `aarch64`); note that macOS builds are auto-built via GitHub Actions and untested on physical macOS hardware.
