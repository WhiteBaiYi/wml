use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use wml_core::i18n::LanguageSetting;
use wml_core::minecraft::{LoaderKind, VersionFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliLanguageSetting {
    Auto,
    Zh,
    En,
}

impl From<CliLanguageSetting> for LanguageSetting {
    fn from(value: CliLanguageSetting) -> Self {
        match value {
            CliLanguageSetting::Auto => Self::Auto,
            CliLanguageSetting::Zh => Self::Zh,
            CliLanguageSetting::En => Self::En,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliLoaderKind {
    #[default]
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    #[value(name = "neoforge", alias = "neo-forge")]
    NeoForge,
}

impl From<CliLoaderKind> for LoaderKind {
    fn from(value: CliLoaderKind) -> Self {
        match value {
            CliLoaderKind::Vanilla => Self::Vanilla,
            CliLoaderKind::Fabric => Self::Fabric,
            CliLoaderKind::Quilt => Self::Quilt,
            CliLoaderKind::Forge => Self::Forge,
            CliLoaderKind::NeoForge => Self::NeoForge,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum CliVersionFilter {
    #[default]
    Release,
    Snapshot,
    #[value(name = "old_beta", alias = "old-beta")]
    OldBeta,
    #[value(name = "old_alpha", alias = "old-alpha")]
    OldAlpha,
    All,
}

impl From<CliVersionFilter> for VersionFilter {
    fn from(value: CliVersionFilter) -> Self {
        match value {
            CliVersionFilter::Release => Self::Release,
            CliVersionFilter::Snapshot => Self::Snapshot,
            CliVersionFilter::OldBeta => Self::OldBeta,
            CliVersionFilter::OldAlpha => Self::OldAlpha,
            CliVersionFilter::All => Self::All,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "wml",
    version,
    about = "WML - Cross-platform command-line game launcher",
    after_help = "Examples:\n  wml                                     Launch default instance (or show help)\n  wml auth login                          Sign in with Microsoft account & verify ownership\n  wml 1                                   Launch instance #1 by numeric ID\n  wml nf --with-log                       Launch instance by alias 'nf' with live logs\n  wml i -s                                List recent official Minecraft releases\n  wml i -s 26.2 -l fabric --limit 5       Search Fabric versions for Minecraft 26.2\n  wml i 1.21.4 -l neoforge -a nf --select Install NeoForge 1.21.4 with alias 'nf' as default\n  wml i pack.mrpack -a pack --select      Install a local modpack (.mrpack/.zip/.tar.gz/.7z)\n  wml ls                                  List locally installed instances\n  wml use 1                               Set instance #1 as the default\n  wml inst set 1 --java 21 --memory 4096  Configure per-instance Java & memory\n  wml java ls                             Inspect local and WML-managed Java runtimes\n  wml log export                          Export a standardized diagnostic .zip bundle",
    subcommand_precedence_over_arg = true
)]
pub struct Cli {
    /// Interface language override
    #[arg(
        long = "lang",
        env = "WML_LANG",
        global = true,
        value_enum,
        help_heading = "Global Options"
    )]
    pub lang: Option<CliLanguageSetting>,

    /// Override storage root directory (Windows: ./.wml; Linux: XDG dirs)
    #[arg(
        short = 'd',
        long = "dir",
        env = "WML_DIR",
        global = true,
        value_name = "PATH",
        help_heading = "Global Options"
    )]
    pub dir: Option<PathBuf>,

    /// Output machine-readable JSON to stdout where supported
    #[arg(long = "json", global = true, help_heading = "Global Options")]
    pub json: bool,

    /// Suppress progress bars and non-essential stderr messages
    #[arg(
        short = 'q',
        long = "quiet",
        global = true,
        help_heading = "Global Options"
    )]
    pub quiet: bool,

    /// Increase diagnostic verbosity (-v for info, -vv for debug)
    #[arg(
        short = 'v',
        long = "verbose",
        global = true,
        action = ArgAction::Count,
        help_heading = "Global Options"
    )]
    pub verbose: u8,

    /// Disable ANSI colored output
    #[arg(
        long = "no-color",
        env = "NO_COLOR",
        global = true,
        help_heading = "Global Options"
    )]
    pub no_color: bool,

    #[command(flatten)]
    pub quick_launch: LaunchArgs,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Clone, Default, Args)]
