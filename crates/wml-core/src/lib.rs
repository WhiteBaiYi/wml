pub mod auth;
pub mod config;
pub mod content;
pub mod download;
pub mod error;
pub mod events;
pub mod launch;
pub mod loader;
pub mod logging;
pub mod minecraft;
pub mod modpack;
pub mod mods;
pub mod protocol;
pub mod tools;

/// 6-domain core business facades mirroring the v0.5.0 CLI (`inst`, `auth`, `cfg`, `java`, `log`, `tools`).
pub mod cfg {
    pub use crate::config::*;
}

pub mod java {
    pub use crate::launch::java::*;
    pub use crate::launch::java_runtime::*;
}

pub mod log {
    pub use crate::logging::*;
}

pub mod inst {
    pub use crate::content::*;
    pub use crate::launch::{
        build_launch_plan, force_kill_process_tree, run_minecraft, run_minecraft_with_stop,
        run_minecraft_with_stop_and_pid, BuildLaunchOptions, InstanceNativeLibsConfig, LaunchPlan,
        NativeLibMode, NativeLibOverride, NativeLibsConfig, ResolvedNativeLibs, RunOptions,
        RunOutcome,
    };
    pub use crate::loader::*;
    pub use crate::minecraft::*;
    pub use crate::modpack::*;
    pub use crate::mods::*;
}
