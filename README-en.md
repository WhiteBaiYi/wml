# WML

[简体中文](README.md) | [Changelog](CHANGELOG.md)

A fast, lightweight, cross-platform command-line launcher for Java Edition written in Rust (Edition 2021).

> **Disclaimer**: WML is an independent open-source project. **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**
>
> **Authentication & Ownership Compliance**: In strict compliance with the Mojang EULA and Usage Guidelines, WML requires official Microsoft OAuth2 authentication and verifies Java Edition ownership via `/entitlements/mcstore` and `/minecraft/profile` before enabling gameplay (see [`crates/wml-core/src/auth/mod.rs`](crates/wml-core/src/auth/mod.rs) and [`crates/wml-core/src/launch/args.rs`](crates/wml-core/src/launch/args.rs)). WML does **not** support offline mode or any mechanism to bypass authentication, ownership, or license checks.

---

## Features

- **Out-of-the-box authentication & isolated encrypted credentials**:
  - Embeds WML's Mojang-approved Microsoft OAuth2 Client ID so `wml auth login` works out of the box (still overridable via `WML_MSA_CLIENT_ID` or `config.toml`).
  - **Zero plaintext tokens & strict isolation from game directories**: Account tokens are stored primarily in your OS credential store (Windows Credential Manager, macOS Keychain, or pure-Rust Linux Secret Service) and automatically fall back to ChaCha20-Poly1305 AEAD encryption (`credentials.enc`, protected by Windows DPAPI or Unix `0700`/`0600` permissions) inside an OS user-private `secrets` directory — never inside `.\.wml` or `--dir`.
- **Local-first official Java runtime management & per-instance `instance.toml`**:
  - **No silent downloads by default**: Scans your local system Java and WML-managed runtimes first (`java.auto_download = false` by default) and only prompts before downloading an official Mojang runtime when a required version is missing.
  - Global `config.toml` provides a default `[java]` template, and each installed instance receives its own `versions/<name>/instance.toml` editable by hand or via `wml inst set` (Java, memory, JVM args, window size, isolation).
  - Manage runtimes anytime with `wml java ls`, `install`, `use`, and `rm`.
- **Three-group CLI hierarchy & unified sub-verbs**:
  - Top-level commands are organized into **Play**, **Manage**, and **Tools** with consistent sub-verbs (`ls` / `info` / `add`(`install`) / `set` / `use` / `rm`); `wml install` (`i`) unifies both installation and remote version search (`wml i -s`, `wml i -s 26.2 -l fabric --limit 5`, `wml i <version|archive>`).
  - Legacy top-level commands (`launch`, `select`, `ver`, `rm`, `al`, `info`, `account`, `list --remote`) remain available as hidden compatibility aliases.
- **First-run setup wizard & comment-preserving `config.toml`**:
  - Guides interactive first-run setup (language, version isolation, local Java scan, optional sign-in) and generates `config.toml` with comments localized to the chosen language (re-runnable via `wml init`).
  - Separates user preferences (`config.toml`, edited via `toml_edit` to preserve comments), mutable state (`state.json`), instance registry (`instances.json`), and credentials — all written atomically, with automatic migration from legacy `config.json` that scrubs plaintext tokens.
- **Cross-platform single binary**: Native support for Windows, Linux, and macOS using pure-Rust TLS (`rustls`), encryption, and compression crates — zero OpenSSL or C `libdbus` dependencies.
- **Full-era vanilla, mod loaders & multi-format modpacks**: Supports `release`, `snapshot`, `old_beta`, `old_alpha`, **Fabric / Quilt / Forge / NeoForge**, and `.mrpack` / `.zip` / `.tar.gz` / `.tar` / `.7z` archives.
- **Write-ahead registration & standardized compressed error bundles**: Tracks instance lifecycle (`installing` / `failed` / `ready`) and exports redacted `.zip` diagnostic bundles on crash or via `wml log export`.
- **Official download endpoints only**: Fetches all manifests, clients, libraries, assets, mod loaders, and Java runtimes exclusively from official endpoints.

