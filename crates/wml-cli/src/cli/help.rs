use std::env;
use std::path::PathBuf;
use std::str::FromStr;

use clap::Command;
use wml_core::cfg::LanguageSetting;

use crate::i18n::{is_zh, tr};

pub fn current_raw_args() -> Vec<String> {
    env::args().skip(1).collect()
}

pub fn parse_lang_from_raw_args(args: &[String]) -> Option<LanguageSetting> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(val) = arg.strip_prefix("--lang=") {
            if let Ok(parsed) = LanguageSetting::from_str(val) {
                return Some(parsed);
            }
        } else if arg == "--lang" {
            if let Some(val) = iter.next() {
                if let Ok(parsed) = LanguageSetting::from_str(val) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

pub fn parse_dir_from_raw_args(args: &[String]) -> Option<PathBuf> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(val) = arg.strip_prefix("--dir=") {
            if !val.trim().is_empty() {
                return Some(PathBuf::from(val));
            }
        } else if arg == "--dir" || arg == "-d" {
            if let Some(val) = iter.next() {
                if !val.trim().is_empty() {
                    return Some(PathBuf::from(val));
                }
            }
        }
    }
    None
}

/// Resolves which `clap::Command` the user requested `--help` for.
pub fn resolve_subcommand_from_args<'a>(
    root: &'a Command,
    raw_args: &[String],
) -> (&'a Command, Vec<String>) {
    let mut current = root;
    let mut path = vec!["wml".to_string()];
    let mut skip_next = false;

    for arg in raw_args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg.as_str(), "--lang" | "--dir" | "-d" | "-t" | "--target") {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if let Some(sub) = current.get_subcommands().find(|s| {
            s.get_name() == arg.as_str() || s.get_all_aliases().any(|a| a == arg.as_str())
        }) {
            path.push(sub.get_name().to_string());
            current = sub;
        } else {
            break;
        }
    }
    (current, path)
}

pub fn contextual_help_command(raw_args: &[String]) -> String {
    let root = <crate::cli::Cli as clap::CommandFactory>::command();
    let (_, path) = resolve_subcommand_from_args(&root, raw_args);
    format!("{} --help", path.join(" "))
}

/// Renders localized help text tailored for WML v0.5.0:
/// - Root `wml -h`: Ultra-clean 1-screen layout (2 groups × 6 modules, NO Arguments / Launch Options, 4 examples).
/// - `wml inst -h` / `wml i -h`: Grouped into Instance Actions + Instance Content.
/// - Every other subcommand: Full localized usage, arguments, subcommands, and options.
pub fn render_command_help(cmd: &Command, path: &[String]) -> String {
    if path.len() == 1 {
        return render_root_help();
    }
    if path.len() == 2 && path[1] == "inst" {
        return render_inst_help();
    }
    render_generic_subcommand_help(cmd, path)
}

