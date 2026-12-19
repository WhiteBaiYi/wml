# WML

[简体中文](README.md) | [Changelog](CHANGELOG.md)

A fast, lightweight, cross-platform command-line launcher for Java Edition written in pure Rust (Edition 2021).

> **Disclaimer**: WML is an independent open-source project. **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**
>
> **Authentication & Ownership Compliance**: In strict compliance with the Mojang EULA and Usage Guidelines, WML requires official Microsoft OAuth2 authentication and verifies Java Edition ownership via `/entitlements/mcstore` and `/minecraft/profile` before enabling gameplay (see [`crates/wml-core/src/auth/mod.rs`](crates/wml-core/src/auth/mod.rs) and [`crates/wml-core/src/launch/args.rs`](crates/wml-core/src/launch/args.rs)). WML does **not** support offline mode or any mechanism to bypass authentication, ownership, or license checks.

---

## Highlights (v0.5.0)

- **2-Group × 6-Module CLI & Uniform Shorthand Constitution**:
  - Cleanly removes all legacy top-level and nested compatibility commands in favor of 2 groups (**Game**: `inst`; **Launcher**: `auth`, `cfg`, `java`, `log`, `tools`), while preserving bare `wml [TARGET]` for instant launching.
  - **Strict no-flag actions & consistent shorthands everywhere**: Every module and action has a uniform shorthand (`list→ls`, `info→in`, `add→a`, `run→r`, `set→s`, `use→u`, `update→up`, `remove→rm`, `search→q`, `export→ex`, `clean→cl`, `enable→on`, `disable→off`, `alias→al`).
- **Decoupled `wml-core` Structured Protocol + `wml-cli` Human Rendering**:
  - `wml-core` contains zero `i18n` or terminal formatting code and emits strongly typed `CoreResponse<T>`, `CoreEvent`, and `CoreError` structs.
  - `wml-cli` handles all bilingual colorful terminal rendering (`HumanRender` & `IndicatifEventSink`), while `--json` directly serializes `CoreResponse<T>` / `CoreError`.
- **Complete Instance Lifecycle & Content Management (`wml inst` / `wml i`)**:
  - Instance actions: `run (r)`, `add (a)` (installs MC versions + loaders or imports local `.mrpack`/`.zip`/`.tar.gz`/`.7z` modpacks), `list (ls)`, `info (in)`, `use (u)`, `set (s)` (Java, memory, JVM args, window, isolation, system/custom LWJGL & OpenAL, Quick Play), `update (up)` (safe loader upgrades with `version.json` rollback), `remove (rm)`, `search (q)` (in-place paginated remote version lookup), `alias (al)`, and **standard Modrinth `.mrpack` export (`export / ex`)**.
  - Instance content (defaults to active instance; all accept `-t, --target <INSTANCE|ID|ALIAS|default|latest>`):
    - `mod (m)`: in-place paginated Modrinth search, multi-mod batch install with dependency failure reporting, SHA-512 recognition, updates, enable/disable, remove, and guided browser/Downloads auto-import for restricted CurseForge mods (`fix / fx`).
    - `world (w)`: `level.dat` NBT inspection, `.zip` backup export, safe deletion.
    - `server (sv)`: pure-Rust `servers.dat` NBT management (`--textures prompt|enabled|disabled`).
    - `resourcepack (rp)` & `shader (sh)`: local `.zip`/folder & Modrinth search, batch add, enable/disable, remove.
- **Out-of-the-Box Auth, CurseForge Modpack Downloads & Diagnostics**:
  - Official Releases embed `WML_MSA_CLIENT_ID` and `WML_CURSEFORGE_API_KEY` at build time for instant Microsoft login (`wml a li`) and automated CurseForge `.zip` modpack downloads; for source builds or forks, provide your own keys (`env` > `config.toml` > compile-time env).
  - Tokens live in the OS keyring with pure-Rust ChaCha20-Poly1305 AEAD encrypted vault fallback inside an isolated OS user-private `secrets` directory — never plaintext and never inside game folders.
  - Built-in `wml tools banner (t b)` ASCII banner and `wml tools doctor (t doc)` environment diagnostics.
- **Reliable Streaming Download Engine & Fixed-Slot Multi-Line Progress Panel**:
  - Splits metadata request timeouts from large-file streaming (`connect_timeout_secs` + idle `read_timeout_secs` only, preventing premature disconnects on slow large files), with exponential backoff + jitter, `Range` resume, and an automatic low-concurrency rescue pass for pass-1 failures.
  - Interactive terminals display an in-place `MultiProgress` panel (1 summary bar with smoothed speed & byte-level ETA + `progress_slots` active file rows) while isolating stderr logs to prevent progress/log collision and printing complete, untruncated failure details after cleanup.
  - Configurable in `config.toml` (`max_concurrent_downloads`, `connect_timeout_secs`, `read_timeout_secs`, `download_retries`, `progress_slots`) and overridable per command via `--concurrency <N>` and `--timeout <SECS>`.
