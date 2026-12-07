# 更新日志 / Changelog

本文档仅记录 WML 新增的用户可见功能。

## [0.4.0] - 2026-12-07

### 新增功能 / Added
- 内置已通过 Mojang 官方审核的 Microsoft OAuth2 Client ID，无需手动配置即可直接运行 `wml auth login` 登录（同时保留环境变量与配置项覆盖能力）。
- 新增三区块分组命令体系（日常游玩 / 资源管理 / 引导与排障）与中英双语分组 `--help`：统一使用 `ls` / `info` / `add`(`install`) / `set` / `use` / `rm` 子动词，实例操作收拢至 `wml instance`（`inst`），`wml install`（`i`）统一支持安装游戏版本、本地整合包以及通过 `-s` 搜索远端原版与加载器版本（如 `wml i -s 26.2 -l fabric --limit 5`），并保留旧版顶层命令（含 `ver`）的隐藏向后兼容。
- 支持 NeoForge 26.x+ 新年份制版本号（如 `26.1`、`26.2`）的远端查询与安装。
- 新增首次启动交互式初始化向导与 `wml init` 命令：在无配置文件时引导设置默认语言、默认版本隔离、优先扫描本机已有 Java（默认绝不静默下载，缺失时才询问）并可选立即登录账号，自动按所选语言生成带中文或英文注释的 `config.toml`。
- 新增 `config.toml` 主配置（支持 `wml cfg set` 修改时保留手写注释与排版）、独立运行状态文件 `state.json` 以及独立安全凭据存储（优先使用系统凭据库，无钥匙串环境自动降级为加密文件，且始终与游戏目录完全隔离）。
- 新增旧版 `config.json` 自动无感迁移功能：自动拆分为 `config.toml`、`state.json` 与安全凭据存储，并彻底清除旧文件中的明文令牌。
- 新增 Mojang 官方 Java 运行时管理功能（`wml java ls` / `install` / `use` / `rm`）：优先检测并使用本机已安装的 Java 与 WML 托管运行时，缺失匹配版本时交互询问后可从官方源下载并校验安装。
- 新增主配置 `[java]` 默认模板与单实例独立配置文件 `versions/<实例>/instance.toml`：通过 `wml inst set` 支持按实例单独配置 Java（`auto`/主版本号/路径）、内存、JVM 参数、窗口尺寸与版本隔离，并支持命令行 `--java <路径|主版本|auto>` 临时覆盖。
- 新增实例数字 ID 自动回收复用：删除实例后释放的编号会在下次新建实例时优先重新分配，且保持其余已有实例的编号稳定不变。

## [0.3.0] - 2026-12-04

### 新增功能 / Added
- 新增完整的官方 OAuth2 设备码登录、令牌自动刷新与强制正版游戏所有权校验（`/entitlements/mcstore` 与 `/minecraft/profile`），严格要求正版账号登录后方可启动游戏。
- 新增实例安装前预注册与状态跟踪（`ready` / `installing` / `failed`），安装中途退出或失败也可通过 `wml ls` 查看、`wml rm` 彻底清理或重新运行原安装命令续传修复。
- 支持 Windows、Linux、macOS 全平台独立运行，以及基于 GitHub Actions 的 6 架构自动构建与 Release ZIP 打包发布（含程序本体与 GPL-3.0 许可证）。
- 支持直接启动游戏实例（`wml` 启动默认实例，或通过实例名、别名、数字 ID 直接启动）。
- 遵循 `clig.dev` 标准的命令行指令体系，支持指令简写、首次运行自动展示帮助、上下文错误提示及 `--json` / `--quiet` / `--verbose` / `--no-color`。
- 支持简体中文与英文双语界面（自动识别系统语言，支持 `--lang` 与配置切换）。
- 支持自定义数据存储路径（Windows 默认当前目录 `.wml`，Linux 遵循 XDG 标准目录）。
- 支持全时期原版（`release`、`snapshot`、`old_beta`、`old_alpha`）及 Fabric、Quilt、Forge、NeoForge 加载器的安装与启动。
- 支持列举本地已安装实例及远端游戏/加载器版本，并支持类型与关键词筛选。
- 支持 `.mrpack`、`.zip`、`.tar.gz`/`.tgz`、`.tar`、`.7z` 多格式整合包与压缩包解析及安装（Modrinth、CurseForge、MultiMC/Prism、通用覆盖包）。
- 支持实例自动分配数字 ID 与自定义别名管理（`wml alias`、`-a/--alias`）。
- 支持分段式安装与下载进度展示（步骤清单、实时速度、字节进度条与缓存统计）。
- 支持可选实时游戏日志输出（`--with-log`）与标准化 `.zip` 压缩错误诊断日志包（崩溃自动打包及 `wml log export` 手动导出）。