fn render_root_help() -> String {
    let ver = env!("CARGO_PKG_VERSION");
    if is_zh() {
        format!(
            r#"WML v{ver} — 跨平台纯 Rust Minecraft 命令行启动器

用法:
  wml [目标] [启动选项]            直接启动默认或指定实例（ID / 名称 / 别名）
  wml <模块> <操作> [参数] [选项]

游戏管理:
  inst (i)        管理游戏实例与实例内容（Mod、世界、服务器、材质包、光影包、导出）

启动器管理:
  auth (a)        管理官方 Microsoft 正版账号（登录 / 切换 / 刷新 / 登出）
  cfg (c)         管理启动器全局配置与存储路径（config.toml）
  java (j)        管理本机与 Mojang 官方 Java 运行时
  log (lg)        查看、导出与清理启动器及崩溃诊断日志
  tools (t)       环境健康诊断 (doctor) 与 ASCII 徽标 (banner)

全局选项:
  --lang <LANG>   指定界面语言（auto | zh | en）
  -d, --dir <DIR> 指定数据目录（默认 .\.wml 或 XDG 规范目录）
  --json          以统一结构化 JSON 协议输出（CoreResponse / CoreError）
  -q, --quiet     静默模式，隐藏非必要输出
  -v, --verbose   增加日志详细度（-v / -vv）
  --no-color      禁用终端 ANSI 彩色输出
  -h, --help      显示帮助信息（如 `wml i -h`、`wml i r -h`）
  -V, --version   显示版本号

常用示例:
  wml a li                                       登录官方 Microsoft 账号
  wml i a latest -l fabric --select              安装最新 Fabric 实例并设为默认
  wml                                            一键启动默认实例（或 `wml 1`）
  wml i m a sodium iris                          为默认实例批量安装 Mod 与依赖
"#
        )
    } else {
        format!(
            r#"WML v{ver} — Cross-platform pure-Rust CLI Minecraft launcher

Usage:
  wml [TARGET] [LAUNCH OPTIONS]    Launch default or target instance directly
  wml <MODULE> <ACTION> [ARGS] [OPTIONS]

Game:
  inst (i)        Manage game instances & content (mods, worlds, servers, packs, export)

Launcher:
  auth (a)        Manage official Microsoft accounts (login / use / update / logout)
  cfg (c)         Manage global launcher configuration & paths (config.toml)
  java (j)        Manage local & official Mojang Java runtimes
  log (lg)        List, export, and clean launcher & crash logs
  tools (t)       Environment diagnostics (doctor) and ASCII banner (banner)

Global Options:
  --lang <LANG>   Override UI language (auto | zh | en)
  -d, --dir <DIR> Override WML data directory (default: .\.wml or XDG)
  --json          Output structured CoreResponse / CoreError JSON directly
  -q, --quiet     Suppress non-essential output
  -v, --verbose   Increase log verbosity (-v, -vv)
  --no-color      Disable ANSI terminal colors
  -h, --help      Show help (try `wml i -h` or `wml i r -h`)
  -V, --version   Print version

Examples:
  wml a li                                       Sign in with Microsoft account
  wml i a latest -l fabric --select              Install latest Fabric instance as default
  wml                                            Launch default instance (or `wml 1`)
  wml i m a sodium iris                          Batch-install mods & required dependencies
"#
        )
    }
}

fn render_inst_help() -> String {
    if is_zh() {
        r#"管理游戏实例与实例内容（简写: wml i）

用法:
  wml inst <操作|内容> [参数] [选项]

实例操作:
  run (r) [目标]              启动实例（支持全部启动选项，详见 `wml i r -h`）
  add (a) <版本|整合包>       安装新版本实例或导入本地整合包（.mrpack/.zip/.tar.gz/.7z）
  list (ls)                   列出全部已安装实例、数字 ID 与别名
  info (in) [目标]            查看实例详情、生效配置与内容统计
  use (u) <目标>              将指定实例设为默认实例
  set (s) <目标>              修改实例配置（Java、内存、JVM、窗口、LWJGL/OpenAL、Quick Play）
  update (up) [目标]          检查并安全升级 Mod 加载器版本（支持失败回滚）
  remove (rm) <目标>          删除实例及其目录
  search (q)                  检索官方远端 Minecraft 与加载器可用版本
  alias (al) <a|rm|ls>        管理实例快捷别名
  export (ex) [目标] -o <包>  导出为标准 Modrinth `.mrpack` 整合包

实例内容（默认操作默认实例，均支持 `-t, --target <实例>` 指定目标）:
  mod (m)                     管理实例 Mod（ls / q / a / up / on / off / rm / fx）
  world (w)                   管理世界存档（ls / in / ex / rm）
  server (sv)                 管理服务器列表 servers.dat（ls / a / rm）
  resourcepack (rp)           管理材质包（ls / q / a / on / off / rm）
  shader (sh)                 管理光影包（ls / q / a / on / off / rm）

选项:
  -h, --help                  显示帮助信息
"#
        .to_string()
    } else {
        r#"Manage game instances and instance content (alias: wml i)

Usage:
  wml inst <ACTION|CONTENT> [ARGS] [OPTIONS]

Instance Actions:
  run (r) [TARGET]            Launch an instance (full launch options: `wml i r -h`)
  add (a) <SOURCE>            Install a Minecraft version or local modpack (.mrpack/.zip/.7z)
  list (ls)                   List all installed instances, numeric IDs, and aliases
  info (in) [TARGET]          Show instance details, effective config, and content counts
  use (u) <TARGET>            Set the default instance
  set (s) <TARGET>            Edit instance.toml (Java, RAM, JVM, window, LWJGL/OpenAL, Quick Play)
  update (up) [TARGET]        Check & safely upgrade a modded instance's loader
  remove (rm) <TARGET>        Delete an instance and its files
  search (q)                  Search official remote Minecraft & mod loader versions
  alias (al) <a|rm|ls>        Manage quick-launch instance aliases
  export (ex) [TARGET] -o     Export an instance as a standard Modrinth `.mrpack`

Instance Content (defaults to active instance; all accept `-t, --target <TARGET>`):
  mod (m)                     Manage mods (ls / q / a / up / on / off / rm / fx)
  world (w)                   Manage singleplayer worlds (ls / in / ex / rm)
  server (sv)                 Manage servers.dat entries (ls / a / rm)
  resourcepack (rp)           Manage resource packs (ls / q / a / on / off / rm)
  shader (sh)                 Manage shader packs (ls / q / a / on / off / rm)

Options:
  -h, --help                  Show help information
"#
        .to_string()
    }
}

