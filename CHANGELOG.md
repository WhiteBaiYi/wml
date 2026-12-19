# 更新日志 / Changelog

本文档仅记录 WML 新增的用户可见功能。

## [0.5.2] - 2026-12-18

### 新增功能 / Added
- 桌面端 GUI 新增三套视觉风格：**取色液态玻璃**、**纯净液态玻璃（支持水感透明度与光学折光）** 与 **Material Design 3**。
- 支持自定义静态图片与动态视频壁纸实时取色、自动识别黑白画作启用纯石墨色板，并新增纯粹展示用的「主览」页与可折叠侧边栏。
- 设置页新增「全局默认实例配置 (`config.toml`)」，支持统一配置默认内存、Java、窗口尺寸、版本隔离、JVM 参数与 LWJGL / OpenAL 策略。
- 更换全新立体现代 3D 启动器图标，并合并 CLI 与 GUI 为统一跨平台构建发布流水线（`-<os>-<arch>-gui` 命名规范）。
- 修复了一些问题。

## [0.5.0] - 2026-12-08

### 新增功能 / Added
- 重构为 2 大类 × 6 模块极简命令体系（`inst` / `auth` / `cfg` / `java` / `log` / `tools`）与全站统一简写规范，彻底移除旧版顶层与兼容命令，保留 `wml [目标]` 直接启动。
- 新增标准 Modrinth `.mrpack` 整合包导出功能（`wml inst export` / `wml i ex`）。
- 新增实例内容全管理：`mod (m)`、`world (w)`、`server (sv)`、`resourcepack (rp)`、`shader (sh)`，支持多 Mod 批量安装、原地翻页搜索、世界信息与压缩导出、`servers.dat` 读写及材质/光影包管理。
- 新增 `wml tools banner (t b)` ASCII 艺术字与 `wml tools doctor (t doc)` 环境健康诊断。
- 升级 `wml-core` 为统一结构化协议（`CoreResponse` / `CoreEvent` / `CoreError`），`--json` 直接输出标准协议，人类模式提供双语多彩排版。
- 新增实例加载器安全升级（支持失败回滚）、系统/自定义 LWJGL 与 OpenAL 原生库支持、Quick Play 快速游玩与一屏精简帮助。
- 升级下载引擎与终端进度体验：支持配置并发数、连接/流式读取空闲超时、重试次数与多行进度槽位（及 `--concurrency` / `--timeout` 临时覆盖），新增失败项低并发补下轮次、滑动窗口字节级 ETA 与固定槽位多行原地刷新进度面板。
- 新增 CurseForge Core API v1 整合包自动批量解析与下载支持（支持 `WML_CURSEFORGE_API_KEY` 注入、受限 Mod 自动匹配 Modrinth SHA-1 官方源，以及交互式浏览器打开与下载目录自动监听归位 `wml i m fx`）。
- 新增官方 2D 皮肤、正版披风管理与本地皮肤衣柜（`wml-core`），以及基于 Tauri v2 + Vue 3 的轻量跨平台桌面端 `apps/wml-gui`（支持启动台、实例/模组/内容管理、Java 与实时日志工具、2D 皮肤换装、拖拽导入整合包与全局多槽位下载浮窗）。
- 修复了一些问题。

## [0.4.0] - 2026-12-07

### 新增功能 / Added
- 新增官方 Release 开箱正版登录支持（`wml auth login`）。
- 新增三区块分组命令体系、`wml install -s` 远端版本/加载器统一查询，并支持 NeoForge 26.x+ 版本号。
- 新增首次启动初始化向导与 `wml init` 命令，生成中英双语注释的 `config.toml`。
- 新增独立安全凭据存储（系统凭据库与加密文件降级）及旧版 `config.json` 自动迁移。
- 新增 Mojang 官方 Java 运行时管理（`wml java`）与单实例配置文件 `instance.toml`。
- 新增实例数字 ID 删除后自动回收复用。
- 修复了一些问题。

## [0.3.0] - 2026-12-04

### 新增功能 / Added
- 新增官方 OAuth2 设备码登录、令牌自动刷新与强制正版所有权校验。
- 新增实例预注册与安装状态跟踪，支持中断续传与残留清理。
- 支持 Windows、Linux、macOS 全平台 6 架构自动构建与 Release ZIP 打包发布。
- 支持全时期原版与 Fabric / Quilt / Forge / NeoForge 加载器安装与启动。
- 支持 `.mrpack`、`.zip`、`.tar.gz`、`.tar`、`.7z` 多格式整合包安装。
- 支持实例数字 ID、自定义短别名、双语界面、实时游戏日志与 `.zip` 诊断日志包导出。
