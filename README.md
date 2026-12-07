# WML

**[English Documentation](README-en.md)** | [更新日志 / Changelog](CHANGELOG.md)

一个轻量、快速、全平台通用的命令行 Java 版游戏启动器，使用 Rust（Edition 2021）编写。

> **免责声明 / Disclaimer**
>
> WML 是独立的开源社区项目，**并非官方 Minecraft 产品，未获得 Mojang 或 Microsoft 的批准，亦与 Mojang 或 Microsoft 无任何关联**。
>
> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
>
> **正版认证与所有权校验合规声明 / Authentication & Ownership Compliance**：WML 严格遵守 Mojang EULA 与使用指南。启动游戏前必须通过官方 Microsoft OAuth2 + Xbox Live + XSTS 完成登录，并强制通过 `/entitlements/mcstore` 与 `/minecraft/profile` 校验正版游戏所有权（详见 [`crates/wml-core/src/auth/mod.rs`](crates/wml-core/src/auth/mod.rs) 与 [`crates/wml-core/src/launch/args.rs`](crates/wml-core/src/launch/args.rs)）。本项目**不提供任何离线模式或绕过认证/所有权校验的功能**。

---

## 核心特性

- **开箱即用的强制正版认证与安全凭据隔离**：
  - 内置已通过 Mojang 官方审核的 Microsoft OAuth2 Client ID，无需手动配置，直接运行 `wml auth login` 即可完成设备码登录与正版所有权校验（仍支持环境变量 `WML_MSA_CLIENT_ID` 与配置项覆盖）。
  - **绝不明文落盘、绝不保存在游戏目录内**：账号令牌优先存入系统凭据库（Windows 凭据管理器 / macOS Keychain / Linux 纯 Rust Secret Service）；无钥匙串环境自动降级为 ChaCha20-Poly1305 AEAD 加密文件存储（Windows 辅以 DPAPI 保护，Unix 强制 `0700`/`0600` 权限），独立存放于 OS 用户私有安全目录（Windows `%LOCALAPPDATA%\wml\secrets`、Linux `~/.local/share/wml/secrets`、macOS `~/Library/Application Support/wml/secrets`）。
- **本机优先的官方 Java 运行时管理与实例级配置**：
  - **绝不静默下载**：初始化与启动时均先扫描本机已安装的 Java 与 WML 托管运行时，默认 `java.auto_download = false`；仅在缺少匹配版本时于交互终端询问是否从 Mojang 官方源下载并校验安装。
  - 主配置 `config.toml` 内置 `[java]` 默认模板；每个实例自动生成独立的 `versions/<实例>/instance.toml`，可直接编辑或通过 `wml inst set` 配置 Java、内存、JVM 参数、窗口尺寸与版本隔离。
  - 提供 `wml java ls` / `install` / `use` / `rm` 统一管理本机与官方托管 Java 运行时。
- **三区块分层 CLI 与统一动词体系**：
  - 顶层命令按 **日常游玩 / 资源管理 / 引导与排障** 清晰分组，统一使用 `ls` / `info` / `add`(`install`) / `set` / `use` / `rm` 子动词；`wml install`（`i`）统一承担安装与远端查询（`wml i -s` 查原版、`wml i -s 26.2 -l fabric --limit 5` 查加载器、`wml i <版本|包路径>` 直接安装）。
  - 平滑保留旧版顶层快捷命令（`launch`、`select`、`ver`、`rm`、`al`、`info`、`account`、`list --remote`）作为隐藏兼容别名。
- **首次启动初始化向导与保注释配置**：
  - 首次在交互式终端运行且尚无配置时自动进入初始化向导（语言、版本隔离、本机 Java 扫描、可选登录），按所选语言生成带完整中文/英文注释的 `config.toml`；也可随时通过 `wml init` 重新运行。
  - 配置（`config.toml`，`toml_edit` 精准回写保留手写注释）、运行状态（`state.json`）、实例注册表（`instances.json`）与安全凭据彻底分离，全部采用原子写入；支持从旧版 `config.json` 自动无感迁移并彻底清除旧文件中的明文令牌。
- **全平台原生单文件**：原生支持 Windows、Linux、macOS，纯 Rust 网络（`rustls`）、加密与压缩依赖，零 OpenSSL 与系统 C 运行库依赖。
- **全版本原版、主流加载器与多格式整合包**：支持全时期原版（`release`/`snapshot`/`old_beta`/`old_alpha`）、**Fabric / Quilt / Forge / NeoForge**，以及 `.mrpack` / `.zip` / `.tar.gz` / `.tar` / `.7z` 整合包与压缩包。
- **实例预注册与标准化压缩诊断日志包**：安装前先写入注册表并跟踪状态（`installing` / `failed` / `ready`）；发生异常或崩溃时自动打包脱敏后的 `.zip` 诊断报告，也支持 `wml log export` 手动导出。
- **纯官方下载源**：所有游戏清单、客户端、依赖库、资源文件、加载器与官方 Java 运行时均直接从官方源获取。

