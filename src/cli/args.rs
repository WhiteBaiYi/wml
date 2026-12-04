use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand};

use crate::config::DownloadSource;
use crate::i18n::LanguageSetting;
use crate::minecraft::{LoaderKind, VersionFilter};

#[derive(Debug, Parser)]
#[command(
    name = "wml",
    version,
    about = "WML - Cross-platform command-line Minecraft launcher",
    after_help = "Examples:\n  wml                                     Launch default instance (or show help on first run)\n  wml 1                                   Launch instance #1 by numeric ID\n  wml nf --with-log                       Launch instance by alias 'nf' with live console output\n  wml i 1.21.4 -l neoforge -a nf --select Install NeoForge 1.21.4 with alias 'nf' as default\n  wml al add 1 survival                   Add alias 'survival' to instance #1\n  wml ls                                  List locally installed instances with IDs and aliases\n  wml ver --type release --limit 15       List recent official Minecraft releases\n  wml mp i pack.mrpack -a pack --select   Install a Modrinth/CurseForge/7z/tar.gz pack\n  wml log export                          Export a standardized compressed diagnostic bundle",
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
    pub lang: Option<LanguageSetting>,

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

    /// Download mirror source override
    #[arg(
        long = "mirror",
        global = true,
        value_enum,
        help_heading = "Global Options"
    )]
    pub mirror: Option<DownloadSource>,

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

    /// Stream live Minecraft stdout/stderr to the terminal while running
    #[arg(long = "with-log", help_heading = "Launch Options")]
    pub with_log: bool,

    /// Disable live Minecraft log streaming even if enabled in config
    #[arg(
        long = "no-log",
        conflicts_with = "with_log",
        help_heading = "Launch Options"
    )]
    pub no_log: bool,

    /// Explicit Java executable path for this run
    #[arg(long = "java", value_name = "PATH", help_heading = "Launch Options")]
    pub java: Option<PathBuf>,

    /// Maximum JVM heap memory in MiB for this run
    #[arg(
        short = 'm',
        long = "memory",
        value_name = "MB",
        help_heading = "Launch Options"
    )]
    pub memory: Option<u32>,

    /// Temporary offline username override for this run
    #[arg(
        short = 'u',
        long = "username",
        value_name = "NAME",
        help_heading = "Launch Options"
    )]
    pub username: Option<String>,

    /// Run in shared root data directory instead of isolated instance directory
    #[arg(long = "no-isolate", help_heading = "Launch Options")]
    pub no_isolate: bool,

    /// Print the resolved Java command and arguments without starting Minecraft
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
            || self.username.is_some()
            || self.no_isolate
            || self.dry_run
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Launch an installed Minecraft instance directly (by name, alias, or ID)
    #[command(aliases = ["r", "run", "start"])]
    Launch(LaunchArgs),

    /// Install a Vanilla, Fabric, Quilt, Forge, or NeoForge instance
    #[command(aliases = ["i", "add"])]
    Install {
        /// Minecraft version ID (e.g. 1.21.4, 1.12.2, 1.7.10, b1.7.3, latest)
        version: String,

        /// Custom instance name (defaults to `<version>` or `<loader>-<version>`)
        #[arg(short = 'n', long = "name")]
        name: Option<String>,

        /// Assign one or more short aliases to the installed instance
        #[arg(short = 'a', long = "alias", value_name = "ALIAS")]
        aliases: Vec<String>,

        /// Mod loader to install alongside Minecraft
        #[arg(short = 'l', long = "loader", value_enum, default_value_t = LoaderKind::Vanilla)]
        loader: LoaderKind,

        /// Specific mod loader version (defaults to latest stable)
        #[arg(long = "loader-version")]
        loader_version: Option<String>,

        /// Explicit Java executable (used by Forge/NeoForge processors and saved to instance)
        #[arg(long = "java", value_name = "PATH")]
        java: Option<PathBuf>,

        /// Disable version isolation for this instance
        #[arg(long = "no-isolate")]
        no_isolate: bool,

        /// Set the newly installed instance as the default for bare `wml`
        #[arg(short = 's', long = "select")]
        select: bool,

        /// Overwrite an existing instance with the same name
        #[arg(short = 'f', long = "force")]
        force: bool,
    },

    /// List locally installed instances with IDs and aliases (or remote with --remote)
    #[command(aliases = ["ls", "l"])]
    List {
        /// List remote available Minecraft versions instead of local instances
        #[arg(short = 'r', long = "remote")]
        remote: bool,

        /// Filter remote version type (only used with --remote)
        #[arg(short = 't', long = "type", value_enum, default_value_t = VersionFilter::Release)]
        filter: VersionFilter,

        /// Substring filter for version IDs (only used with --remote)
        #[arg(long = "search")]
        search: Option<String>,

        /// Maximum number of remote versions to display
        #[arg(long = "limit", default_value_t = 30)]
        limit: usize,
    },

    /// List available remote Minecraft or mod loader versions
    #[command(aliases = ["ver", "v"])]
    Versions {
        /// Filter Minecraft version era/type
        #[arg(short = 't', long = "type", value_enum, default_value_t = VersionFilter::Release)]
        filter: VersionFilter,

        /// List versions for a specific mod loader instead of Minecraft itself
        #[arg(short = 'l', long = "loader", value_enum)]
        loader: Option<LoaderKind>,

        /// Target Minecraft version when querying `--loader` versions
        #[arg(long = "mc", value_name = "VERSION")]
        mc_version: Option<String>,

        /// Filter versions containing this substring
        #[arg(short = 's', long = "search")]
        search: Option<String>,

        /// Maximum number of entries to display (0 for unlimited)
        #[arg(long = "limit", default_value_t = 30)]
        limit: usize,
    },

    /// Inspect or install modpacks & archives (.mrpack/.zip/.tar.gz/.7z)
    #[command(aliases = ["mp", "pack"])]
    Modpack {
        #[command(subcommand)]
        action: ModpackCommands,
    },

    /// Manage custom aliases for installed instances
    #[command(aliases = ["al"])]
    Alias {
        #[command(subcommand)]
        action: AliasCommands,
    },

    /// Set the default instance launched when running bare `wml` (by name, alias, or ID)
    #[command(aliases = ["use"])]
    Select {
        /// Installed instance name, alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,
    },

    /// Show detailed information about an installed instance (by name, alias, or ID)
    #[command(aliases = ["show"])]
    Info {
        /// Instance name, alias, or numeric ID (defaults to selected instance)
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },

    /// Remove an installed instance and its files (by name, alias, or ID)
    #[command(aliases = ["rm", "del"])]
    Remove {
        /// Instance name, alias, or numeric ID to remove
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        /// Skip confirmation prompt
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },

    /// Manage player accounts (offline by default)
    #[command(aliases = ["acc", "auth"])]
    Account {
        #[command(subcommand)]
        action: AccountCommands,
    },

    /// View or modify persistent WML configuration
    #[command(aliases = ["cfg"])]
    Config {
        #[command(subcommand)]
        action: ConfigCommands,
    },

    /// Inspect and export compressed diagnostic/error log bundles
    #[command(aliases = ["log"])]
    Logs {
        #[command(subcommand)]
        action: LogsCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum AliasCommands {
    /// Add an alias to an instance (e.g. `wml alias add 1 nf`)
    #[command(aliases = ["set", "a"])]
    Add {
        /// Target instance name, existing alias, or numeric ID
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: String,

        /// New alias name (cannot be purely numeric or a reserved command)
        alias: String,
    },

    /// Remove an existing alias
    #[command(aliases = ["rm", "del"])]
    Remove {
        /// Alias name to remove
        alias: String,
    },

    /// List aliases for all instances or a single instance
    #[command(aliases = ["ls"])]
    List {
        /// Optional instance name, alias, or numeric ID to filter
        #[arg(value_name = "INSTANCE|ID|ALIAS")]
        instance: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModpackCommands {
    /// Install a modpack or extract an archive (.mrpack/.zip/.tar.gz/.7z)
    #[command(aliases = ["i", "add"])]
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

        /// Explicit Java executable (used for Forge/NeoForge packs)
        #[arg(long = "java", value_name = "PATH")]
        java: Option<PathBuf>,

        /// Set the installed instance as default
        #[arg(short = 's', long = "select")]
        select: bool,

        /// Overwrite existing instance with the same name
        #[arg(short = 'f', long = "force")]
        force: bool,
    },

    /// Inspect archive format and modpack manifest without installing
    #[command(aliases = ["info"])]
    Inspect {
        /// Path to the archive file
        archive: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum AccountCommands {
    /// List configured accounts
    #[command(aliases = ["ls"])]
    List,

    /// Add (or select) an offline account
    #[command(aliases = ["add", "offline"])]
    AddOffline {
        /// In-game player name (1-16 alphanumeric/underscore characters)
        username: String,
    },

    /// Select an existing account as active
    #[command(aliases = ["use"])]
    Select {
        /// Username to activate
        username: String,
    },

    /// Remove a saved account
    #[command(aliases = ["rm"])]
    Remove {
        /// Username to remove
        username: String,
    },

    /// Begin Microsoft official login (requires Mojang allowlisted Client ID)
    #[command(aliases = ["msa", "login"])]
    Microsoft,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommands {
    /// Show all configuration values
    #[command(aliases = ["ls", "view"])]
    Show,

    /// Get a single configuration value
    Get { key: String },

    /// Set a configuration value
    Set { key: String, value: String },

    /// Reset configuration to defaults
    Reset,

    /// Print resolved storage directories (config, data, cache, logs)
    #[command(aliases = ["paths"])]
    Path,
}

#[derive(Debug, Subcommand)]
pub enum LogsCommands {
    /// List recent session logs and exported error bundles
    #[command(aliases = ["ls"])]
    List,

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
    fn parses_bare_wml_and_shorthand_instance_launch() {
        let bare = Cli::try_parse_from(["wml"]).expect("bare");
        assert!(bare.command.is_none());
        assert!(bare.quick_launch.instance.is_none());
        assert!(!bare.quick_launch.has_explicit_launch_flags());

        let direct = Cli::try_parse_from(["wml", "survival", "--with-log"]).expect("direct");
        assert!(direct.command.is_none());
        assert_eq!(direct.quick_launch.instance.as_deref(), Some("survival"));
        assert!(direct.quick_launch.with_log);

        let sub = Cli::try_parse_from(["wml", "i", "1.21.4", "-l", "neoforge", "-s"]).expect("sub");
        assert!(matches!(sub.command, Some(Commands::Install { .. })));

        let ls = Cli::try_parse_from(["wml", "--json", "ls"]).expect("ls");
        assert!(ls.json);
        assert!(matches!(ls.command, Some(Commands::List { .. })));
    }
}
