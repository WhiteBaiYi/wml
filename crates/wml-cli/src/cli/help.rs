use std::env;
use std::str::FromStr;

use clap::{Command, CommandFactory};
use wml_core::i18n::{is_zh, tr, LanguageSetting};

use crate::cli::args::Cli;

const ROOT_COMMAND_GROUPS: &[(&str, &str, &[&str])] = &[
    ("Play", "日常游玩", &["run", "install", "ls", "use"]),
    (
        "Manage",
        "资源管理",
        &["instance", "java", "auth", "config", "modpack"],
    ),
    ("Tools", "引导与排障", &["init", "logs"]),
];

/// Renders clean, scannable help text following `clig.dev` with:
/// - 3-section grouped layout on root `wml --help` (Play / Manage / Tools)
/// - At most 1 visible shorthand per command (`run (r)`, `instance (inst)`)
/// - Zero leakage of hidden legacy compatibility commands or aliases
/// - Automatic bilingual (Chinese / English) rendering
pub fn render_command_help(cmd: &Command, invoked_path: &[String]) -> String {
    let zh = is_zh();
    let mut out = String::new();

    let about_text = if zh {
        translate_about(cmd.get_name())
            .map(str::to_string)
            .or_else(|| cmd.get_about().map(|s| s.to_string()))
    } else {
        cmd.get_about().map(|s| s.to_string())
    };
    if let Some(about) = about_text {
        out.push_str(&format!("{about}\n\n"));
    }

    // Usage section
    out.push_str(tr("Usage:\n", "用法:\n"));
    let prog = if invoked_path.is_empty() {
        cmd.get_name().to_string()
    } else {
        invoked_path.join(" ")
    };

    let has_subcommands = cmd
        .get_subcommands()
        .any(|s| !s.is_hide_set() && s.get_name() != "help");
    let positionals: Vec<_> = cmd.get_positionals().filter(|a| !a.is_hide_set()).collect();

    if invoked_path.len() <= 1 && cmd.get_name() == "wml" {
        if zh {
            out.push_str("  wml [实例|ID|别名] [选项]       直接启动默认实例或指定实例\n");
            out.push_str("  wml <命令> [选项]               执行启动器子命令\n");
        } else {
            out.push_str(
                "  wml [INSTANCE|ID|ALIAS] [OPTIONS]  Launch default or specified instance\n",
            );
            out.push_str("  wml <COMMAND> [OPTIONS]            Run a launcher subcommand\n");
        }
    } else {
        let mut line = format!("  {prog}");
        for pos in &positionals {
            let name = pos
                .get_value_names()
                .and_then(|v| v.first())
                .map(|s| s.as_str())
                .unwrap_or(pos.get_id().as_str());
            if pos.is_required_set() {
                line.push_str(&format!(" <{name}>"));
            } else {
                line.push_str(&format!(" [{name}]"));
            }
        }
        if has_subcommands {
            line.push_str(tr(" <COMMAND>", " <子命令>"));
        }
        line.push_str(tr(" [OPTIONS]\n", " [选项]\n"));
        out.push_str(&line);
    }

    // Subcommands section
    if has_subcommands {
        if cmd.get_name() == "wml" {
            // Compute unified column width across all 3 root groups for clean alignment.
            let mut all_groups: Vec<(&str, Vec<(String, String)>)> = Vec::new();
            let mut max_left = 10usize;

            for &(en_title, zh_title, members) in ROOT_COMMAND_GROUPS {
                let mut rows = Vec::new();
                for &member_name in members {
                    if let Some(sub) = cmd
                        .get_subcommands()
                        .find(|s| !s.is_hide_set() && s.get_name() == member_name)
                    {
                        let left = format_cmd_label(sub);
                        max_left = max_left.max(left.len());
                        let desc = if zh {
                            translate_subcommand("wml", member_name)
                                .map(str::to_string)
                                .unwrap_or_else(|| {
                                    sub.get_about().map(|s| s.to_string()).unwrap_or_default()
                                })
                        } else {
                            sub.get_about().map(|s| s.to_string()).unwrap_or_default()
                        };
                        rows.push((left, desc));
                    }
                }
                if !rows.is_empty() {
                    all_groups.push((if zh { zh_title } else { en_title }, rows));
                }
            }

            let width = max_left + 3;
            for (heading, rows) in all_groups {
                out.push_str(&format!("\n{heading}:\n"));
                for (left, desc) in rows {
                    out.push_str(&format!("  {left:<width$}{desc}\n"));
                }
            }
        } else {
            out.push_str(tr("\nCommands:\n", "\n子命令:\n"));
            let mut rows: Vec<(String, String)> = Vec::new();
            for sub in cmd.get_subcommands() {
                if sub.is_hide_set() || sub.get_name() == "help" {
                    continue;
                }
                let left = format_cmd_label(sub);
                let desc = if zh {
                    translate_subcommand(cmd.get_name(), sub.get_name())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            sub.get_about().map(|s| s.to_string()).unwrap_or_default()
                        })
                } else {
                    sub.get_about().map(|s| s.to_string()).unwrap_or_default()
                };
                rows.push((left, desc));
            }
            let width = rows.iter().map(|(l, _)| l.len()).max().unwrap_or(10) + 3;
            for (left, desc) in rows {
                out.push_str(&format!("  {left:<width$}{desc}\n"));
            }
        }
    }

    // Positional Arguments section
    if !positionals.is_empty() {
        out.push_str(tr("\nArguments:\n", "\n参数:\n"));
        let mut rows: Vec<(String, String)> = Vec::new();
        for pos in positionals {
            let name = pos
                .get_value_names()
                .and_then(|v| v.first())
                .map(|s| s.as_str())
                .unwrap_or(pos.get_id().as_str());
            let left = if pos.is_required_set() {
                format!("<{name}>")
            } else {
                format!("[{name}]")
            };
            let desc = if zh {
                translate_arg(cmd.get_name(), pos.get_id().as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| pos.get_help().map(|s| s.to_string()).unwrap_or_default())
            } else {
                pos.get_help().map(|s| s.to_string()).unwrap_or_default()
            };
            rows.push((left, desc));
        }
        let width = rows.iter().map(|(l, _)| l.len()).max().unwrap_or(10) + 3;
        for (left, desc) in rows {
            out.push_str(&format!("  {left:<width$}{desc}\n"));
        }
    }

    // Grouped options (local Options first, then Launch Options, then Global Options)
    let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for arg in cmd.get_arguments() {
        if arg.is_positional() || arg.is_hide_set() {
            continue;
        }
        let raw_heading = arg.get_help_heading().unwrap_or("Options");

        let mut flags = String::new();
        if let Some(short) = arg.get_short() {
            flags.push('-');
            flags.push(short);
            if arg.get_long().is_some() {
                flags.push_str(", ");
            }
        }
        if let Some(long) = arg.get_long() {
            flags.push_str("--");
            flags.push_str(long);
        }
        if arg.get_action().takes_values() {
            let vname = arg
                .get_value_names()
                .and_then(|v| v.first())
                .map(|s| s.as_str())
                .unwrap_or("VALUE");
            flags.push_str(&format!(" <{vname}>"));
        }

        let mut desc = if zh {
            translate_arg(cmd.get_name(), arg.get_id().as_str())
                .map(str::to_string)
                .unwrap_or_else(|| arg.get_help().map(|s| s.to_string()).unwrap_or_default())
        } else {
            arg.get_help().map(|s| s.to_string()).unwrap_or_default()
        };

        if arg.get_action().takes_values() {
            let possible: Vec<String> = arg
                .get_possible_values()
                .into_iter()
                .filter(|v| !v.is_hide_set())
                .map(|v| v.get_name().to_string())
                .collect();
            if !possible.is_empty() {
                desc.push_str(&format!(" [{}]", possible.join("|")));
            }
        }

        if let Some((_, list)) = groups.iter_mut().find(|(h, _)| h == raw_heading) {
            list.push((flags, desc));
        } else {
            groups.push((raw_heading.to_string(), vec![(flags, desc)]));
        }
    }

    // Always append -h, --help and (on root) -V, --version under Options
    let help_row = (
        "-h, --help".to_string(),
        tr("Print help", "显示帮助信息").to_string(),
    );
    let version_row = (
        "-V, --version".to_string(),
        tr("Print version", "显示版本号").to_string(),
    );
    if let Some((_, list)) = groups.iter_mut().find(|(h, _)| h == "Options") {
        list.push(help_row);
        if cmd.get_name() == "wml" {
            list.push(version_row);
        }
    } else {
        let mut opts = vec![help_row];
        if cmd.get_name() == "wml" {
            opts.push(version_row);
        }
        groups.push(("Options".to_string(), opts));
    }

    groups.sort_by_key(|(h, _)| match h.as_str() {
        "Options" => 0,
        "Launch Options" => 1,
        "Global Options" => 2,
        _ => 3,
    });

    for (heading, rows) in groups {
        let display_heading = if zh {
            match heading.as_str() {
                "Options" => "选项",
                "Launch Options" => "启动选项",
                "Global Options" => "全局选项",
                other => other,
            }
        } else {
            heading.as_str()
        };
        out.push_str(&format!("\n{display_heading}:\n"));
        let width = rows.iter().map(|(l, _)| l.len()).max().unwrap_or(10) + 3;
        for (left, desc) in rows {
            out.push_str(&format!("  {left:<width$}{desc}\n"));
        }
    }

    if cmd.get_name() == "wml" {
        if zh {
            out.push_str("\n示例:\n");
            out.push_str("  wml                                     启动默认实例（未设置时展示帮助）\n");
            out.push_str("  wml auth login                          通过官方账号登录并校验游戏所有权\n");
            out.push_str("  wml i -s                                查询远端官方正式版列表\n");
            out.push_str("  wml i -s 26.2 -l fabric --limit 5       查询 Minecraft 26.2 的前 5 个 Fabric 版本\n");
            out.push_str("  wml i 1.21.4 -l neoforge -a nf --select 安装 NeoForge 1.21.4，别名 nf 并设为默认\n");
            out.push_str("  wml i pack.mrpack -a pack --select      直接安装本地整合包（.mrpack/.zip/.tar.gz/.7z）\n");
            out.push_str("  wml ls                                  列举本地已安装实例（含 ID 与别名）\n");
            out.push_str("  wml use 1                               将 1 号实例设为默认启动项\n");
            out.push_str("  wml inst set 1 --java 21 --memory 4096  修改 1 号实例的 instance.toml 配置\n");
            out.push_str("  wml inst rm 1                           删除 1 号实例及其文件\n");
            out.push_str("  wml java ls                             查看本机 Java 与 WML 官方托管运行时\n");
            out.push_str("  wml log export                          导出标准化压缩诊断日志包 (.zip)\n");
        } else if let Some(after) = cmd.get_after_help() {
            out.push_str(&format!("\n{after}\n"));
        }
    } else if let Some(after) = cmd.get_after_help() {
        out.push_str(&format!("\n{after}\n"));
    }

    out
}

