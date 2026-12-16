use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use wml_core::cfg::LanguageSetting;
use wml_core::inst::LoaderKind;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliLanguage {
    Auto,
    Zh,
    En,
}

impl From<CliLanguage> for LanguageSetting {
    fn from(value: CliLanguage) -> Self {
        match value {
            CliLanguage::Auto => Self::Auto,
            CliLanguage::Zh => Self::Zh,
            CliLanguage::En => Self::En,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliLoader {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    Neoforge,
}

impl From<CliLoader> for LoaderKind {
    fn from(value: CliLoader) -> Self {
        match value {
            CliLoader::Vanilla => Self::Vanilla,
            CliLoader::Fabric => Self::Fabric,
            CliLoader::Quilt => Self::Quilt,
            CliLoader::Forge => Self::Forge,
            CliLoader::Neoforge => Self::NeoForge,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliTexturePolicy {
    Prompt,
    Enabled,
    Disabled,
}

impl CliTexturePolicy {
    pub fn to_accept_textures(self) -> Option<bool> {
        match self {
            Self::Prompt => None,
            Self::Enabled => Some(true),
            Self::Disabled => Some(false),
        }
    }
}

/// Temporary download reliability overrides for install/update/launch commands.
#[derive(Debug, Args, Default, Clone, Copy)]
pub struct DownloadArgs {
    /// Override max concurrent downloads for this command (1..=64)
    #[arg(long = "concurrency", value_name = "N")]
    pub concurrency: Option<usize>,

    /// Override streaming read idle timeout in seconds for this command (1..=600)
    #[arg(long = "timeout", value_name = "SECS")]
    pub timeout: Option<u64>,
}

/// Shared launch flags used by both `wml [TARGET]` and `wml inst run [TARGET]`.
#[derive(Debug, Args, Default, Clone)]
pub struct LaunchArgs {
    /// Override Java executable path or major version (e.g. 21 or /path/to/java)
    #[arg(short = 'j', long = "java", value_name = "SPEC")]
    pub java: Option<String>,

    /// Maximum JVM heap memory in MiB (e.g. 4096)
    #[arg(short = 'm', long = "max-memory", value_name = "MB")]
    pub max_memory: Option<u32>,

    /// Disable per-instance version isolation for this launch
    #[arg(long = "no-isolate")]
    pub no_isolate: bool,

    /// Stream live Minecraft stdout/stderr to the terminal
    #[arg(long = "with-log", conflicts_with = "no_log")]
    pub with_log: bool,

    /// Suppress live Minecraft stdout/stderr (logs are still saved to file)
    #[arg(long = "no-log", conflicts_with = "with_log")]
    pub no_log: bool,

    /// Print the resolved launch command without spawning Minecraft
    #[arg(long = "dry-run")]
    pub dry_run: bool,
}

/// WML — Cross-platform pure-Rust CLI Minecraft launcher.
#[derive(Debug, Parser)]
#[command(
    name = "wml",
    version,
    about = "WML — Cross-platform pure-Rust CLI Minecraft launcher",
    subcommand_negates_reqs = true,
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Override UI language (auto | zh | en)
    #[arg(long = "lang", value_enum, global = true, value_name = "LANG")]
    pub lang: Option<CliLanguage>,

    /// Override WML data directory (default: .\.wml on Windows, XDG on Linux/macOS)
    #[arg(short = 'd', long = "dir", global = true, value_name = "PATH")]
    pub dir: Option<PathBuf>,

    /// Emit machine-readable JSON (direct CoreResponse / CoreError serialization)
    #[arg(long = "json", global = true)]
    pub json: bool,

    /// Suppress non-essential output
    #[arg(short = 'q', long = "quiet", global = true)]
    pub quiet: bool,

    /// Increase log verbosity (-v, -vv)
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Disable ANSI terminal colors
    #[arg(long = "no-color", global = true)]
    pub no_color: bool,

    /// Bare launch shortcut target (ID, name, alias, default, or latest)
    #[arg(value_name = "TARGET", hide = true)]
    pub target: Option<String>,

    #[command(flatten)]
    pub launch: LaunchArgs,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

/// Top-level 2-group × 6-module command tree (no legacy compatibility commands).
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Manage game instances & content (mods, worlds, servers, resource packs, shaders)
    #[command(name = "inst", alias = "i")]
    Inst {
        #[command(subcommand)]
        action: InstCommands,
    },

    /// Manage official Microsoft accounts
    #[command(name = "auth", alias = "a")]
    Auth {
        #[command(subcommand)]
        action: AuthCommands,
    },

    /// Manage launcher configuration (`config.toml`)
    #[command(name = "cfg", alias = "c")]
    Cfg {
        #[command(subcommand)]
        action: CfgCommands,
    },

    /// Manage local & Mojang official Java runtimes
    #[command(name = "java", alias = "j")]
    Java {
        #[command(subcommand)]
        action: JavaCommands,
    },

    /// Inspect, export, and clean launcher & crash logs
    #[command(name = "log", alias = "lg")]
    Log {
        #[command(subcommand)]
        action: LogCommands,
    },

    /// Diagnostics, ASCII banner, and utility tools
    #[command(name = "tools", alias = "t")]
    Tools {
        #[command(subcommand)]
        action: ToolsCommands,
    },
}

// ── 1. inst (i) ──────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum InstCommands {
    /// Launch a game instance (defaults to active default instance)
    #[command(name = "run", alias = "r")]
    Run {
        /// Instance ID, name, alias, `default`, or `latest`
        #[arg(value_name = "TARGET")]
        target: Option<String>,

        #[command(flatten)]
        launch: LaunchArgs,
    },

    /// Install a new instance from a Minecraft version (`latest`/`1.21.4`) or local modpack archive
    #[command(name = "add", alias = "a")]
    Add {
        /// Minecraft version (`latest`, `1.21.4`, ...) OR local modpack file (`.mrpack`/`.zip`/`.tar.gz`/`.7z`)
        #[arg(value_name = "SOURCE")]
        source: String,

        /// Custom instance name
        #[arg(short = 'n', long = "name", value_name = "NAME")]
        name: Option<String>,

        /// Bind one or more quick-launch aliases (repeatable)
        #[arg(long = "alias", value_name = "ALIAS")]
        aliases: Vec<String>,

        /// Mod loader (vanilla | fabric | quilt | forge | neoforge)
        #[arg(short = 'l', long = "loader", value_enum, default_value_t = CliLoader::Vanilla)]
        loader: CliLoader,

        /// Specific mod loader version (defaults to latest stable)
        #[arg(long = "loader-version", value_name = "VER")]
        loader_version: Option<String>,

        /// Disable per-instance directory isolation
        #[arg(long = "no-isolate")]
        no_isolate: bool,

        /// Instance Java preference (auto, major version like 21, or path)
        #[arg(short = 'j', long = "java", value_name = "SPEC")]
        java: Option<String>,

        /// Set as default instance after installation
        #[arg(long = "select")]
        select: bool,

        /// Overwrite an existing ready instance
        #[arg(short = 'f', long = "force")]
        force: bool,

        /// Existing target instance when extracting a generic archive without a modpack manifest
        #[arg(long = "into", value_name = "TARGET")]
        into: Option<String>,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// List all installed instances
    #[command(name = "list", alias = "ls")]
    List,

    /// Show detailed metadata, configuration, and content summary for an instance
    #[command(name = "info", alias = "in")]
    Info {
        /// Instance ID, name, alias, `default`, or `latest` (defaults to default instance)
        #[arg(value_name = "TARGET")]
        target: Option<String>,
    },

    /// Set the default instance
    #[command(name = "use", alias = "u")]
    Use {
        /// Instance ID, name, alias, or `latest`
        #[arg(value_name = "TARGET")]
        target: String,
    },

    /// Edit instance configuration (`instance.toml`: Java, memory, JVM, window, LWJGL/OpenAL, Quick Play)
    #[command(name = "set", alias = "s")]
    Set {
        /// Instance ID, name, alias, `default`, or `latest`
        #[arg(value_name = "TARGET")]
        target: String,

        /// Java selection (`auto`, major version `8`/`17`/`21`, or path)
        #[arg(long = "java", value_name = "SPEC")]
        java: Option<String>,

        /// Auto-download official Mojang Java (`true`, `false`, or `inherit`)
        #[arg(long = "java-auto-download", value_name = "BOOL|inherit")]
        java_auto_download: Option<String>,

        /// Max JVM heap MiB (or `inherit`)
        #[arg(long = "max-memory", value_name = "MB|inherit")]
        max_memory: Option<String>,

        /// Min JVM heap MiB (or `inherit`)
        #[arg(long = "min-memory", value_name = "MB|inherit")]
        min_memory: Option<String>,

        /// Extra JVM arguments separated by spaces (or `inherit`)
        #[arg(long = "jvm-args", value_name = "ARGS|inherit")]
        jvm_args: Option<String>,

        /// Window width in pixels (or `inherit`)
        #[arg(long = "width", value_name = "PX|inherit")]
        width: Option<String>,

        /// Window height in pixels (or `inherit`)
        #[arg(long = "height", value_name = "PX|inherit")]
        height: Option<String>,

        /// Fullscreen mode (`true`, `false`, or `inherit`)
        #[arg(long = "fullscreen", value_name = "BOOL|inherit")]
        fullscreen: Option<String>,

        /// Version isolation (`true` or `false`)
        #[arg(long = "isolate", value_name = "BOOL")]
        isolate: Option<bool>,

        /// LWJGL native library override (`bundled`, `system`, `inherit`, or directory path)
        #[arg(long = "lwjgl", value_name = "MODE|PATH")]
        lwjgl: Option<String>,

        /// OpenAL native library override (`bundled`, `system`, `inherit`, or library path)
        #[arg(long = "openal", value_name = "MODE|PATH")]
        openal: Option<String>,

        /// Quick Play singleplayer world folder name (or `none` to clear)
        #[arg(long = "qp-world", value_name = "WORLD|none")]
        qp_world: Option<String>,

        /// Quick Play multiplayer server `host[:port]` (or `none` to clear)
        #[arg(long = "qp-server", value_name = "ADDR|none")]
        qp_server: Option<String>,

        /// Quick Play Realms ID (or `none` to clear)
        #[arg(long = "qp-realms", value_name = "ID|none")]
        qp_realms: Option<String>,

        /// Quick Play log file path (or `none` to clear)
        #[arg(long = "qp-log", value_name = "PATH|none")]
        qp_log: Option<String>,

        /// Clear all Quick Play settings
        #[arg(long = "clear-qp")]
        clear_qp: bool,
    },

    /// Check for and upgrade a modded instance's loader version
    #[command(name = "update", alias = "up")]
    Update {
        /// Instance ID, name, alias, `default`, or `latest` (defaults to default instance)
        #[arg(value_name = "TARGET")]
        target: Option<String>,

        /// Upgrade to a specific loader version (defaults to latest stable)
        #[arg(long = "loader-version", value_name = "VER")]
        loader_version: Option<String>,

        /// Check available loader update without applying changes
        #[arg(long = "check")]
        check: bool,

        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// Delete an instance and its files
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Instance ID, name, alias, `default`, or `latest`
        #[arg(value_name = "TARGET")]
        target: String,

        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },

    /// Search official remote Minecraft and mod loader versions
    #[command(name = "search", alias = "q")]
    Search {
        /// Include snapshot versions
        #[arg(long = "snapshots")]
        snapshots: bool,

        /// Include old alpha/beta versions
        #[arg(long = "old")]
        old: bool,

        /// Query available versions for a specific mod loader
        #[arg(short = 'l', long = "loader", value_enum)]
        loader: Option<CliLoader>,

        /// Minecraft version when querying loader versions
        #[arg(long = "mc", value_name = "VER")]
        mc: Option<String>,

        /// Results per page (default: 15)
        #[arg(long = "limit", default_value_t = 15)]
        limit: usize,
    },

    /// Manage quick-launch aliases for instances
    #[command(name = "alias", alias = "al")]
    Alias {
        #[command(subcommand)]
        action: InstAliasCommands,
    },

    /// Export an instance as a standard Modrinth `.mrpack` modpack
    #[command(name = "export", alias = "ex")]
    Export {
        /// Instance ID, name, alias, `default`, or `latest` (defaults to default instance)
        #[arg(value_name = "TARGET")]
        target: Option<String>,

        /// Output `.mrpack` file path
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: PathBuf,

        /// Modpack display name (defaults to instance name)
        #[arg(long = "name", value_name = "NAME")]
        name: Option<String>,

        /// Modpack version string (default: 1.0.0)
        #[arg(long = "pack-version", default_value = "1.0.0", value_name = "VER")]
        pack_version: String,

        /// Optional modpack summary description
        #[arg(long = "summary", value_name = "TEXT")]
        summary: Option<String>,

        /// Include untracked local mods & packs inside `overrides/`
        #[arg(long = "include-local")]
        include_local: bool,

        /// Include world saves (`saves/`) inside `overrides/`
        #[arg(long = "include-saves")]
        include_saves: bool,
    },

    // ── Instance Content Sub-Domains ─────────────────────────────────────────

    /// Manage instance mods (`mods/`)
    #[command(name = "mod", alias = "m")]
    Mod {
        #[command(subcommand)]
        action: ModCommands,
    },

    /// Manage instance world saves (`saves/`)
    #[command(name = "world", alias = "w")]
    World {
        #[command(subcommand)]
        action: WorldCommands,
    },

    /// Manage multiplayer server list (`servers.dat`)
    #[command(name = "server", alias = "sv")]
    Server {
        #[command(subcommand)]
        action: ServerCommands,
    },

    /// Manage instance resource packs (`resourcepacks/`)
    #[command(name = "resourcepack", alias = "rp")]
    Resourcepack {
        #[command(subcommand)]
        action: PackCommands,
    },

    /// Manage instance shader packs (`shaderpacks/`)
    #[command(name = "shader", alias = "sh")]
    Shader {
        #[command(subcommand)]
        action: PackCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum InstAliasCommands {
    /// Bind an alias to an instance
    #[command(name = "add", alias = "a")]
    Add {
        /// Instance ID, name, alias, `default`, or `latest`
        #[arg(value_name = "TARGET")]
        target: String,
        /// New alias name
        #[arg(value_name = "ALIAS")]
        alias: String,
    },

    /// Remove an existing alias
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Alias name to remove
        #[arg(value_name = "ALIAS")]
        alias: String,
    },

    /// List all configured instance aliases
    #[command(name = "list", alias = "ls")]
    List,
}

#[derive(Debug, Subcommand)]
pub enum ModCommands {
    /// List installed mods in an instance
    #[command(name = "list", alias = "ls")]
    List {
        /// Target instance (defaults to default instance; accepts ID, name, alias, default, latest)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Search compatible mods on Modrinth for an instance
    #[command(name = "search", alias = "q")]
    Search {
        /// Search query keyword
        #[arg(value_name = "QUERY")]
        query: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Results per page (default: 15)
        #[arg(long = "limit", default_value_t = 15)]
        limit: usize,
    },

    /// Add one or more mods from Modrinth slugs/IDs or local `.jar` files
    #[command(name = "add", alias = "a")]
    Add {
        /// Modrinth slugs, project IDs, or local `.jar` paths
        #[arg(value_name = "MOD", required = true, num_args = 1..)]
        mods: Vec<String>,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Skip automatic installation of required Modrinth dependencies
        #[arg(long = "no-deps")]
        no_deps: bool,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// Check for or apply updates to installed Modrinth mods
    #[command(name = "update", alias = "up")]
    Update {
        /// Optional mod name/slug filter (omit to check/update all mods)
        #[arg(value_name = "NAME")]
        name: Option<String>,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Only check for updates without downloading
        #[arg(long = "check")]
        check: bool,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// Enable a disabled mod
    #[command(name = "enable", alias = "on")]
    Enable {
        /// Mod name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Disable an installed mod without deleting it
    #[command(name = "disable", alias = "off")]
    Disable {
        /// Mod name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Delete an installed mod
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Mod name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Complete pending restricted CurseForge mods (open in browser, scan or watch Downloads)
    #[command(name = "fix", alias = "fx")]
    Fix {
        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Extra folder to scan for downloaded `.jar`/`.zip` files (defaults to OS Downloads)
        #[arg(long = "from", value_name = "DIR")]
        from: Option<PathBuf>,

        /// Scan and auto-import once without entering interactive mode
        #[arg(long = "scan-only")]
        scan_only: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorldCommands {
    /// List singleplayer worlds in `saves/`
    #[command(name = "list", alias = "ls")]
    List {
        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Show detailed metadata for a world (`level.dat` NBT + file count + size)
    #[command(name = "info", alias = "in")]
    Info {
        /// World folder or display name
        #[arg(value_name = "WORLD")]
        world: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Export / back up a world to a `.zip` archive
    #[command(name = "export", alias = "ex")]
    Export {
        /// World folder or display name
        #[arg(value_name = "WORLD")]
        world: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Output `.zip` file path (defaults to `<instance>/backups/world-<name>-<ts>.zip`)
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: Option<PathBuf>,
    },

    /// Permanently delete a world directory
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// World folder or display name
        #[arg(value_name = "WORLD")]
        world: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Skip confirmation prompt
        #[arg(short = 'f', long = "force")]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ServerCommands {
    /// List servers saved in `servers.dat`
    #[command(name = "list", alias = "ls")]
    List {
        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Add a server entry to `servers.dat`
    #[command(name = "add", alias = "a")]
    Add {
        /// Display name of the server
        #[arg(value_name = "NAME")]
        name: String,

        /// Server address (`host` or `host:port`)
        #[arg(value_name = "ADDR")]
        address: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Server resource pack policy (`prompt` | `enabled` | `disabled`)
        #[arg(long = "textures", value_enum, default_value_t = CliTexturePolicy::Prompt)]
        textures: CliTexturePolicy,
    },

    /// Remove a server entry by name, address, or 1-based index
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Server name, address, or 1-based index
        #[arg(value_name = "SERVER")]
        query: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum PackCommands {
    /// List installed packs
    #[command(name = "list", alias = "ls")]
    List {
        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Search compatible packs on Modrinth
    #[command(name = "search", alias = "q")]
    Search {
        /// Search query keyword
        #[arg(value_name = "QUERY")]
        query: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        /// Results per page (default: 15)
        #[arg(long = "limit", default_value_t = 15)]
        limit: usize,
    },

    /// Add one or more packs from local `.zip`/folders or Modrinth slugs
    #[command(name = "add", alias = "a")]
    Add {
        /// Local `.zip` paths, directories, or Modrinth slugs/IDs
        #[arg(value_name = "PACK", required = true, num_args = 1..)]
        packs: Vec<String>,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// Enable a disabled pack
    #[command(name = "enable", alias = "on")]
    Enable {
        /// Pack name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Disable an installed pack
    #[command(name = "disable", alias = "off")]
    Disable {
        /// Pack name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },

    /// Delete an installed pack
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Pack name, slug, or filename
        #[arg(value_name = "NAME")]
        name: String,

        /// Target instance (defaults to default instance)
        #[arg(short = 't', long = "target", value_name = "TARGET")]
        target: Option<String>,
    },
}

// ── 2. auth (a) ──────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Sign in with an official Microsoft account (Device Code OAuth2 + ownership check)
    #[command(name = "login", alias = "li")]
    Login,

    /// Sign out and delete saved tokens for an account
    #[command(name = "logout", alias = "lo")]
    Logout {
        /// Username or UUID (defaults to active account)
        #[arg(value_name = "ACCOUNT")]
        account: Option<String>,
    },

    /// List authenticated accounts
    #[command(name = "list", alias = "ls")]
    List,

    /// Show active or specified account status & token expiry
    #[command(name = "info", alias = "in")]
    Info {
        /// Username or UUID (defaults to active account)
        #[arg(value_name = "ACCOUNT")]
        account: Option<String>,
    },

    /// Switch active default account
    #[command(name = "use", alias = "u")]
    Use {
        /// Username or UUID
        #[arg(value_name = "ACCOUNT")]
        account: String,
    },

    /// Refresh OAuth2 & Minecraft Services token and re-verify ownership
    #[command(name = "update", alias = "up")]
    Update {
        /// Username or UUID (defaults to active account)
        #[arg(value_name = "ACCOUNT")]
        account: Option<String>,
    },
}

// ── 3. cfg (c) ───────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum CfgCommands {
    /// Run interactive setup wizard and generate commented `config.toml`
    #[command(name = "init", alias = "i")]
    Init {
        /// Overwrite existing `config.toml`
        #[arg(short = 'f', long = "force")]
        force: bool,
    },

    /// Show all global configuration entries
    #[command(name = "list", alias = "ls")]
    List,

    /// Read a single configuration key
    #[command(name = "info", alias = "in")]
    Info {
        /// Config key (e.g. max_memory_mb, language, java.selection)
        #[arg(value_name = "KEY")]
        key: String,
    },

    /// Update a configuration key (preserves comments in `config.toml`)
    #[command(name = "set", alias = "s")]
    Set {
        /// Config key
        #[arg(value_name = "KEY")]
        key: String,
        /// New value
        #[arg(value_name = "VALUE")]
        value: String,
    },

    /// Reset `config.toml` to built-in defaults
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },

    /// Show all resolved launcher storage & security paths
    #[command(name = "path", alias = "p")]
    Path,
}

// ── 4. java (j) ──────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum JavaCommands {
    /// List WML-managed official Java runtimes and detected system Javas
    #[command(name = "list", alias = "ls")]
    List,

    /// Download and install an official Mojang Java runtime (e.g. 8, 17, 21)
    #[command(name = "add", alias = "a")]
    Add {
        /// Java major version (`8`, `17`, `21`) or Mojang component name
        #[arg(value_name = "SPEC")]
        spec: String,

        #[command(flatten)]
        download: DownloadArgs,
    },

    /// Set the global default Java template in `config.toml` (`auto`, `21`, or path)
    #[command(name = "use", alias = "u")]
    Use {
        /// `auto`, major version (`8`/`17`/`21`), or path to `java` executable
        #[arg(value_name = "SPEC")]
        spec: String,
    },

    /// Remove a WML-managed official Java runtime
    #[command(name = "remove", alias = "rm")]
    Remove {
        /// Java major version (`8`, `17`, `21`) or Mojang component name
        #[arg(value_name = "SPEC")]
        spec: String,
    },
}

// ── 5. log (lg) ──────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum LogCommands {
    /// List recent session logs and crash bundles
    #[command(name = "list", alias = "ls")]
    List {
        /// Maximum entries to display
        #[arg(long = "limit", default_value_t = 20)]
        limit: usize,
    },

    /// Export a diagnostic `.zip` bundle with sanitized logs & system info
    #[command(name = "export", alias = "ex")]
    Export {
        /// Output `.zip` file path
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: Option<PathBuf>,

        /// Include crash reports from a specific instance
        #[arg(long = "instance", value_name = "TARGET")]
        instance: Option<String>,
    },

    /// Clean older log files while retaining the most recent sessions
    #[command(name = "clean", alias = "cl")]
    Clean {
        /// Number of recent sessions to keep
        #[arg(long = "keep", default_value_t = 10)]
        keep: usize,
    },
}

// ── 6. tools (t) ─────────────────────────────────────────────────────────────

#[derive(Debug, Subcommand)]
pub enum ToolsCommands {
    /// Display the WML ASCII art banner and version info
    #[command(name = "banner", alias = "b")]
    Banner,

    /// Run environment health diagnostics (paths, credentials, Java, Client ID, default instance)
    #[command(name = "doctor", alias = "doc")]
    Doctor,
}
