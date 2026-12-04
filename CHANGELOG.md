# 更新日志 / Changelog

本文档仅记录 WML 新增的用户可见功能。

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
- 内置官方源与 BMCLAPI 镜像源切换。
