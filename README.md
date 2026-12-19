# WML

**[English Documentation](README-en.md)** | [更新日志 / Changelog](CHANGELOG.md)

一个轻量、快速、全平台通用的命令行 Java 版游戏启动器，使用纯 Rust（Edition 2021）编写。

> **免责声明 / Disclaimer**
>
> WML 是独立的开源社区项目，**并非官方 Minecraft 产品，未获得 Mojang 或 Microsoft 的批准，亦与 Mojang 或 Microsoft 无任何关联**。
>
> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
>
> **正版认证与所有权校验合规声明 / Authentication & Ownership Compliance**：WML 严格遵守 Mojang EULA 与使用指南。启动游戏前必须通过官方 Microsoft OAuth2 + Xbox Live + XSTS 完成登录，并强制通过 `/entitlements/mcstore` 与 `/minecraft/profile` 校验正版游戏所有权（详见 [`crates/wml-core/src/auth/mod.rs`](crates/wml-core/src/auth/mod.rs) 与 [`crates/wml-core/src/launch/args.rs`](crates/wml-core/src/launch/args.rs)）。本项目**不提供任何离线模式或绕过认证/所有权校验的功能**。

---

## 核心特性（v0.5.0）

- **2 大类 × 6 模块极简 CLI 与全站统一简写宪法**：
  - 彻底移除历史冗余与套娃命令，顶层精简为 **游戏管理（`inst`）** 与 **启动器管理（`auth` / `cfg` / `java` / `log` / `tools`）** 共 6 大模块，并保留直接输入 `wml [目标]` 一键启动的快捷入口。
  - **严格无短横线动作、全站统一简写**：所有模块与子操作均提供一致简写（`list→ls`、`info→in`、`add→a`、`run→r`、`set→s`、`use→u`、`update→up`、`remove→rm`、`search→q`、`export→ex`、`clean→cl`、`enable→on`、`disable→off`、`alias→al`）。
- **`wml-core` 统一结构化协议与 `wml-cli` 人类可读渲染解耦**：
  - `wml-core` 彻底剥离 `i18n` 与终端排版，统一输出强类型 `CoreResponse<T>` / `CoreEvent` / `CoreError` 协议；`wml-cli` 负责中英双语多彩终端渲染，`--json` 直接零转换序列化输出。
- **实例全生命周期 + 实例内容一站式管理（`wml inst` / `wml i`）**：
  - 实例操作：`run (r)`、`add (a)`（同时支持原版/加载器安装与本地 `.mrpack`/`.zip`/`.tar.gz`/`.7z` 整合包导入）、`list (ls)`、`info (in)`、`use (u)`、`set (s)`（Java、内存、JVM、窗口、隔离、系统/自定义 LWJGL & OpenAL、Quick Play）、`update (up)`（加载器安全升级与失败回滚）、`remove (rm)`、`search (q)`（远端原版与加载器版本原地翻页检索）、`alias (al)`，以及 **标准 Modrinth `.mrpack` 导出（`export / ex`）**。
  - 实例内容（默认作用于默认实例，均支持 `-t, --target <实例|ID|别名|default|latest>`）：
    - `mod (m)`：Modrinth 原地翻页搜索、批量安装多 Mod 与依赖状态汇报、SHA-512 识别、检查/更新、启停、删除，以及 CurseForge 受限 Mod 交互式引导与下载目录自动监听归位（`fix / fx`）。
    - `world (w)`：读取 `level.dat` NBT 详情、压缩导出 `.zip` 备份、安全删除。
    - `server (sv)`：纯 Rust 读写 `servers.dat` NBT（支持 `--textures prompt|enabled|disabled`）。
    - `resourcepack (rp)` / `shader (sh)`：本地 `.zip`/目录与 Modrinth 搜索、批量安装、启停、删除。
- **开箱即用的正版认证、CurseForge 整合包自动下载与环境诊断**：
  - 官方 Release 编译期通过 `WML_MSA_CLIENT_ID` 与 `WML_CURSEFORGE_API_KEY` 注入凭据，开箱支持 `wml a li` 正版登录与 CurseForge `.zip` 整合包全自动批量下载；从源码自编译或 Fork 可按 **环境变量 ＞ `config.toml` ＞ 编译期注入** 自行传入。
  - 账号令牌优先存入系统凭据库，无钥匙串时自动降级为 ChaCha20-Poly1305 AEAD 加密文件存储（独立隔离于 OS 用户私有 `secrets` 目录，绝不明文落盘）。
  - 新增 `wml tools banner (t b)` ASCII 徽标与 `wml tools doctor (t doc)` 一键环境健康诊断。
- **高可靠流式下载引擎与多行原地刷新进度面板**：
  - 元数据请求与大文件流式下载分离超时策略（大文件仅启用连接超时 `connect_timeout_secs` 与流式空闲读取超时 `read_timeout_secs`，不再因总时长误杀慢速大文件），内置指数退避重试、`Range` 断点续传与失败项末尾低并发补下轮次。
  - 终端交互模式下采用 `MultiProgress` 固定槽位多行原地刷新面板（顶部总进度 + 滑动窗口速率 + 字节级 ETA，下方 `progress_slots` 行活跃文件原地顶替），进度期间隔离 `stderr` 警告日志防粘连，批次结束后清爽收起并完整保留全部失败明细。
  - 支持在 `config.toml` 配置 `max_concurrent_downloads`、`connect_timeout_secs`、`read_timeout_secs`、`download_retries`、`progress_slots`，或在安装/更新命令通过 `--concurrency <N>`、`--timeout <SECS>` 临时覆盖。