/// Formats a command label using ONLY its visible alias (at most 1), never leaking hidden aliases.
fn format_cmd_label(sub: &Command) -> String {
    let name = sub.get_name();
    match sub.get_visible_aliases().next() {
        Some(alias) => format!("{name} ({alias})"),
        None => name.to_string(),
    }
}

fn translate_about(cmd_name: &str) -> Option<&'static str> {
    match cmd_name {
        "wml" => Some("WML - 跨平台命令行游戏启动器"),
        "run" => Some("直接启动默认实例或指定实例（需已完成正版认证与所有权校验）"),
        "install" => Some("统一安装与版本查询入口：安装游戏版本/本地整合包，或使用 `-s` 搜索远端版本与加载器"),
        "ls" => Some("列举本地已安装实例（含 ID、别名、状态与加载器）"),
        "use" => Some("设置直接输入 `wml` 时默认启动的实例（支持名称、别名或 ID）"),
        "instance" => Some("统一管理已安装实例（列表、详情、配置、默认切换、删除与别名）"),
        "java" => Some("管理本机 Java 与 Mojang 官方 Java 运行时（列举、安装、设为默认、移除）"),
        "auth" => Some("管理官方认证 Microsoft 账号（登录、登出、状态、刷新、列表与切换）"),
        "config" => Some("查看或修改主配置文件 `config.toml`（保留手写注释）"),
        "modpack" => Some("检查整合包清单或安装本地整合包/压缩包"),
        "init" => Some("运行首次初始化向导，扫描本机 Java 并生成带对应语言注释的 config.toml"),
        "versions" => Some("查询远端可用的 Minecraft 版本或 Mod 加载器版本"),
        "logs" => Some("查看、清理或导出标准化压缩错误诊断日志包"),
        "alias" => Some("管理已安装实例的自定义短别名"),
        _ => None,
    }
}

