pub mod args;
pub mod java;
pub mod java_runtime;
pub mod native_libs;
pub mod runner;

pub use args::{build_launch_plan, BuildLaunchOptions, LaunchPlan};
pub use java::{
    discover_all_javas, lookup_local_or_managed_java, probe_java, resolve_java, resolve_java_smart,
    DiscoveredJava, JavaResolveRequest, JavaRuntime, JavaSource, LocalJavaLookup,
};
pub use java_runtime::{
    component_for_major, install_official_java_runtime, list_managed_runtimes,
    remove_managed_runtime, resolve_component_for_spec, ManagedRuntimeRecord,
    MOJANG_JAVA_RUNTIMES_URL,
};
pub use native_libs::{
    apply_custom_lwjgl_classpath, collect_lwjgl_jars, detect_system_lwjgl, detect_system_openal,
    resolve_native_libs, InstanceNativeLibsConfig, NativeLibMode, NativeLibOverride,
    NativeLibsConfig, ResolvedNativeLibs,
};
pub use runner::{run_minecraft, run_minecraft_with_stop, RunOptions, RunOutcome};