fn render_generic_subcommand_help(cmd: &Command, path: &[String]) -> String {
    let zh = is_zh();
    let full_cmd = path.join(" ");
    let mut out = String::new();

    let about = localized_command_about(path, cmd);
    if !about.is_empty() {
        out.push_str(&about);
        out.push_str("\n\n");
    }

    // Usage line
    let has_subs = cmd.get_subcommands().any(|s| !s.is_hide_set());
    let usage_lbl = tr("Usage:", "用法:");
    if has_subs {
        out.push_str(&format!("{usage_lbl}\n  {full_cmd} <ACTION> [ARGS] [OPTIONS]\n"));
    } else {
        let mut usage = format!("  {full_cmd}");
        for arg in cmd.get_positionals().filter(|a| !a.is_hide_set()) {
            let vn = arg
                .get_value_names()
                .and_then(|v| v.first().map(|s| s.to_string()))
                .unwrap_or_else(|| arg.get_id().as_str().to_ascii_uppercase());
            if arg.is_required_set() {
                usage.push_str(&format!(" <{vn}>"));
            } else {
                usage.push_str(&format!(" [{vn}]"));
            }
        }
        usage.push_str(" [OPTIONS]");
        out.push_str(&format!("{usage_lbl}\n{usage}\n"));
    }

    // Subcommands
    let subs: Vec<&Command> = cmd.get_subcommands().filter(|s| !s.is_hide_set()).collect();
    if !subs.is_empty() {
        out.push('\n');
        out.push_str(tr("Actions:", "子命令:"));
        out.push('\n');
        for sub in subs {
            let mut sub_path = path.to_vec();
            sub_path.push(sub.get_name().to_string());
            let aliases: Vec<&str> = sub.get_all_aliases().collect();
            let display = if aliases.is_empty() {
                sub.get_name().to_string()
            } else {
                format!("{} ({})", sub.get_name(), aliases.join(", "))
            };
            let desc = localized_command_about(&sub_path, sub);
            out.push_str(&format!("  {display:<22} {desc}\n"));
        }
    }

    // Positional arguments
    let positionals: Vec<_> = cmd.get_positionals().filter(|a| !a.is_hide_set()).collect();
    if !positionals.is_empty() {
        out.push('\n');
        out.push_str(tr("Arguments:", "参数:"));
        out.push('\n');
        for arg in positionals {
            let vn = arg
                .get_value_names()
                .and_then(|v| v.first().map(|s| s.to_string()))
                .unwrap_or_else(|| arg.get_id().as_str().to_ascii_uppercase());
            let tok = if arg.is_required_set() {
                format!("<{vn}>")
            } else {
                format!("[{vn}]")
            };
            let desc = localized_arg_help(arg.get_id().as_str(), arg);
            out.push_str(&format!("  {tok:<22} {desc}\n"));
        }
    }

    // Options (local non-global options + -h/--help)
    let opts: Vec<_> = cmd
        .get_opts()
        .filter(|a| !a.is_hide_set() && !a.is_global_set())
        .collect();
    out.push('\n');
    out.push_str(tr("Options:", "选项:"));
    out.push('\n');
    for opt in opts {
        let mut flag = String::new();
        if let Some(s) = opt.get_short() {
            flag.push_str(&format!("-{s}"));
            if opt.get_long().is_some() {
                flag.push_str(", ");
            }
        }
        if let Some(l) = opt.get_long() {
            flag.push_str(&format!("--{l}"));
        }
        if opt.get_action().takes_values() {
            if let Some(vn) = opt.get_value_names().and_then(|v| v.first()) {
                flag.push_str(&format!(" <{vn}>"));
            }
        }
        let desc = localized_arg_help(opt.get_id().as_str(), opt);
        out.push_str(&format!("  {flag:<26} {desc}\n"));
    }
    out.push_str(&format!(
        "  {:<26} {}\n",
        "-h, --help",
        if zh { "显示帮助信息" } else { "Show help" }
    ));

    out
}