pub struct LaunchArgs {
    /// Instance name, alias, or numeric ID to launch (defaults to selected instance)
    #[arg(value_name = "INSTANCE|ID|ALIAS")]
    pub instance: Option<String>,

    /// Stream live game stdout/stderr to the terminal while running
    #[arg(long = "with-log", help_heading = "Launch Options")]
    pub with_log: bool,

    /// Disable live game log streaming even if enabled in config
    #[arg(
        long = "no-log",
        conflicts_with = "with_log",
        help_heading = "Launch Options"
    )]
    pub no_log: bool,

    /// Explicit Java executable path, major version (e.g. 8/17/21), or 'auto' for this run
    #[arg(long = "java", value_name = "PATH|MAJOR|auto", help_heading = "Launch Options")]
    pub java: Option<String>,

    /// Maximum JVM heap memory in MiB for this run
    #[arg(
        short = 'm',
        long = "memory",
        value_name = "MB",
        help_heading = "Launch Options"
    )]
    pub memory: Option<u32>,

    /// Run in shared root data directory instead of isolated instance directory
    #[arg(long = "no-isolate", help_heading = "Launch Options")]
    pub no_isolate: bool,

    /// Print the resolved Java command and arguments (tokens redacted) without starting the game
    #[arg(long = "dry-run", help_heading = "Launch Options")]
    pub dry_run: bool,
}

impl LaunchArgs {
    pub fn has_explicit_launch_flags(&self) -> bool {
        self.instance.is_some()
            || self.with_log
            || self.no_log
            || self.java.is_some()
            || self.memory.is_some()
            || self.no_isolate
            || self.dry_run
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    // ── Group 1: Play ────────────────────────────────────────────────────────
    /// Launch default or specified instance (by name, alias, or numeric ID)
    #[command(visible_alias = "r", aliases = ["launch", "start"])]
    Run(LaunchArgs),

    /// Install a Minecraft version/modpack, or search remote versions with `-s`
    #[command(visible_alias = "i", alias = "add")]
    Install {
        /// Minecraft version ID (e.g. 1.21.4, 26.2, latest), search keyword (with `-s`), or local archive
        #[arg(value_name = "VERSION|ARCHIVE")]
        target: Option<String>,

        /// Search remote Minecraft versions (default: vanilla releases) or loader versions (with `-l`)
        #[arg(short = 's', long = "search")]
        search: bool,

        /// Filter remote version era/type when searching with `-s`
        #[arg(
            short = 't',
            long = "type",
            value_enum,
            default_value_t = CliVersionFilter::Release
        )]
        filter: CliVersionFilter,

        /// Maximum number of results when searching with `-s` (0 for unlimited)
        #[arg(long = "limit", default_value_t = 30)]
        limit: usize,

        /// Custom instance name (defaults to `<version>`, `<loader>-<version>`, or pack name)
        #[arg(short = 'n', long = "name")]
        name: Option<String>,

        /// Assign one or more short aliases to the installed instance
        #[arg(short = 'a', long = "alias", value_name = "ALIAS")]
        aliases: Vec<String>,

        /// Mod loader to install or query (with `-s <mc_version> -l <loader>`)
        #[arg(short = 'l', long = "loader", value_enum)]
        loader: Option<CliLoaderKind>,

        /// Specific mod loader version (defaults to latest stable)
        #[arg(long = "loader-version")]
        loader_version: Option<String>,

        /// Extract a generic archive directly into an existing instance (for archive installs)
        #[arg(long = "into", value_name = "INSTANCE|ID|ALIAS")]
        into: Option<String>,

        /// Explicit Java path, major version (e.g. 8/17/21), or 'auto' saved to instance.toml
        #[arg(long = "java", value_name = "PATH|MAJOR|auto")]
        java: Option<String>,

        /// Disable version isolation for this instance
        #[arg(long = "no-isolate")]
        no_isolate: bool,

        /// Set the newly installed instance as the default for bare `wml`
        #[arg(long = "select")]
        select: bool,