- **Pure Rust & Official Endpoints Only**: Zero OpenSSL or C `libdbus` dependencies, atomic writes, comment-preserving `toml_edit` updates, and local-first Java (`java.auto_download = false` by default).

---

## Installation & Build

### Option 1: Prebuilt Binary (Recommended)
Download the `.zip` archive for your platform from Releases (containing the binary + `LICENSE`), extract it, and place the binary on your `PATH` or in your working directory.

### Option 2: Build from Source
Requires Rust (Edition 2021). Official Releases inject `WML_MSA_CLIENT_ID` and `WML_CURSEFORGE_API_KEY` at build time; for source builds or forks, pass your own via environment variables (or `.cargo/config.toml`, which is git-ignored):

```bash
WML_MSA_CLIENT_ID="your-client-id" WML_CURSEFORGE_API_KEY="your-cf-api-key" cargo build --release --package wml-cli --bin wml
```

The binary is built at `target/release/wml` (`target\release\wml.exe` on Windows).

### Option 3: Run or Build the Desktop GUI (`apps/wml-gui`, Tauri v2)
A lightweight cross-platform desktop frontend lives under `apps/wml-gui/` (excluded from the root Cargo workspace so pure-Rust 6-platform CLI builds remain dependency-free). It reuses `wml-core` directly and adds a 2D pixel skin/cape wardrobe, drag-and-drop modpack import, live log viewer, and global multi-slot download drawer:

```bash
cd apps/wml-gui
npm install
npm run tauri dev    # Development mode
npm run tauri build  # Local desktop bundle (supports WML_MSA_CLIENT_ID / WML_CURSEFORGE_API_KEY)
```

> On macOS, if an unsigned `.dmg` build triggers Gatekeeper after copying to `/Applications`, run `xattr -cr /Applications/WML.app`.

---

## Quick Start

```bash
# 1. Inspect 1-screen help, run diagnostics, and initialize config.toml
wml -h
wml t doc
wml c i

# 2. Sign in with an official Microsoft account
wml a li
wml a in

# 3. Search official versions and install an instance (or import a local modpack)
wml i q                                           # List official releases
wml i q -l fabric --mc 1.21.4                     # List Fabric loader versions
wml i a latest -l fabric -n main --select         # Install latest Fabric instance as default
wml i a pack.mrpack --select --concurrency 8 --timeout 45  # Import a local modpack with custom concurrency/timeout

# 4. Launch directly (supports default, ID, name, alias, 'default', 'latest')
wml                                               # Launch default instance
wml 1 --with-log                                  # Launch by numeric ID with live console logs
wml i r main --dry-run                            # Preview redacted launch plan

# 5. Customize instance, manage content, and export standard .mrpack
wml i in                                          # View instance details & content counts
wml i s default --java 21 --max-memory 4096 --qp-server mc.example.com
wml i m q sodium                                  # Paginated Modrinth mod search
wml i m a sodium lithium iris                     # Batch-install mods & required dependencies
wml i m ls                                        # List installed mods
wml i w ls                                        # List singleplayer worlds
wml i sv a "Hypixel" mc.hypixel.net --textures enabled
wml i rp a ./my-pack.zip                          # Add resource pack (.zip / folder / slug)
wml i sh q complementary                          # Search shader packs
wml i ex default -o my-pack.mrpack --include-local

# 6. Java, config, and logs
wml j ls                                          # List system & managed Java runtimes
wml j a 21                                        # Install official Mojang Java 21
wml c s max_memory_mb 4096                        # Update config.toml (preserves comments)
wml lg ex                                         # Export redacted diagnostic .zip bundle
```

---

## 2-Group × 6-Module Command Reference

### Game
| Module | Alias | Subcommands & Shorthands |
| :--- | :--- | :--- |
| `wml inst` | `i` | **Actions**: `run (r)` / `add (a)` / `list (ls)` / `info (in)` / `use (u)` / `set (s)` / `update (up)` / `remove (rm)` / `search (q)` / `alias (al) <a\|rm\|ls>` / `export (ex)`<br>**Content** (all accept `-t, --target <TARGET>`): `mod (m)` / `world (w)` / `server (sv)` / `resourcepack (rp)` / `shader (sh)` |

### Launcher
| Module | Alias | Subcommands & Shorthands |
| :--- | :--- | :--- |
| `wml auth` | `a` | `login (li)` / `logout (lo)` / `list (ls)` / `info (in)` / `use (u)` / `update (up)` |
| `wml cfg` | `c` | `init (i)` / `list (ls)` / `info (in)` / `set (s)` / `remove (rm)` / `path (p)` |
| `wml java` | `j` | `list (ls)` / `add (a)` / `use (u)` / `remove (rm)` |
| `wml log` | `lg` | `list (ls)` / `export (ex)` / `clean (cl)` |
| `wml tools` | `t` | `banner (b)` / `doctor (doc)` |

---

## License

WML is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE). GitHub Releases automatically provide `.zip` archives (binary + `LICENSE`) for Windows, Linux, and macOS (`x86_64` / `aarch64`); note that macOS builds are auto-built via GitHub Actions and untested on physical macOS hardware.