fn localized_command_about(path: &[String], cmd: &Command) -> String {
    if !is_zh() {
        return cmd
            .get_about()
            .map(|s| s.to_string())
            .unwrap_or_default();
    }
    let key = path.join(" ");
    match key.as_str() {
        "wml auth" => "管理官方 Microsoft 正版账号（简写: wml a）",
        "wml auth login" => "登录官方 Microsoft 账号（设备码 OAuth2 + 正版所有权校验）",
        "wml auth logout" => "退出并清除指定账号的加密凭据",
        "wml auth list" => "列出所有已认证的正版账号",
        "wml auth info" => "查看当前或指定账号状态与令牌有效期",
        "wml auth use" => "切换默认登录账号",
        "wml auth update" => "刷新 OAuth2 与 Minecraft 令牌并重验所有权",
        "wml cfg" => "管理启动器全局配置 config.toml（简写: wml c）",
        "wml cfg init" => "运行交互式初始化向导并生成带注释的 config.toml",
        "wml cfg list" => "列出全部全局配置项",
        "wml cfg info" => "读取单个配置项的当前值",
        "wml cfg set" => "修改配置项（通过 toml_edit 自动保留注释与排版）",
        "wml cfg remove" => "将 config.toml 重置为默认配置",
        "wml cfg path" => "显示全部解析后的存储与凭据隔离路径",
        "wml java" => "管理本机与 Mojang 官方 Java 运行时（简写: wml j）",
        "wml java list" => "列出 WML 托管官方运行时及本机已探测 Java",
        "wml java add" => "下载并安装 Mojang 官方 Java 运行时（如 8 / 17 / 21）",
        "wml java use" => "设置全局默认 Java 模板（auto / 主版本 / 路径）",
        "wml java remove" => "移除已托管的 Mojang 官方 Java 运行时",
        "wml log" => "查看、导出与清理启动器与崩溃诊断日志（简写: wml lg）",
        "wml log list" => "列出近期会话日志与崩溃诊断包",
        "wml log export" => "导出脱敏后的诊断日志 .zip 压缩包",
        "wml log clean" => "清理较旧的会话日志",
        "wml tools" => "诊断工具与 ASCII 徽标（简写: wml t）",
        "wml tools banner" => "显示 WML ASCII 艺术字与当前版本/平台信息",
        "wml tools doctor" => "运行环境健康诊断（目录权限、凭据隔离、Java、Client ID、默认实例）",
        "wml inst run" => "启动游戏实例（默认启动当前默认实例）",
        "wml inst add" => "安装新版本实例或导入本地整合包（.mrpack / .zip / .tar.gz / .7z）",
        "wml inst list" => "列出全部已安装实例、数字 ID 与别名",
        "wml inst info" => "查看实例详情、有效配置与内容概览",
        "wml inst use" => "设置默认游戏实例",
        "wml inst set" => "修改实例配置（Java、内存、JVM、窗口、LWJGL/OpenAL、Quick Play）",
        "wml inst update" => "检查并安全升级 Mod 加载器版本（失败自动回滚）",
        "wml inst remove" => "永久删除实例及其目录文件",
        "wml inst search" => "检索官方远端 Minecraft 与加载器版本",
        "wml inst alias" => "管理实例快捷别名",
        "wml inst alias add" => "为实例绑定快捷别名",
        "wml inst alias remove" => "移除已有实例别名",
        "wml inst alias list" => "列出全部实例别名",
        "wml inst export" => "导出实例为标准 Modrinth .mrpack 整合包",
        "wml inst mod" => "管理实例 Mod（简写: wml i m）",
        "wml inst mod list" => "列出当前实例已安装的 Mod",
        "wml inst mod search" => "在 Modrinth 搜索与当前实例兼容的 Mod（支持翻页）",
        "wml inst mod add" => "批量安装一个或多个 Mod（Modrinth slug 或本地 .jar）",
        "wml inst mod update" => "检查或更新实例中的 Modrinth Mod",
        "wml inst mod enable" => "启用已禁用的 Mod",
        "wml inst mod disable" => "禁用 Mod 而不删除文件",
        "wml inst mod remove" => "删除指定 Mod",
        "wml inst mod fix" => "补全待手动下载的 CurseForge 受限 Mod（支持一键开网页与自动监听归位）",
        "wml inst world" => "管理实例世界存档 saves/（简写: wml i w）",
        "wml inst world list" => "列出实例中的世界存档",
        "wml inst world info" => "查看世界存档详情（level.dat NBT、文件数与大小）",
        "wml inst world export" => "将世界存档导出/备份为 .zip 压缩包",
        "wml inst world remove" => "永久删除指定世界存档",
        "wml inst server" => "管理实例服务器列表 servers.dat（简写: wml i sv）",
        "wml inst server list" => "列出 servers.dat 中保存的服务器",
        "wml inst server add" => "向 servers.dat 添加服务器条目",
        "wml inst server remove" => "按名称、地址或序号移除服务器",
        "wml inst resourcepack" => "管理实例材质包 resourcepacks/（简写: wml i rp）",
        "wml inst shader" => "管理实例光影包 shaderpacks/（简写: wml i sh）",
        _ => return cmd.get_about().map(|s| s.to_string()).unwrap_or_default(),
    }
    .to_string()
}