        /// Overwrite an existing instance with the same name
        #[arg(short = 'f', long = "force")]
        force: bool,
    },

    /// List locally installed instances with IDs, aliases, and status
    #[command(aliases = ["list", "l"])]
    Ls {
        /// (Deprecated; use `wml ver`) List remote available Minecraft versions
        #[arg(short = 'r', long = "remote", hide = true)]
        remote: bool,

        #[arg(short = 't', long = "type", value_enum, default_value_t = CliVersionFilter::Release, hide = true)]
        filter: CliVersionFilter,

        #[arg(long = "search", hide = true)]
        search: Option<String>,

        #[arg(long = "limit", default_value_t = 30, hide = true)]
        limit: usize,
    },

    /// Set the default instance launched when running bare `wml`
    #[command(alias = "select")]
    Use {
        /// Installed instance name, alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,
    },

    // ── Group 2: Manage ──────────────────────────────────────────────────────
    /// Manage installed instances (ls, info, set, use, rm, alias)
    #[command(visible_alias = "inst")]
    Instance {
        #[command(subcommand)]
        action: InstanceCommands,
    },

    /// Manage local and official Mojang Java runtimes (ls, install, use, rm)
    Java {
        #[command(subcommand)]
        action: JavaCommands,
    },

    /// Manage verified Microsoft accounts (login, logout, status, refresh, ls, use)
    #[command(visible_alias = "acc", alias = "account")]
    Auth {
        #[command(subcommand)]
        action: AuthCommands,
    },

    /// View or modify persistent WML configuration (`config.toml`)
    #[command(visible_alias = "cfg")]
    Config {
        #[command(subcommand)]
        action: ConfigCommands,
    },

    /// Inspect or install modpack archives (.mrpack/.zip/.tar.gz/.7z)
    #[command(visible_alias = "mp", alias = "pack")]
    Modpack {
        #[command(subcommand)]
        action: ModpackCommands,
    },

    // ── Group 3: Tools ───────────────────────────────────────────────────────
    /// Run the interactive first-run setup wizard (`config.toml`)
    Init {
        /// Overwrite existing config.toml without prompting
        #[arg(short = 'f', long = "force")]
        force: bool,
    },

    /// Inspect, export (.zip), or clean diagnostic error logs
    #[command(visible_alias = "log")]
    Logs {
        #[command(subcommand)]
        action: LogsCommands,
    },

    // ── Hidden Legacy Top-Level Compatibility Commands ───────────────────────
    #[command(hide = true, aliases = ["ver", "v"])]
    Versions {
        #[arg(short = 't', long = "type", value_enum, default_value_t = CliVersionFilter::Release)]
        filter: CliVersionFilter,

        #[arg(short = 'l', long = "loader", value_enum)]
        loader: Option<CliLoaderKind>,

        #[arg(long = "mc", value_name = "VERSION")]
        mc_version: Option<String>,

        #[arg(short = 's', long = "search")]
        search: Option<String>,

        #[arg(long = "limit", default_value_t = 30)]
        limit: usize,
    },
    #[command(hide = true, alias = "show")]
    Info {
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },

    #[command(hide = true, aliases = ["rm", "del"])]
    Remove {
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },

    #[command(hide = true, alias = "al")]
    Alias {
        #[command(subcommand)]
        action: AliasCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum InstanceCommands {
    /// List locally installed instances with IDs, aliases, and status
    #[command(alias = "list")]
    Ls,

    /// Show detailed information and instance.toml settings for an instance
    #[command(alias = "show")]
    Info {
        /// Target instance name, alias, or numeric ID (defaults to selected instance)
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },

    /// Update an instance's instance.toml configuration (preserving user comments)
    Set {
        /// Target instance name, alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        /// Set instance Java preference ('auto', major version like '21', or executable path)
        #[arg(long = "java", value_name = "PATH|MAJOR|auto")]
        java: Option<String>,

        /// Override automatic official Java downloads ('true', 'false', or 'inherit')
        #[arg(long = "java-auto-download", value_name = "BOOL|inherit")]
        java_auto_download: Option<String>,

        /// Set instance max JVM heap memory in MiB (or 'inherit' to clear)
        #[arg(short = 'm', long = "memory", value_name = "MB|inherit")]
        memory: Option<String>,

        /// Set instance min JVM heap memory in MiB (or 'inherit' to clear)
        #[arg(long = "min-memory", value_name = "MB|inherit")]
        min_memory: Option<String>,

        /// Set extra JVM arguments (space-separated string, or 'inherit' to clear)
        #[arg(long = "jvm-args", value_name = "ARGS|inherit", allow_hyphen_values = true)]
        jvm_args: Option<String>,

        /// Set game window width in pixels (or 'inherit' to clear)
        #[arg(long = "width", value_name = "PX|inherit")]
        width: Option<String>,

        /// Set game window height in pixels (or 'inherit' to clear)
        #[arg(long = "height", value_name = "PX|inherit")]
        height: Option<String>,

        /// Override fullscreen mode ('true', 'false', or 'inherit')
        #[arg(long = "fullscreen", value_name = "BOOL|inherit")]
        fullscreen: Option<String>,

        /// Set instance version isolation ('true' or 'false')
        #[arg(long = "isolate", value_name = "BOOL")]
        isolate: Option<bool>,
    },

    /// Set the default instance launched when running bare `wml`
    #[command(alias = "select")]
    Use {
        /// Target instance name, alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,
    },

    /// Remove an installed instance and its files
    #[command(aliases = ["remove", "del"])]
    Rm {
        /// Target instance name, alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },

    /// Manage custom short aliases for instances (add, rm, ls)
    #[command(visible_alias = "al")]
    Alias {
        #[command(subcommand)]
        action: AliasCommands,
    },

    /// (Hidden compatibility alias for `instance info`)
    #[command(hide = true, aliases = ["cfg", "path"])]
    Config {
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AliasCommands {
    /// Add an alias to an instance (e.g. `wml inst alias add 1 nf`)
    #[command(aliases = ["set", "a"])]
    Add {
        /// Target instance name, existing alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        /// New alias name (cannot be purely numeric or a reserved command)
        alias: String,
    },

    /// Remove an existing alias
    #[command(aliases = ["remove", "del"])]
    Rm {
        /// Alias name to remove
        alias: String,
    },

    /// List aliases for all instances or a single instance
    #[command(alias = "list")]
    Ls {
        /// Optional instance name, alias, or numeric ID to filter
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum JavaCommands {
    /// List WML-managed official Java runtimes and local system Java installations
    #[command(alias = "list")]
    Ls,

    /// Download and install an official Mojang Java runtime (e.g. 8, 17, 21, or component name)
    #[command(visible_alias = "i", alias = "add")]
    Install {
        /// Major version (8, 17, 21) or Mojang runtime component (e.g. jre-legacy, java-runtime-delta)
        #[arg(value_name = "VERSION|COMPONENT")]
        spec: String,
    },

    /// Set the default Java template in config.toml ('auto', major version, or executable path)
    #[command(alias = "set")]
    Use {
        /// 'auto', major version (e.g. 8, 17, 21), or explicit Java executable path
        #[arg(value_name = "PATH|MAJOR|auto")]
        spec: String,
    },

    /// Remove a WML-managed official Java runtime
    #[command(aliases = ["remove", "del"])]
    Rm {
        /// Major version (8, 17, 21) or Mojang runtime component name
        #[arg(value_name = "VERSION|COMPONENT")]
        spec: String,

        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Sign in via official Microsoft OAuth2 device code and verify game ownership
    #[command(aliases = ["add", "msa"])]
    Login,

    /// Sign out and remove a saved account (defaults to active account if omitted)
    #[command(aliases = ["rm", "remove"])]
    Logout {
        /// Username to remove (defaults to currently active account)
        username: Option<String>,
    },

    /// Show current authentication and ownership verification status
    Status,

    /// Refresh active account token and re-verify game ownership
    #[command(alias = "reauth")]
    Refresh,

    /// List verified accounts
    #[command(alias = "list")]
    Ls,

    /// Select an authenticated account as active
    #[command(alias = "select")]
    Use {
        /// Username to activate
        username: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommands {
    /// Show all configuration values
    #[command(aliases = ["show", "view"])]
    Ls,

    /// Get a single configuration value
    Get { key: String },

    /// Set a configuration value (preserves comments in config.toml)
    Set { key: String, value: String },

    /// Reset configuration to defaults
    Reset,

    /// Print resolved storage directories (config, state, data, cache, logs, secrets, runtimes)
    #[command(alias = "paths")]
    Path,
}

#[derive(Debug, Subcommand)]
pub enum ModpackCommands {
    /// Inspect archive format and modpack manifest without installing
    #[command(alias = "info")]
    Inspect {
        /// Path to the archive file
        archive: PathBuf,
    },

    /// Install a modpack or extract an archive (also supported directly via `wml i <archive>`)
    #[command(visible_alias = "i", alias = "add")]
    Install {
        /// Path to the modpack or archive file
        archive: PathBuf,

        /// Custom instance name for the installed modpack
        #[arg(short = 'n', long = "name")]
        name: Option<String>,

        /// Assign one or more short aliases to the installed instance
        #[arg(short = 'a', long = "alias", value_name = "ALIAS")]
        aliases: Vec<String>,

        /// Extract a generic archive directly into an existing instance (name, alias, or ID)
        #[arg(long = "into", value_name = "INSTANCE|ID|ALIAS")]
        into: Option<String>,

        /// Explicit Java path, major version (e.g. 8/17/21), or 'auto' for Forge/NeoForge packs
        #[arg(long = "java", value_name = "PATH|MAJOR|auto")]
        java: Option<String>,

        /// Set the installed instance as default
        #[arg(short = 's', long = "select")]
        select: bool,

        /// Overwrite existing instance with the same name
        #[arg(short = 'f', long = "force")]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum LogsCommands {
    /// List recent session logs and exported error bundles
    #[command(alias = "list")]
    Ls,

    /// Export a standardized compressed ZIP diagnostic log bundle
    #[command(aliases = ["bundle", "pack"])]
    Export {
        /// Optional output path for the generated .zip bundle
        #[arg(short = 'o', long = "output", value_name = "PATH")]
        output: Option<PathBuf>,

        /// Optional instance name to attach recent crash reports from
        #[arg(short = 'i', long = "instance")]
        instance: Option<String>,
    },

    /// Delete old session logs and bundles
    Clean {
        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bare_wml_new_commands_and_hidden_legacy_aliases() {
        let bare = Cli::try_parse_from(["wml"]).expect("bare");
        assert!(bare.command.is_none());
        assert!(bare.quick_launch.instance.is_none());
        assert!(!bare.quick_launch.has_explicit_launch_flags());

        let direct = Cli::try_parse_from(["wml", "survival", "--with-log"]).expect("direct");
        assert!(direct.command.is_none());
        assert_eq!(direct.quick_launch.instance.as_deref(), Some("survival"));
        assert!(direct.quick_launch.with_log);

        let sub = Cli::try_parse_from(["wml", "i", "1.21.4", "-l", "neoforge", "--select"])
            .expect("sub");
        assert!(matches!(sub.command, Some(Commands::Install { .. })));

        let search_vanilla = Cli::try_parse_from(["wml", "i", "-s"]).expect("search vanilla");
        assert!(matches!(
            search_vanilla.command,
            Some(Commands::Install {
                search: true,
                target: None,
                loader: None,
                ..
            })
        ));

        let search_loader =
            Cli::try_parse_from(["wml", "install", "-s", "26.2", "-l", "fabric", "--limit", "5"])
                .expect("search loader");
        assert!(matches!(
            search_loader.command,
            Some(Commands::Install {
                search: true,
                target: Some(ref t),
                loader: Some(CliLoaderKind::Fabric),
                limit: 5,
                ..
            }) if t == "26.2"
        ));

        let pack = Cli::try_parse_from(["wml", "i", "demo.mrpack", "-a", "pk"]).expect("pack");
        assert!(matches!(pack.command, Some(Commands::Install { .. })));

        let ls = Cli::try_parse_from(["wml", "--json", "ls"]).expect("ls");
        assert!(ls.json);
        assert!(matches!(ls.command, Some(Commands::Ls { .. })));

        // Hidden legacy compatibility commands still parse cleanly
        assert!(matches!(
            Cli::try_parse_from(["wml", "launch", "1"]).expect("legacy launch").command,
            Some(Commands::Run(_))
        ));
        assert!(matches!(
            Cli::try_parse_from(["wml", "select", "1"]).expect("legacy select").command,
            Some(Commands::Use { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["wml", "rm", "1", "-y"]).expect("legacy rm").command,
            Some(Commands::Remove { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["wml", "al", "add", "1", "nf"]).expect("legacy al").command,
            Some(Commands::Alias { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["wml", "account", "status"]).expect("legacy account").command,
            Some(Commands::Auth { .. })
        ));
    }
}