fn translate_subcommand(parent: &str, name: &str) -> Option<&'static str> {
    match (parent, name) {
        // Group 1: Play
        ("wml", "run") => Some("启动默认实例或指定实例（名称/别名/ID）"),
        ("wml", "install") => Some("安装游戏版本/整合包，或加 `-s` 搜索远端版本与加载器"),
        ("wml", "ls") => Some("列举本地已安装实例（含 ID、别名与状态）"),
        ("wml", "use") => Some("设置输入 `wml` 默认启动的实例"),
        // Group 2: Manage
        ("wml", "instance") => Some("管理实例（ls / info / set / use / rm / alias）"),
        ("wml", "java") => Some("管理本机与官方 Java 运行时（ls / install / use / rm）"),
        ("wml", "auth") => Some("管理官方正版账号（login / logout / status / refresh / ls / use）"),
        ("wml", "config") => Some("查看或修改主配置 config.toml（ls / get / set / reset / path）"),
        ("wml", "modpack") => Some("检查（inspect）或安装（install）整合包与压缩包"),
        // Group 3: Tools
        ("wml", "init") => Some("运行交互式初始化向导（语言、版本隔离、Java 扫描、登录）"),
        ("wml", "versions") => Some("查询远端游戏版本或 Mod 加载器版本"),
        ("wml", "logs") => Some("查看、导出（.zip）或清理诊断错误日志"),
        // Subcommands of instance
        ("instance", "ls") => Some("列举本地已安装实例"),
        ("instance", "info") => Some("查看实例详情与 instance.toml 生效配置"),
        ("instance", "set") => Some("修改单实例 instance.toml（Java、内存、JVM 参数、窗口尺寸等）"),
        ("instance", "use") => Some("将该实例设为默认启动项"),
        ("instance", "rm") => Some("删除实例及其目录文件"),
        ("instance", "alias") => Some("管理实例短别名（add / rm / ls）"),
        // Subcommands of alias
        ("alias", "add") => Some("为实例添加别名（例：`wml inst alias add 1 nf`）"),
        ("alias", "rm") => Some("删除已存在的实例别名"),
        ("alias", "ls") => Some("列举全部或指定实例的别名"),
        // Subcommands of java
        ("java", "ls") => Some("列出 WML 官方托管与本机检测到的 Java"),
        ("java", "install") => Some("从 Mojang 官方源下载并安装指定 Java（8/17/21/组件名）"),
        ("java", "use") => Some("设置 config.toml 默认 Java 模板（auto/主版本/路径）"),
        ("java", "rm") => Some("移除已托管的官方 Java 运行时"),
        // Subcommands of auth
        ("auth", "login") => Some("通过官方 OAuth2 设备码登录并校验游戏所有权"),
        ("auth", "logout") => Some("退出登录并移除保存的账号（留空默认移除当前账号）"),
        ("auth", "status") => Some("查看当前账号认证与正版所有权状态"),
        ("auth", "refresh") => Some("刷新当前账号令牌并重新校验游戏所有权"),
        ("auth", "ls") => Some("列举已认证的玩家账号"),
        ("auth", "use") => Some("切换当前激活的已认证账号"),
        // Subcommands of config
        ("config", "ls") => Some("显示全部配置项及当前值"),
        ("config", "get") => Some("获取单个配置项的值"),
        ("config", "set") => Some("修改单个配置项的值（保留 config.toml 注释）"),
        ("config", "reset") => Some("重置所有配置为默认值"),
        ("config", "path") => Some("显示配置/状态/数据/缓存/日志/安全凭据/Java 目录"),
        // Subcommands of modpack
        ("modpack", "inspect") => Some("检查压缩包格式与整合包清单（不执行安装）"),
        ("modpack", "install") => Some("安装整合包或解压压缩包到实例（也可直接用 `wml i <文件>`）"),
        // Subcommands of logs
        ("logs", "ls") => Some("列举最近的会话日志与压缩错误包"),
        ("logs", "export") => Some("导出标准化压缩诊断日志包（.zip）"),
        ("logs", "clean") => Some("清理旧的会话日志与错误包"),
        _ => None,
    }
}

