# WML

**[English Documentation](README-en.md)** | [更新日志 / Changelog](CHANGELOG.md)

一个轻量、快速、全平台通用的命令行 Java 版游戏启动器，使用纯 Rust（Edition 2021）编写。

> **免责声明 / Disclaimer**
>
> WML 是独立的开源社区项目，**并非官方 Minecraft 产品，未获得 Mojang 或 Microsoft 的批准，亦与 Mojang 或 Microsoft 无任何关联**。
>
> *NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.*
>

---


## 安装与编译

### 方式一：下载预编译二进制（推荐）
从 Releases 下载对应平台的 `.zip` 压缩包（内含可执行文件与 `LICENSE`），解压后放入 `PATH` 或当前目录即可使用。

### 方式二：从源码编译
需要 Rust 工具链（Edition 2021）。官方 Release 已在编译期内置 `WML_MSA_CLIENT_ID` 与 `WML_CURSEFORGE_API_KEY`；从源码自编译或 Fork 请自行申请并通过环境变量传入（或在 `.cargo/config.toml` 配置，已被 `.gitignore` 忽略）：

```bash
WML_MSA_CLIENT_ID="你的-client-id" WML_CURSEFORGE_API_KEY="你的-cf-api-key" cargo build --release --package wml-cli --bin wml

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
