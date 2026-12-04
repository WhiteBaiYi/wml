# WML

**[English Documentation](README-en.md)** | [更新日志 / Changelog](CHANGELOG.md)

一个轻量、快速、全平台通用的命令行 Java 版游戏启动器，使用 Rust（Edition 2021）编写。

> **免责声明 / Disclaimer**
>
> WML 是独立的开源社区项目，**并非官方 Minecraft 产品，未获得 Mojang 或 Microsoft 的批准，亦与 Mojang 或 Microsoft 无任何关联**。
>
> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
>
> **正版认证与所有权校验合规声明 / Authentication & Ownership Compliance**：WML 严格遵守 Mojang EULA 与使用指南。启动游戏前必须通过官方 Microsoft OAuth2 + Xbox Live + XSTS 完成登录，并强制通过 `/entitlements/mcstore` 与 `/minecraft/profile` 校验正版游戏所有权（详见 [`src/auth/mod.rs`](src/auth/mod.rs) 与 [`src/launch/args.rs`](src/launch/args.rs)）。本项目**不提供任何离线模式或绕过认证/所有权校验的功能**。

---

## 核心特性

- **强制正版认证与所有权校验**：内置完整的官方 OAuth2 设备码登录、Xbox Live / XSTS 令牌交换、`/entitlements/mcstore` 所有权检查与 `/minecraft/profile` 档案校验，未通过所有权校验或未登录时禁止启动游戏（不支持离线启动）。
- **全平台原生单文件**：原生支持 Windows、Linux、macOS，纯 Rust 网络（`rustls`）与压缩依赖，无需 OpenSSL 或额外运行库。
- **直接启动游戏**：无需生成 `.sh` / `.bat` 启动脚本；直接输入 `wml` 启动默认实例，或通过实例名、别名、数字 ID 直接启动（如 `wml 1`、`wml nf`）。
- **符合 `clig.dev` 规范**：提供简洁的命令简写（`i`、`ls`、`ver`、`r`、`mp`、`al`、`cfg`、`acc`、`log`）、首次运行自动显示帮助、上下文错误帮助提示、`--json`、`--quiet`、`--verbose`、`--no-color`。
- **中英双语界面**：自动检测系统语言（中文系统默认显示简体中文），也可通过 `--lang zh|en` 或 `wml cfg set language zh|en|auto` 随时切换。
- **全版本原版支持**：支持 `release`、`snapshot`、`old_beta`、`old_alpha` 全时期原版安装与启动，完整兼容现代 `arguments` 与早期 `minecraftArguments`、按版本精确解压 `natives` 及 `legacy`/`pre-1.6` 资源映射。
- **主流 Mod 加载器**：内置 **Fabric**、**Quilt**、**Forge**、**NeoForge** 自动安装与版本合并。
- **多格式整合包与压缩包**：支持检查与安装 `.mrpack`（Modrinth）、`.zip`（CurseForge / MultiMC / 通用包）、`.tar.gz` / `.tgz`、`.tar`、`.7z`。
- **实例预注册、数字 ID 与自定义别名**：安装前先写入注册表并跟踪生命周期状态（`installing` / `failed` / `ready`），中断也可安全清理或续传；自动分配稳定数字 ID 并支持自定义别名。
- **分段式下载与安装进度**：分步骤展示当前执行阶段，支持字节级进度条、批量并发速率与当前文件名显示，完成后保留下载与缓存命中汇总。
- **平台标准存储路径**：
  - **Windows 默认**：当前工作目录下的 `.\.wml`
  - **Linux 默认**：严格遵循 XDG 标准目录（`~/.config/wml`、`~/.local/share/wml`、`~/.cache/wml`、`~/.local/state/wml/logs`）
  - **macOS 默认**：系统标准 `Library/Application Support/wml`、`Library/Caches/wml`、`Library/Logs/wml`
  - 支持通过 `--dir <PATH>`、`WML_DIR` 环境变量或 `wml cfg set data_dir <PATH>` 自定义路径。
