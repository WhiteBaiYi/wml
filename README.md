# WML (Command-Line Minecraft Launcher)

[English](README-en.md) | [更新日志](CHANGELOG.md)

一个轻量、快速、全平台通用的命令行 Minecraft Java 版启动器，使用 Rust（Edition 2021）编写。

---

## 核心特性

- **全平台原生单文件**：原生支持 Windows、Linux、macOS，纯 Rust 网络（`rustls`）与压缩依赖，无需 OpenSSL 或额外运行库。
- **直接启动游戏**：无需生成 `.sh` / `.bat` 启动脚本；直接输入 `wml` 启动默认实例，或通过实例名、别名、数字 ID 直接启动（如 `wml 1`、`wml nf`）。
- **符合 `clig.dev` 规范**：提供简洁的命令简写（`i`、`ls`、`ver`、`r`、`mp`、`al`、`cfg`、`acc`、`log`）、首次运行自动显示帮助、上下文错误帮助提示、`--json`、`--quiet`、`--verbose`、`--no-color`。
- **中英双语界面**：自动检测系统语言（中文系统默认显示简体中文），也可通过 `--lang zh|en` 或 `wml cfg set language zh|en|auto` 随时切换。
- **全版本原版支持**：支持 `release`、`snapshot`、`old_beta`、`old_alpha` 全时期原版 Minecraft 的安装与启动，完整兼容现代 `arguments` 与早期 `minecraftArguments`、按版本精确解压 `natives` 及 `legacy`/`pre-1.6` 资源映射。
- **主流 Mod 加载器**：内置 **Fabric**、**Quilt**、**Forge**、**NeoForge** 自动安装与版本合并。
- **多格式整合包与压缩包**：支持检查与安装 `.mrpack`（Modrinth）、`.zip`（CurseForge / MultiMC / 通用包）、`.tar.gz` / `.tgz`、`.tar`、`.7z`。
- **实例 ID 与自定义别名**：自动为每个实例分配稳定递增的数字 ID，支持自由增删别名，全指令统一支持“名称 / 别名 / ID”。
- **分段式下载与安装进度**：分步骤展示当前执行阶段，支持字节级进度条、批量并发速率与当前文件名显示，完成后保留下载与缓存命中汇总。
- **平台标准存储路径**：
  - **Windows 默认**：当前工作目录下的 `.\.wml`
  - **Linux 默认**：严格遵循 XDG 标准目录（`~/.config/wml`、`~/.local/share/wml`、`~/.cache/wml`、`~/.local/state/wml/logs`）
  - **macOS 默认**：系统标准 `Library/Application Support/wml`、`Library/Caches/wml`、`Library/Logs/wml`
  - 支持通过 `--dir <PATH>`、`WML_DIR` 环境变量或 `wml cfg set data_dir <PATH>` 自定义路径。
- **标准化压缩错误日志包 & 可选游戏日志**：
  - 启动时附加 `--with-log` 可实时查看游戏控制台输出；后台始终记录游戏日志。
  - 发生异常或游戏崩溃时自动打包标准化 `.zip` 诊断报告（含 `summary.json`、`wml.log`、`game-stdout.log`、`game-stderr.log` 与最新 `crash-report.txt`，并自动对敏感令牌脱敏），也支持 `wml log export` 手动导出。
- **国内镜像与账号**：内置 `official` 与 `bmclapi` 下载源切换；默认支持离线登录（标准离线 UUID），并预留微软正版登录接口。

---

## 安装与编译

### 方式一：下载预编译二进制
从 Releases 下载对应平台的可执行文件（Windows 为 `wml.exe`），放入 `PATH` 或当前目录即可直接运行。

### 方式二：从源码编译
需要 Rust 工具链（Edition 2021）：

```bash
cargo build --release
```

编译产物位于 `target/release/wml`（Windows 为 `target\release\wml.exe`）。

---

## 快速上手

```bash
# 1. 查看帮助与当前存储路径
wml --help
wml cfg path

# 2. 国内网络可先切换到 BMCLAPI 镜像源（可选）
wml cfg set download_source bmclapi

# 3. 查看远端 Minecraft 与加载器版本
wml ver --type release --limit 15
wml ver --loader neoforge --mc 1.21.4

# 4. 安装原版或带加载器的实例（支持直接指定别名 -a 并设为默认 -s）
wml i 1.21.4 --select
wml i 1.21.4 -l fabric -n fabric-214 -a fab
wml i 1.21.4 -l neoforge -n nf-214 -a nf --select

# 5. 检查并安装整合包 / 压缩包（.mrpack / .zip / .tar.gz / .7z）
wml mp inspect pack.mrpack
wml mp i pack.mrpack -n my-pack -a pack --select

# 6. 查看实例列表（含 ID 与别名）并管理别名
wml ls
wml al add 1 main           # 为 1 号实例添加别名 main
wml select 1                # 将 1 号实例设为默认启动项

# 7. 直接启动游戏
wml                         # 启动默认实例（首次无默认实例时自动展示帮助）
wml 1                       # 通过数字 ID 启动 1 号实例
wml nf --with-log           # 通过别名启动并实时显示游戏控制台日志
wml nf --dry-run            # 仅预览完整 Java 启动命令

# 8. 离线账号、语言切换与诊断日志包
wml acc add-offline Steve
wml cfg set language zh
wml cfg set max_memory_mb 4096
wml log export
```

---

## 常用指令速查

| 命令 | 简写 | 说明 |
| :--- | :--- | :--- |
| `wml [实例\|ID\|别名]` | `launch` (`r`, `run`, `start`) | 直接启动默认实例或指定实例 |
| `wml install <版本>` | `i`, `add` | 安装原版或 Fabric / Quilt / Forge / NeoForge 实例 |
| `wml list` | `ls`, `l` | 列举本地实例（加 `--remote` 可查远端版本） |
| `wml versions` | `ver`, `v` | 列举远端 Minecraft 或 Mod 加载器版本 |
| `wml modpack` | `mp`, `pack` | 检查（`inspect`）或安装（`install`）多格式整合包/压缩包 |
| `wml alias` | `al` | 管理实例别名（`add` / `rm` / `ls`） |
| `wml select <目标>` | `use` | 设置默认实例（支持名称、别名或 ID） |
| `wml info [目标]` | `show` | 查看实例详细信息 |
| `wml remove <目标>` | `rm`, `del` | 删除实例及其目录文件 |
| `wml account` | `acc`, `auth` | 管理离线账号（预留微软正版接口） |
| `wml config` | `cfg` | 查看、修改、重置配置或查看存储路径 |
| `wml logs` | `log` | 列举、导出（`.zip`）或清理诊断日志包 |

---

## 关于正版（微软）登录

当前版本默认采用**离线登录**。微软正版登录接口已在账号模块预留，待项目完成 Mojang Minecraft Services 应用白名单申请并配置 `msa_client_id` 后即可接入。

---

## 开源协议

本项目基于 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源。Releases 中提供 Windows、Linux、macOS（x86_64 / aarch64）的自动构建压缩包（含可执行文件本体与 `LICENSE`）；其中 macOS 发行包由 GitHub Actions 自动编译，尚未经过作者实机测试。
