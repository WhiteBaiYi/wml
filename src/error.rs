use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, WmlError>;

#[derive(Debug, Error)]
pub enum WmlError {
    #[error("I/O error at '{path}': {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Network request failed for '{url}': {message}")]
    Network { url: String, message: String },

    #[error("HTTP {status} while requesting '{url}'")]
    HttpStatus { url: String, status: u16 },

    #[error("Checksum mismatch for '{path}': expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("JSON parse/serialize error ({context}): {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("Archive error ({context}): {message}")]
    Archive { context: String, message: String },

    #[error("Unsafe archive entry path rejected: '{entry}'")]
    UnsafeArchivePath { entry: String },

    #[error("Version '{version}' was not found in the manifest")]
    VersionNotFound { version: String },

    #[error("Instance '{name}' does not exist")]
    InstanceNotFound { name: String },

    #[error("Instance '{name}' already exists")]
    InstanceAlreadyExists { name: String },

    #[error("No default instance is selected")]
    NoSelectedInstance,

    #[error("Invalid instance name '{name}': {reason}")]
    InvalidInstanceName { name: String, reason: String },

    #[error("Mod loader '{loader}' error: {message}")]
    Loader { loader: String, message: String },

    #[error("Modpack error: {0}")]
    Modpack(String),

    #[error("Java runtime not found")]
    JavaNotFound,

    #[error("Invalid Java runtime at '{path}': {reason}")]
    InvalidJava { path: PathBuf, reason: String },

    #[error("Authentication required: sign in with a verified account that owns the game")]
    AuthenticationRequired,

    #[error("Game ownership verification failed: {reason}")]
    OwnershipNotVerified { reason: String },

    #[error("Failed to launch game: {0}")]
    Launch(String),

    #[error("Game exited abnormally with code {code}")]
    GameCrashed {
        code: i32,
        bundle_path: Option<PathBuf>,
    },

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Account error: {0}")]
    Account(String),

    #[error("Operation cancelled by user")]
    Cancelled,
}

impl WmlError {
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::IoPath {
            path: path.into(),
            source,
        }
    }

    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }

    /// Returns a concise, actionable suggestion for the user following clig.dev guidelines.
    pub fn hint(&self) -> Option<String> {
        let zh = crate::i18n::is_zh();
        match self {
            Self::VersionNotFound { .. } => Some(if zh {
                "运行 `wml ver --type all` 查看全部可用版本。".into()
            } else {
                "Run `wml versions --type all` to list available versions.".into()
            }),
            Self::InstanceNotFound { name } => {
                if let Some(cmd) = crate::cli::suggest_similar_command(name) {
                    Some(if zh {
                        format!("你是不是想输入命令 `wml {cmd}`？运行 `wml {cmd} --help` 或 `wml --help` 查看用法，或运行 `wml ls` 查看已安装实例。")
                    } else {
                        format!("Did you mean command `wml {cmd}`? Run `wml {cmd} --help` or `wml --help` for usage, or `wml ls` to list installed instances.")
                    })
                } else {
                    Some(if zh {
                        "运行 `wml ls` 查看已安装实例（含 ID 与别名），运行 `wml i <版本>` 安装新实例，或运行 `wml --help` 查看命令列表。".into()
                    } else {
                        "Run `wml ls` to see installed instances, `wml i <version>` to install one, or `wml --help` for available commands.".into()
                    })
                }
            }
            Self::InstanceAlreadyExists { name } => Some(if zh {
                format!("请通过 `-n/--name` 指定其他名称，添加 `-f/--force` 覆盖，或先运行 `wml rm {name}` 删除原实例。")
            } else {
                format!("Choose a different `--name`, pass `--force`, or remove the existing instance with `wml remove {name}`.")
            }),
            Self::NoSelectedInstance => Some(if zh {
                "运行 `wml select <实例|ID|别名>` 设置默认实例，或运行 `wml i <版本> --select` 安装并设为默认。".into()
            } else {
                "Run `wml select <instance>` to choose a default instance, or `wml install <version> --select` to install one.".into()
            }),
            Self::JavaNotFound | Self::InvalidJava { .. } => Some(if zh {
                "请安装兼容版本的 JDK（如 Temurin/OpenJDK 8、17 或 21），配置 JAVA_HOME，或通过 `--java <路径>` 指定 Java。".into()
            } else {
                "Install a compatible JDK (e.g. Temurin/OpenJDK 8, 17, or 21), set JAVA_HOME, or pass `--java <path>`.".into()
            }),
            Self::AuthenticationRequired => Some(if zh {
                "启动游戏前必须完成正版账号认证与所有权校验。请先配置 `wml cfg set msa_client_id <CLIENT_ID>` 并运行 `wml acc login` 登录。".into()
            } else {
                "Verified authentication and game ownership are required before launching. Configure `wml cfg set msa_client_id <CLIENT_ID>` and run `wml acc login`.".into()
            }),
            Self::OwnershipNotVerified { .. } => Some(if zh {
                "请确认当前登录的 Microsoft 账号已购买 Java 版游戏并已创建游戏档案，然后重新运行 `wml acc login`。".into()
            } else {
                "Ensure the signed-in Microsoft account owns Java Edition and has created a player profile, then run `wml acc login` again.".into()
            }),
            Self::Network { .. } | Self::HttpStatus { .. } => Some(if zh {
                "请检查网络连接，或切换国内镜像源：`--mirror bmclapi` 或 `wml cfg set download_source bmclapi`。".into()
            } else {
                "Check your network connection or try switching download mirror via `--mirror bmclapi` or `wml config set download_source bmclapi`.".into()
            }),
            Self::ChecksumMismatch { .. } => Some(if zh {
                "下载的文件可能已损坏或不完整，重新运行原命令即可自动重试下载。".into()
            } else {
                "The downloaded file may be corrupted or truncated. Re-run the command to retry the download.".into()
            }),
            Self::GameCrashed { bundle_path, .. } => {
                if let Some(path) = bundle_path {
                    Some(if zh {
                        format!("已生成标准化压缩错误日志包：'{}'。可附加 `--with-log` 重新启动查看实时日志。", path.display())
                    } else {
                        format!("A compressed error report bundle was saved to '{}'. Re-run with `--with-log` to inspect live output.", path.display())
                    })
                } else {
                    Some(if zh {
                        "请附加 `--with-log` 重新启动以查看游戏实时控制台输出。".into()
                    } else {
                        "Re-run with `--with-log` to inspect live console output.".into()
                    })
                }
            }
            _ => None,
        }
    }

    /// Exit code following clig.dev conventions (1 for general runtime errors, 130 for cancelled).
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Cancelled => 130,
            _ => 1,
        }
    }
}