fn translate_arg(cmd: &str, arg_id: &str) -> Option<&'static str> {
    match (cmd, arg_id) {
        (_, "lang") => Some("临时指定界面语言"),
        (_, "dir") => Some("覆盖数据存储根目录（Windows 默认 ./.wml，Linux 遵循 XDG 规范）"),
        (_, "json") => Some("在支持的子命令中输出标准 JSON 至 stdout"),
        (_, "quiet") => Some("静默模式：隐藏进度条与非必要提示"),
        (_, "verbose") => Some("提高诊断日志级别（-v 信息，-vv 调试）"),
        (_, "no_color") => Some("禁用终端 ANSI 彩色输出"),
        (_, "with_log") => Some("启动游戏时在终端实时输出游戏日志"),
        (_, "no_log") => Some("禁用终端实时日志输出（即使配置中已开启）"),
        (_, "java") => Some("指定 Java 路径、主版本号（如 8/17/21）或 auto"),
        (_, "memory") => Some("指定最大 JVM 堆内存（MiB；inst set 支持填 inherit 恢复继承）"),
        (_, "min_memory") => Some("指定最小 JVM 堆内存（MiB，或填 inherit 恢复继承）"),
        (_, "jvm_args") => Some("设置实例额外 JVM 参数（空格分隔，或填 inherit 恢复继承）"),
        (_, "width") => Some("设置实例窗口宽度（像素，或填 inherit）"),
        (_, "height") => Some("设置实例窗口高度（像素，或填 inherit）"),
        (_, "fullscreen") => Some("是否覆盖全屏模式（true/false/inherit）"),
        (_, "no_isolate") => Some("关闭版本隔离（与根目录共享游戏文件）"),
        (_, "dry_run") => Some("仅打印已脱敏的 Java 启动命令与参数，不真正启动游戏"),
        ("install", "target") => {
            Some("游戏版本号（如 1.21.4、26.2、latest）、搜索关键词（配合 -s）或本地整合包路径")
        }
        ("install", "search") => Some("搜索远端可用版本（默认查原版；配合 `<版本> -l <加载器>` 查加载器版本）"),
        ("install", "filter") | ("versions", "filter") => Some("按版本时期/类型筛选（配合 -s 使用）"),
        ("install", "limit") | ("versions", "limit") => Some("最多显示条数（配合 -s 使用，填 0 不限制）"),
        ("install", "name") => Some("自定义实例名称（默认 `<版本>`、`<加载器>-<版本>` 或整合包名）"),
        ("install", "aliases") => Some("为实例添加一个或多个短别名（可重复传入）"),
        ("install", "loader") => Some("指定要安装或搜索的 Mod 加载器（例：`wml i -s 26.2 -l fabric`）"),
        ("install", "loader_version") => Some("指定 Mod 加载器版本（默认最新稳定版）"),
        ("install", "select") => Some("安装完成后设为默认实例（直接输入 `wml` 启动）"),
        ("install", "force") => Some("若同名实例已存在则强制覆盖"),
        ("install", "into") => Some("将通用压缩包直接解压到已有实例（名称/别名/ID）"),
        ("versions", "search") => Some("按关键词筛选版本号"),
        ("versions", "loader") => Some("改为查询指定 Mod 加载器的可用版本"),
        ("versions", "mc_version") => Some("查询 `--loader` 版本时对应的游戏版本"),
        ("inspect", "archive") | ("install", "archive") => Some("整合包或压缩包文件路径"),
        ("add", "alias") | ("rm", "alias") => Some("实例别名（不可为纯数字或内置命令名）"),
        (_, "instance") => Some("目标实例的名称、别名或数字 ID（留空则使用默认实例）"),
        (_, "spec") => Some("Java 主版本号（8/17/21）、Mojang 运行时组件名、路径或 auto"),
        (_, "java_auto_download") => Some("是否免询问自动下载缺失官方 Java（true/false/inherit）"),
        (_, "isolate") => Some("是否开启该实例的版本隔离（true/false）"),
        (_, "yes") => Some("跳过危险操作确认提示"),
        (_, "output") => Some("指定导出 .zip 诊断包的输出路径"),
        (_, "key") => Some("配置项键名"),
        (_, "value") => Some("新的配置值"),
        (_, "username") => Some("目标账号用户名"),
        _ => None,
    }
}