---

## 安装与编译

### 方式一：下载预编译二进制（推荐）
从 Releases 下载对应平台的 `.zip` 压缩包（内含可执行文件与 `LICENSE`），解压后放入 `PATH` 或当前目录即可使用。

### 方式二：从源码编译
需要 Rust 工具链（Edition 2021）：

```bash
cargo build --release --package wml-cli --bin wml
```

编译产物位于 `target/release/wml`（Windows 为 `target\release\wml.exe`）。

---

## 快速上手

```bash
# 1. 运行首次初始化向导（或直接官方登录）
wml init
wml auth login
wml auth status

# 2. 查看三区块帮助与所有存储目录
wml --help
wml cfg path

# 3. 查看本机/托管 Java，或按需手动安装官方 Java 运行时
wml java ls
wml java install 21
wml java use auto

# 4. 搜索远端游戏版本与加载器版本（支持 1.x 与 26.x+ 版本号）
wml i -s                                    # 默认列出近期官方正式版
wml i -s 26.2 -l fabric --limit 5           # 查询 26.2 的前 5 个 Fabric 版本
wml i -s 26.2 -l neoforge --limit 5         # 查询 26.2 的前 5 个 NeoForge 版本

# 5. 统一安装入口：安装游戏版本或本地整合包
wml i 1.21.4 --select
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select
wml i pack.mrpack -n my-pack -a pack --select

# 6. 管理实例（列表、默认切换、详情、单实例配置、别名、删除）
wml ls
wml use 1
wml inst info 1
wml inst set 1 --java 21 --memory 4096 --jvm-args "-XX:+UseG1GC" --width 1280 --height 720
wml inst alias add 1 main
wml inst rm 1

# 7. 直接启动游戏（需已完成正版登录与所有权校验）
wml                         # 启动默认实例
wml 1                       # 通过数字 ID 启动 1 号实例
wml nf --with-log           # 通过别名启动并实时显示游戏控制台日志
wml nf --java 21 --dry-run  # 仅预览已脱敏的完整 Java 启动命令

# 8. 主配置修改（保留注释）与诊断日志包
wml cfg set language zh
wml cfg set max_memory_mb 4096
wml log export
```

---

## 常用指令速查

### 日常游玩 / Play
| 命令 | 简写 | 说明 |
| :--- | :--- | :--- |
| `wml [目标]` / `wml run [目标]` | `r` | 启动默认实例或指定实例（名称/别名/ID） |
| `wml install [版本\|包路径]` | `i` | 安装游戏版本/本地整合包，或加 `-s` 搜索远端原版与 Mod 加载器版本 |
| `wml ls` | - | 列举本地已安装实例（含 ID、别名、状态与加载器） |
| `wml use <目标>` | - | 设置直接输入 `wml` 时默认启动的实例 |

### 资源管理 / Manage
| 命令 | 简写 | 说明 |
| :--- | :--- | :--- |
| `wml instance` | `inst` | 实例全生命周期管理：`ls` / `info` / `set` / `use` / `rm` / `alias` (`add`/`rm`/`ls`) |
| `wml java` | - | Java 运行时管理：`ls` / `install` / `use` / `rm` |
| `wml auth` | `acc` | 官方正版账号管理：`login` / `logout` / `status` / `refresh` / `ls` / `use` |
| `wml config` | `cfg` | 主配置 `config.toml` 管理：`ls` / `get` / `set`（保留注释）/ `reset` / `path` |
| `wml modpack` | `mp` | 整合包检查（`inspect`）与安装（`install`） |

### 引导与排障 / Tools
| 命令 | 简写 | 说明 |
| :--- | :--- | :--- |
| `wml init` | - | 首次初始化向导（语言、版本隔离、本机 Java 扫描、可选登录） |
| `wml logs` | `log` | 列举（`ls`）、导出诊断包（`export`）与清理日志（`clean`） |

---

## 开源协议

本项目采用 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源许可协议。GitHub Releases 提供 Windows、Linux、macOS（`x86_64` / `aarch64`）全平台 `.zip` 压缩包（含可执行文件与 `LICENSE`）；macOS 构建由 GitHub Actions 自动编译，尚未在 macOS 实机验证，欢迎反馈。