fn localized_arg_help(id: &str, arg: &clap::Arg) -> String {
    if !is_zh() {
        return arg.get_help().map(|s| s.to_string()).unwrap_or_default();
    }
    match id {
        "target" => "目标实例（数字 ID / 名称 / 别名 / default / latest，缺省为默认实例）",
        "java" => "指定 Java 策略（auto / 主版本如 21 / 可执行文件路径）",
        "max_memory" => "最大 JVM 堆内存（MiB，或 inherit）",
        "min_memory" => "最小 JVM 堆内存（MiB，或 inherit）",
        "no_isolate" => "本次操作禁用版本隔离",
        "with_log" => "在终端实时输出游戏标准输出与错误日志",
        "no_log" => "不在终端打印游戏日志（仍保存到日志文件）",
        "dry_run" => "仅输出解析后的启动命令而不真正启动游戏",
        "force" => "强制执行或跳过确认",
        "yes" => "跳过交互式确认提示",
        "check" => "仅检查更新而不执行下载或修改",
        "output" => "指定输出文件路径",
        "limit" => "每页或最多显示的条目数",
        "loader" => "Mod 加载器（vanilla | fabric | quilt | forge | neoforge）",
        "loader_version" => "指定 Mod 加载器版本（缺省自动选最新稳定版）",
        "select" => "安装完成后设为默认实例",
        "include_local" => "将未追踪的本地 Mod/资源包一并打包进 overrides/",
        "include_saves" => "将世界存档 saves/ 一并打包进 overrides/",
        "textures" => "服务器材质包策略（prompt | enabled | disabled）",
        "no_deps" => "跳过自动安装必需的 Modrinth 依赖 Mod",
        "concurrency" => "临时覆盖本次下载的最大并发数（1..=64）",
        "timeout" => "临时覆盖本次流式下载的空闲读取超时秒数（1..=600）",
        "from" => "额外指定待扫描的本地下载目录（默认自动扫描系统 Downloads 目录）",
        "scan_only" => "仅执行一次扫描归位，不进入交互式引导界面",
        _ => return arg.get_help().map(|s| s.to_string()).unwrap_or_default(),
    }
    .to_string()
}

/// Suggests one of the 6 v0.5.0 modules when the user typos a bare command name.
pub fn suggest_similar_command(input: &str) -> Option<&'static str> {
    let candidates = [
        "inst", "auth", "cfg", "java", "log", "tools",
    ];
    let lower = input.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let mut best: Option<(&'static str, usize)> = None;
    for &cand in &candidates {
        let dist = levenshtein(&lower, cand);
        if dist <= 2 && best.map(|(_, d)| dist < d).unwrap_or(true) {
            best = Some((cand, dist));
        }
    }
    best.map(|(c, _)| c)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut dp = vec![vec![0usize; bv.len() + 1]; av.len() + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=bv.len() {
        dp[0][j] = j;
    }
    for i in 1..=av.len() {
        for j in 1..=bv.len() {
            let cost = usize::from(av[i - 1] != bv[j - 1]);
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[av.len()][bv.len()]
}