/// Renders help for the root `wml` command.
pub fn render_root_help() -> String {
    let cmd = Cli::command();
    render_command_help(&cmd, &["wml".to_string()])
}

/// Resolves the deepest matching subcommand from raw CLI argv (handling both full names
/// and visible/hidden aliases) and returns `(command, invoked_path)`.
pub fn resolve_subcommand_from_args<'a>(
    root: &'a Command,
    raw_args: &[String],
) -> (&'a Command, Vec<String>) {
    let mut current = root;
    let mut path = vec!["wml".to_string()];

    let mut iter = raw_args.iter().skip(1).peekable();
    while let Some(tok) = iter.next() {
        if tok == "--" {
            break;
        }
        if matches!(tok.as_str(), "-d" | "--dir" | "--lang") {
            let _ = iter.next();
            continue;
        }
        if tok.starts_with('-') {
            continue;
        }

        if tok == "help" && path.len() == 1 {
            continue;
        }

        if let Some(sub) = find_subcommand_or_alias(current, tok) {
            path.push(tok.clone());
            current = sub;
        } else {
            break;
        }
    }

    (current, path)
}

fn find_subcommand_or_alias<'a>(cmd: &'a Command, token: &str) -> Option<&'a Command> {
    cmd.get_subcommands()
        .find(|sub| sub.get_name() == token || sub.get_all_aliases().any(|a| a == token))
}