- **标准化压缩错误日志包 & 可选游戏日志**：
  - 启动时附加 `--with-log` 可实时查看游戏控制台输出；后台始终记录游戏日志。
  - 发生异常或游戏崩溃时自动打包标准化 `.zip` 诊断报告（含 `summary.json`、`wml.log`、`game-stdout.log`、`game-stderr.log` 与最新 `crash-report.txt`，并自动对敏感令牌脱敏），也支持 `wml log export` 手动导出。
- **国内镜像支持**：内置 `official` 与 `bmclapi` 下载源切换。

---

## 安装与编译

### 方式一：下载预编译二进制
从 Releases 下载对应平台的 `.zip` 压缩包（内含可执行文件与 `LICENSE`），解压后放入 `PATH` 或当前目录即可使用。

### 方式二：从源码编译
需要 Rust 工具链（Edition 2021）：

```bash
cargo build --release
```

编译产物位于 `target/release/wml`（Windows 为 `target\release\wml.exe`）。

---

## 快速上手

```bash
# 1. 配置已获批的 OAuth2 Client ID 并完成官方登录与所有权校验
wml cfg set msa_client_id <YOUR_CLIENT_ID>
wml acc login
wml acc status

# 2. 查看帮助与当前存储路径
wml --help
wml cfg path

# 3. 国内网络可先切换到 BMCLAPI 镜像源（可选）
wml cfg set download_source bmclapi

# 4. 查看远端版本与加载器版本
wml ver --type release --limit 15
wml ver --loader neoforge --mc 1.21.4

# 5. 安装原版或带加载器的实例（支持直接指定别名 -a 并设为默认 -s）
wml i 1.21.4 --select
wml i 1.21.4 -l fabric -n fabric-214 -a fab
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select

# 6. 检查并安装整合包 / 压缩包（.mrpack / .zip / .tar.gz / .7z）
wml mp inspect pack.mrpack
wml mp i pack.mrpack -n my-pack -a pack --select

# 7. 查看实例列表（含 ID、别名与状态）并管理别名
wml ls
wml al add 1 main           # 为 1 号实例添加别名 main
wml select 1                # 将 1 号实例设为默认启动项

# 8. 直接启动游戏（需已完成正版登录与所有权校验）
wml                         # 启动默认实例（首次无默认实例时自动展示帮助）
wml 1                       # 通过数字 ID 启动 1 号实例
wml nf --with-log           # 通过别名启动并实时显示游戏控制台日志
wml nf --dry-run            # 仅预览已脱敏的完整 Java 启动命令

# 9. 语言切换、内存配置与诊断日志包
wml cfg set language zh
wml cfg set max_memory_mb 4096
wml log export
```

---

## 常用指令速查

| 命令 | 简写 | 说明 |
| :--- | :--- | :--- |
| `wml [实例\|ID\|别名]` | `launch` (`r`, `run`, `start`) | 直接启动默认实例或指定实例（强制校验已登录正版账号） |
| `wml account` | `acc`, `auth` | 官方登录（`login`）、刷新（`refresh`）、状态（`status`）、列表/切换/登出 |
| `wml install <版本>` | `i`, `add` | 安装原版或 Fabric / Quilt / Forge / NeoForge 实例 |
| `wml list` | `ls`, `l` | 列举本地实例（含 ID、别名、状态；加 `--remote` 查远端） |
| `wml versions` | `ver`, `v` | 列举远端游戏版本或 Mod 加载器版本 |
| `wml modpack` | `mp`, `pack` | 检查（`inspect`）或安装（`install`）多格式整合包/压缩包 |
| `wml alias` | `al` | 管理实例别名（`add` / `rm` / `ls`） |
| `wml select <目标>` | `use` | 设置默认实例（支持名称、别名或 ID） |
| `wml info [目标]` | `show` | 查看实例详细信息 |
| `wml remove <目标>` | `rm`, `del` | 删除实例及其目录文件（含未完成/失败实例） |
| `wml config` | `cfg` | 查看、修改、重置配置或查看存储路径 |
| `wml logs` | `log` | 列举、导出（`.zip`）或清理诊断日志包 |

---

## 开源协议

本项目基于 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源。Releases 中提供 Windows、Linux、macOS（x86_64 / aarch64）的自动构建压缩包（含可执行文件本体与 `LICENSE`）；其中 macOS 发行包由 GitHub Actions 自动编译，尚未经过作者实机测试。