---

## Installation & Build

### Option 1: Prebuilt Binary (Recommended)
Download the `.zip` archive for your platform from Releases (containing the binary + `LICENSE`), extract it, and place the binary on your `PATH` or in your working directory.

### Option 2: Build from Source
Requires the Rust toolchain (Edition 2021):

```bash
cargo build --release --package wml-cli --bin wml
```

The binary will be produced at `target/release/wml` (`target\release\wml.exe` on Windows).

---

## Quick Start

```bash
# 1. Run the interactive first-run wizard (or sign in directly)
wml init
wml auth login
wml auth status

# 2. View grouped help and resolved storage paths
wml --help
wml cfg path

# 3. Inspect local/managed Java or install an official Mojang runtime on demand
wml java ls
wml java install 21
wml java use auto

# 4. Search remote Minecraft and mod loader versions (supports 1.x and 26.x+ CalVer)
wml i -s                                    # List recent official releases
wml i -s 26.2 -l fabric --limit 5           # List 5 Fabric versions for Minecraft 26.2
wml i -s 26.2 -l neoforge --limit 5         # List 5 NeoForge versions for Minecraft 26.2

# 5. Unified install: Minecraft versions (with loaders) or local modpack archives
wml i 1.21.4 --select
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select
wml i pack.mrpack -n my-pack -a pack --select

# 6. Manage instances (list, default, info, instance.toml settings, aliases, remove)
wml ls
wml use 1
wml inst info 1
wml inst set 1 --java 21 --memory 4096 --jvm-args "-XX:+UseG1GC" --width 1280 --height 720
wml inst alias add 1 main
wml inst rm 1

# 7. Launch directly (requires verified authentication and ownership)
wml                         # Launches default instance
wml 1                       # Launches instance #1 by numeric ID
wml nf --with-log           # Launches by alias 'nf' with live console logs
wml nf --java 21 --dry-run  # Prints redacted Java command without launching

# 8. Config (preserves comments) and diagnostic bundles
wml cfg set language en
wml cfg set max_memory_mb 4096
wml log export
```

---

## Command Reference

### Play
| Command | Alias | Description |
| :--- | :--- | :--- |
| `wml [TARGET]` / `wml run [TARGET]` | `r` | Launch default or specified instance (name, alias, or ID) |
| `wml install [VERSION\|ARCHIVE]` | `i` | Install MC versions/modpacks, or pass `-s` to search remote versions & loaders |
| `wml ls` | - | List locally installed instances with IDs, aliases, and status |
| `wml use <TARGET>` | - | Set default instance launched by bare `wml` |

### Manage
| Command | Alias | Description |
| :--- | :--- | :--- |
| `wml instance` | `inst` | Instance lifecycle: `ls` / `info` / `set` / `use` / `rm` / `alias` (`add`/`rm`/`ls`) |
| `wml java` | - | Java runtime management: `ls` / `install` / `use` / `rm` |
| `wml auth` | `acc` | Official Microsoft accounts: `login` / `logout` / `status` / `refresh` / `ls` / `use` |
| `wml config` | `cfg` | Primary `config.toml`: `ls` / `get` / `set` (comment-preserving) / `reset` / `path` |
| `wml modpack` | `mp` | Inspect (`inspect`) or install (`install`) modpacks & archives |

### Tools
| Command | Alias | Description |
| :--- | :--- | :--- |
| `wml init` | - | Interactive first-run setup wizard (language, isolation, Java scan, login) |
| `wml logs` | `log` | List (`ls`), export `.zip` diagnostic bundle (`export`), or clean (`clean`) |

---

## License

WML is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE). GitHub Releases automatically provide `.zip` archives (binary + `LICENSE`) for Windows, Linux, and macOS (`x86_64` / `aarch64`); note that macOS builds are auto-built via GitHub Actions and untested on physical macOS hardware.