/// Builds a concise, contextual `--help` suggestion based on what the user typed.
pub fn contextual_help_command(raw_args: &[String]) -> String {
    let root = Cli::command();
    let (_, path) = resolve_subcommand_from_args(&root, raw_args);
    format!("{} --help", path.join(" "))
}

/// Returns current process args as Strings for contextual help/error reporting.
pub fn current_raw_args() -> Vec<String> {
    env::args().collect()
}

/// Suggests a similar visible subcommand name if the user made a typo (e.g. `instal` -> `install`).
pub fn suggest_similar_command(input: &str) -> Option<String> {
    let root = Cli::command();
    let lower = input.to_ascii_lowercase();
    let mut best: Option<(usize, String)> = None;

    for sub in root.get_subcommands() {
        if sub.is_hide_set() {
            continue;
        }
        let name = sub.get_name();
        let dist = levenshtein(&lower, name);
        if dist <= 2 {
            match &best {
                Some((d, _)) if dist >= *d => {}
                _ => best = Some((dist, name.to_string())),
            }
        }
    }
    best.map(|(_, name)| name)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];

    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Pre-scans raw argv for `--lang <value>` or `--lang=<value>` so `--help` and parse errors
/// are already localized before clap finishes parsing.
pub fn parse_lang_from_raw_args(raw_args: &[String]) -> Option<LanguageSetting> {
    let mut iter = raw_args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--lang" {
            if let Some(val) = iter.next() {
                if let Ok(s) = <LanguageSetting as FromStr>::from_str(val) {
                    return Some(s);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--lang=") {
            if let Ok(s) = <LanguageSetting as FromStr>::from_str(val) {
                return Some(s);
            }
        }
    }
    None
}