- **纯 Rust 零系统依赖 & 官方下载源**：零 OpenSSL / C `libdbus` 依赖，原子写入，`toml_edit` 保注释回写，默认 `java.auto_download = false` 本机 Java 优先。

---

## 安装与编译

### 方式一：下载预编译二进制（推荐）
从 Releases 下载对应平台的 `.zip` 压缩包（内含可执行文件与 `LICENSE`），解压后放入 `PATH` 或当前目录即可使用。

### 方式二：从源码编译
需要 Rust 工具链（Edition 2021）。官方 Release 已在编译期内置 `WML_MSA_CLIENT_ID` 与 `WML_CURSEFORGE_API_KEY`；从源码自编译或 Fork 请自行申请并通过环境变量传入（或在 `.cargo/config.toml` 配置，已被 `.gitignore` 忽略）：

```bash
WML_MSA_CLIENT_ID="你的-client-id" WML_CURSEFORGE_API_KEY="你的-cf-api-key" cargo build --release --package wml-cli --bin wml
```

编译产物位于 `target/release/wml`（Windows 为 `target\release\wml.exe`）。

### 方式三：运行或构建桌面图形端（WML GUI，Tauri v2）
轻量跨平台桌面端位于独立目录 `apps/wml-gui/`（已在根 `Cargo.toml` 中排除，不影响纯 Rust 6 平台 CLI 构建），直接复用 `wml-core` 全部业务逻辑，支持 2D 皮肤/披风衣柜、实例与模组管理、实时日志、拖拽导入整合包与全局下载浮窗：

```bash
cd apps/wml-gui
npm install
npm run tauri dev    # 开发模式运行
npm run tauri build  # 本地构建发行安装包（可传入 WML_MSA_CLIENT_ID / WML_CURSEFORGE_API_KEY）
```

> macOS 未签名 `.dmg` 安装后若提示无法验证开发者，可执行 `xattr -cr /Applications/WML.app`。

---

## 快速上手

```bash
# 1. 查看一屏帮助、环境诊断与初始化向导
wml -h
wml t doc
wml c i

# 2. 登录官方 Microsoft 正版账号
wml a li
wml a in

# 3. 检索远端版本并安装实例（或导入本地整合包）
wml i q                                           # 查询官方正式版
wml i q -l fabric --mc 1.21.4                     # 查询 Fabric 加载器版本
wml i a latest -l fabric -n main --select         # 安装最新 Fabric 实例并设为默认
wml i a pack.mrpack --select --concurrency 8 --timeout 45  # 导入整合包并临时调整并发/超时

# 4. 启动游戏（支持直接启动、ID、名称、别名、default、latest）
wml                                               # 一键启动默认实例
wml 1 --with-log                                  # 通过数字 ID 启动并输出实时日志
wml i r main --dry-run                            # 仅预览脱敏后的启动参数

# 5. 修改实例配置、管理内容与导出标准 .mrpack
wml i in                                          # 查看默认实例详情与内容统计
wml i s default --java 21 --max-memory 4096 --qp-server mc.example.com
wml i m q sodium                                  # 原地翻页搜索 Modrinth Mod
wml i m a sodium lithium iris                     # 批量安装多个 Mod 与前置依赖
wml i m ls                                        # 查看已安装 Mod 列表
wml i w ls                                        # 查看单人世界存档
wml i sv a "Hypixel" mc.hypixel.net --textures enabled
wml i rp a ./my-pack.zip                          # 安装材质包（支持 .zip / 文件夹 / slug）
wml i sh q complementary                          # 搜索光影包
wml i ex default -o my-pack.mrpack --include-local

# 6. Java、配置与日志管理
wml j ls                                          # 列出本机与托管 Java 运行时
wml j a 21                                        # 按需安装 Mojang 官方 Java 21
wml c s max_memory_mb 4096                        # 修改 config.toml（保留注释）
wml lg ex                                         # 导出脱敏诊断日志 .zip
```

---

## 2 大类 × 6 模块命令速查

### 游戏管理 / Game
| 模块 | 简写 | 子命令与简写 |
| :--- | :--- | :--- |
| `wml inst` | `i` | **实例操作**：`run (r)` / `add (a)` / `list (ls)` / `info (in)` / `use (u)` / `set (s)` / `update (up)` / `remove (rm)` / `search (q)` / `alias (al) <a\|rm\|ls>` / `export (ex)`<br>**实例内容**（均支持 `-t, --target <实例>`）：`mod (m)` / `world (w)` / `server (sv)` / `resourcepack (rp)` / `shader (sh)` |

### 启动器管理 / Launcher
| 模块 | 简写 | 子命令与简写 |
| :--- | :--- | :--- |
| `wml auth` | `a` | `login (li)` / `logout (lo)` / `list (ls)` / `info (in)` / `use (u)` / `update (up)` |
| `wml cfg` | `c` | `init (i)` / `list (ls)` / `info (in)` / `set (s)` / `remove (rm)` / `path (p)` |
| `wml java` | `j` | `list (ls)` / `add (a)` / `use (u)` / `remove (rm)` |
| `wml log` | `lg` | `list (ls)` / `export (ex)` / `clean (cl)` |
| `wml tools` | `t` | `banner (b)` / `doctor (doc)` |

---

## 开源协议

本项目采用 [GNU General Public License v3.0 (GPL-3.0)](LICENSE) 开源许可协议。GitHub Releases 提供 Windows、Linux、macOS（`x86_64` / `aarch64`）全平台 `.zip` 压缩包（含可执行文件与 `LICENSE`）；macOS 构建由 GitHub Actions 自动编译，尚未在 macOS 实机验证，欢迎反馈。
