pub mod atomic;
pub mod instance_config;
pub mod migration;
pub mod paths;
pub mod resolved;
pub mod settings;
pub mod state;

pub use atomic::{atomic_write_bytes, atomic_write_secret_bytes, atomic_write_str, ensure_secret_dir};
pub use instance_config::{
    InstanceConfig, InstanceConfigPatch, InstanceJavaConfig, NativeLibsPatch, QuickPlayConfig,
    QuickPlayPatch, INSTANCE_CONFIG_SCHEMA_VERSION,
};
pub use migration::{migrate_legacy_config_if_needed, MigrationReport};
pub use paths::{resolve_os_secrets_dir, StoragePaths};
pub use resolved::{
    EnvOverrides, GlobalCliOverrides, InstanceOverrides, JavaPreference, LaunchCliOverrides,
    LaunchConfig, ResolvedConfig,
};
pub use settings::{
    CommentLocale, Config, DownloadSource, JavaConfig, LanguageSetting, CONFIG_SCHEMA_VERSION,
};
pub use state::{LauncherState, STATE_SCHEMA_VERSION};