/// Pre-scans raw argv for `-d`/`--dir` so config language can be loaded even for `--help`.
pub fn parse_dir_from_raw_args(raw_args: &[String]) -> Option<std::path::PathBuf> {
    let mut iter = raw_args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "-d" || arg == "--dir" {
            if let Some(val) = iter.next() {
                return Some(std::path::PathBuf::from(val));
            }
        } else if let Some(val) = arg.strip_prefix("--dir=") {
            return Some(std::path::PathBuf::from(val));
        }
    }
    env::var_os("WML_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wml_core::i18n::{set_language, Language};

    #[test]
    fn renders_three_groups_with_single_alias_and_zero_hidden_leakage() {
        set_language(Language::En);
        let help_en = render_root_help();
        assert!(help_en.contains("\nPlay:\n"));
        assert!(help_en.contains("\nManage:\n"));
        assert!(help_en.contains("\nTools:\n"));
        assert!(help_en.contains("run (r)"));
        assert!(help_en.contains("install (i)"));
        assert!(help_en.contains("instance (inst)"));
        assert!(help_en.contains("auth (acc)"));
        assert!(help_en.contains("config (cfg)"));
        assert!(help_en.contains("modpack (mp)"));
        assert!(help_en.contains("logs (log)"));
        // Hidden legacy commands & extra aliases MUST NOT appear in root help!
        assert!(!help_en.contains("  versions"));
        assert!(!help_en.contains("  launch"));
        assert!(!help_en.contains("  select"));
        assert!(!help_en.contains("  remove"));
        assert!(!help_en.contains("  alias"));
        assert!(!help_en.contains("  info"));
        assert!(!help_en.contains("  account"));
        assert!(!help_en.contains("[aliases:"));

        set_language(Language::Zh);
        let help_zh = render_root_help();
        assert!(help_zh.contains("\n日常游玩:\n"));
        assert!(help_zh.contains("\n资源管理:\n"));
        assert!(help_zh.contains("\n引导与排障:\n"));
        assert!(help_zh.contains("run (r)"));
        assert!(help_zh.contains("instance (inst)"));
        assert!(help_zh.contains("跨平台命令行游戏启动器"));
        set_language(Language::En);
    }

    #[test]
    fn builds_contextual_help_hint_for_short_subcommands() {
        let args = vec!["wml".into(), "i".into()];
        assert_eq!(contextual_help_command(&args), "wml i --help");

        let args2 = vec![
            "wml".into(),
            "--lang".into(),
            "zh".into(),
            "--dir".into(),
            "/tmp".into(),
            "inst".into(),
            "set".into(),
        ];
        assert_eq!(contextual_help_command(&args2), "wml inst set --help");

        let args3 = vec!["wml".into(), "--unknown".into()];
        assert_eq!(contextual_help_command(&args3), "wml --help");
    }

    #[test]
    fn suggests_close_visible_subcommand_typos() {
        assert_eq!(suggest_similar_command("instal").as_deref(), Some("install"));
        assert_eq!(suggest_similar_command("instnce").as_deref(), Some("instance"));
        assert_eq!(suggest_similar_command("my-survival-world"), None);
    }
}
