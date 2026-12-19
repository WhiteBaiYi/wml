# WML

**[简体中文](README.md)** | [Changelog](CHANGELOG.md)

A fast, lightweight, cross-platform command-line launcher for Java Edition written in pure Rust (Edition 2021).

> **Disclaimer**
>
> WML is an independent open-source community project. **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

---

## Installation & Build

### Option 1: Prebuilt Binary (Recommended)
Download the release package for your platform from Releases (CLI `.zip` archives contain the binary + `LICENSE`; GUI packages carry the `-<os>-<arch>-gui` suffix), extract or install, and run directly.

### Option 2: Build from Source
Requires Rust (Edition 2021). Official Releases embed `WML_MSA_CLIENT_ID` and `WML_CURSEFORGE_API_KEY` at build time; for source builds or forks, pass your own via environment variables (or `.cargo/config.toml`, which is git-ignored):

```bash
WML_MSA_CLIENT_ID="your-client-id" WML_CURSEFORGE_API_KEY="your-cf-api-key" cargo build --release --package wml-cli --bin wml
```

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

## Command Reference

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

WML is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE).
macOS builds are compiled automatically via GitHub Actions and have not been tested on physical macOS hardware; feedback is welcome.
