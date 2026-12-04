use std::env;

use clap::{Command, CommandFactory};

use crate::cli::args::Cli;
use crate::i18n::{is_zh, tr};

/// Renders clean, scannable help text following `clig.dev` with compact alias notation:
/// `  launch (r,run,start)   Launch an installed Minecraft instance directly`
/// Automatically translates headings, descriptions, options, and examples when language is `zh`.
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
            out.push_str("  wml [INSTANCE|ID|ALIAS] [OPTIONS]  Launch default or specified instance\n");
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

    // Subcommands section with `name (alias1,alias2)` format
    if has_subcommands {
        out.push_str(tr("\nCommands:\n", "\n命令:\n"));
        let mut rows: Vec<(String, String)> = Vec::new();
        for sub in cmd.get_subcommands() {
            if sub.is_hide_set() {
                continue;
            }
            let name = sub.get_name();
            let aliases: Vec<&str> = sub.get_all_aliases().collect();
            let left = if aliases.is_empty() {
                name.to_string()
            } else {
                format!("{name} ({})", aliases.join(","))
            };
            let desc = if zh {
                translate_subcommand(cmd.get_name(), name)
                    .map(str::to_string)
                    .unwrap_or_else(|| sub.get_about().map(|s| s.to_string()).unwrap_or_default())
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
            out.push_str("  wml                                     启动默认实例（首次运行则展示帮助）\n");
            out.push_str("  wml acc login                           通过官方账号登录并验证游戏所有权\n");
            out.push_str("  wml 1                                   通过数字 ID 直接启动 1 号实例\n");
            out.push_str("  wml nf --with-log                       通过别名 'nf' 启动并实时输出游戏日志\n");
            out.push_str("  wml i 1.21.4 -l neoforge -a nf --select 安装 NeoForge 1.21.4，别名 nf 并设为默认\n");
            out.push_str("  wml al add 1 survival                   为 1 号实例添加别名 'survival'\n");
            out.push_str("  wml ls                                  列举本地已安装实例（含 ID 与别名）\n");
            out.push_str("  wml ver --type release --limit 15       查看近期官方正式版\n");
            out.push_str("  wml mp i pack.mrpack -a pack --select   安装 Modrinth / CurseForge / 7z / tar.gz 整合包\n");
            out.push_str("  wml log export                          导出标准化压缩诊断日志包 (.zip)\n");
        } else if let Some(after) = cmd.get_after_help() {
            out.push_str(&format!("\n{after}\n"));
        }
    } else if let Some(after) = cmd.get_after_help() {
        out.push_str(&format!("\n{after}\n"));
    }

    out
}

fn translate_about(cmd_name: &str) -> Option<&'static str> {
    match cmd_name {
        "wml" => Some("WML - 跨平台命令行游戏启动器"),
        "launch" => Some("直接启动已安装的游戏实例（需先完成正版账号认证与所有权校验）"),
        "install" => Some("安装原版或带 Fabric / Quilt / Forge / NeoForge 的游戏实例"),
        "list" => Some("列举本地已安装实例（含 ID、别名与状态），加 --remote 可查远端版本"),
        "versions" => Some("列举远端可用的游戏版本或 Mod 加载器版本"),
        "modpack" => Some("检查或安装多格式整合包与压缩包（.mrpack/.zip/.tar.gz/.7z）"),
        "alias" => Some("管理已安装实例的自定义别名"),
        "select" => Some("设置直接输入 `wml` 时默认启动的实例（支持名称、别名或 ID）"),
        "info" => Some("查看已安装实例的详细信息（支持名称、别名或 ID）"),
        "remove" => Some("删除已安装实例及其目录文件（支持名称、别名或 ID）"),
        "account" => Some("管理已认证的玩家账号（启动前必须验证正版所有权）"),
        "config" => Some("查看或修改持久化配置项"),
        "logs" => Some("查看、清理或导出标准化压缩错误诊断日志包"),
        _ => None,
    }
}

fn translate_subcommand(parent: &str, name: &str) -> Option<&'static str> {
    match (parent, name) {
        ("wml", "launch") => Some("直接启动已安装实例（支持名称、别名或 ID）"),
        ("wml", "install") => Some("安装原版或 Fabric / Quilt / Forge / NeoForge 实例"),
        ("wml", "list") => Some("列举本地实例（含 ID 与别名），或加 --remote 查远端"),
        ("wml", "versions") => Some("列举远端游戏版本或 Mod 加载器版本"),
        ("wml", "modpack") => Some("检查或安装整合包与压缩包（.mrpack/.zip/.tar.gz/.7z）"),
        ("wml", "alias") => Some("管理实例自定义别名（增删查）"),
        ("wml", "select") => Some("设置输入 `wml` 默认启动的实例（支持名称/别名/ID）"),
        ("wml", "info") => Some("查看实例详细信息（支持名称/别名/ID）"),
        ("wml", "remove") => Some("删除已安装实例及其文件（支持名称/别名/ID）"),
        ("wml", "account") => Some("管理官方认证账号与正版所有权状态"),
        ("wml", "config") => Some("查看或修改 WML 持久化配置"),
        ("wml", "logs") => Some("查看与导出标准化压缩错误诊断日志包"),
        ("modpack", "install") => Some("安装整合包或解压压缩包到实例"),
        ("modpack", "inspect") => Some("检查压缩包格式与整合包清单（不执行安装）"),
        ("alias", "add") => Some("为实例添加别名（例：`wml al add 1 nf`）"),
        ("alias", "remove") => Some("删除已存在的实例别名"),
        ("alias", "list") => Some("列举所有或指定实例的别名"),
        ("account", "login") => Some("通过官方 OAuth2 设备码登录并校验游戏所有权"),
        ("account", "refresh") => Some("刷新当前账号令牌并重新校验游戏所有权"),
        ("account", "status") => Some("查看当前账号认证与所有权校验状态"),
        ("account", "list") => Some("列举已认证的玩家账号"),
        ("account", "select") => Some("切换当前激活的已认证账号"),
        ("account", "remove") => Some("退出登录并移除已保存账号"),
        ("config", "show") => Some("显示全部配置项及当前值"),
        ("config", "get") => Some("获取单个配置项的值"),
        ("config", "set") => Some("修改单个配置项的值"),
        ("config", "reset") => Some("重置所有配置为默认值"),
        ("config", "path") => Some("显示当前生效的配置/数据/缓存/日志目录"),
        ("logs", "list") => Some("列举最近的会话日志与压缩错误包"),
        ("logs", "export") => Some("导出标准化压缩诊断日志包（.zip）"),
        ("logs", "clean") => Some("清理旧的会话日志与错误包"),
        _ => None,
    }
}

fn translate_arg(cmd: &str, arg_id: &str) -> Option<&'static str> {
    match (cmd, arg_id) {
        (_, "lang") => Some("临时指定界面语言"),
        (_, "dir") => Some("覆盖数据存储根目录（Windows 默认 ./.wml，Linux 遵循 XDG 规范）"),
        (_, "mirror") => Some("临时覆盖下载源镜像"),
        (_, "json") => Some("在支持的子命令中输出标准 JSON 至 stdout"),
        (_, "quiet") => Some("静默模式：隐藏进度条与非必要提示"),
        (_, "verbose") => Some("提高诊断日志级别（-v 信息，-vv 调试）"),
        (_, "no_color") => Some("禁用终端 ANSI 彩色输出"),
        (_, "with_log") => Some("启动游戏时在终端实时输出游戏日志"),
        (_, "no_log") => Some("禁用终端实时日志输出（即使配置中已开启）"),
        (_, "java") => Some("指定本次使用的 Java 可执行文件路径"),
        (_, "memory") => Some("指定本次启动的最大 JVM 堆内存（单位 MiB）"),
        (_, "no_isolate") => Some("关闭版本隔离（与根目录共享游戏文件）"),
        (_, "dry_run") => Some("仅打印已脱敏的 Java 启动命令与参数，不真正启动游戏"),
        ("install", "version") => Some("目标版本号（如 1.21.4、1.12.2、b1.7.3、latest）"),
        ("install", "name") => Some("自定义实例名称（默认 `<版本>` 或 `<加载器>-<版本>`）"),
        ("install", "aliases") => Some("为实例添加一个或多个短别名（可重复传入）"),
        ("install", "loader") => Some("选择要安装的 Mod 加载器"),
        ("install", "loader_version") => Some("指定 Mod 加载器版本（默认最新稳定版）"),
        ("install", "select") => Some("安装完成后设为默认实例（直接输入 `wml` 启动）"),
        ("install", "force") => Some("若同名实例已存在则强制覆盖"),
        ("list", "remote") => Some("列举远端可安装的版本而非本地实例"),
        ("list", "filter") | ("versions", "filter") => Some("按版本时期/类型筛选"),
        ("list", "search") | ("versions", "search") => Some("按关键词筛选版本号"),
        ("list", "limit") | ("versions", "limit") => Some("最多显示条数（versions 中填 0 不限制）"),
        ("versions", "loader") => Some("改为查询指定 Mod 加载器的可用版本"),
        ("versions", "mc_version") => Some("查询 `--loader` 版本时对应的游戏版本"),
        ("install", "archive") | ("inspect", "archive") => Some("整合包或压缩包文件路径"),
        ("install", "into") => Some("将通用压缩包直接解压到已有实例（名称/别名/ID）"),
        ("add", "alias") | ("remove", "alias") => Some("实例别名（不可为纯数字或内置命令名）"),
        (_, "instance") => Some("目标实例的名称、别名或数字 ID（留空则使用默认实例）"),
        (_, "yes") => Some("跳过危险操作确认提示"),
        (_, "output") => Some("指定导出 .zip 诊断包的输出路径"),
        (_, "key") => Some("配置项键名"),
        (_, "value") => Some("新的配置值"),
        _ => None,
    }
}

/// Renders help for the root `wml` command.
pub fn render_root_help() -> String {
    let cmd = Cli::command();
    render_command_help(&cmd, &["wml".to_string()])
}

/// Resolves the deepest matching subcommand from raw CLI argv (handling both full names
/// and aliases like `wml i --help` or `wml mp i --help`) and returns `(command, invoked_path)`.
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
        if matches!(tok.as_str(), "-d" | "--dir" | "--mirror" | "--lang") {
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

/// Builds a concise, contextual `--help` suggestion based on what the user typed
/// (e.g., `wml i --help`, `wml mp i --help`, or `wml --help`).
pub fn contextual_help_command(raw_args: &[String]) -> String {
    let root = Cli::command();
    let (_, path) = resolve_subcommand_from_args(&root, raw_args);
    format!("{} --help", path.join(" "))
}

/// Returns current process args as Strings for contextual help/error reporting.
pub fn current_raw_args() -> Vec<String> {
    env::args().collect()
}

/// Returns true if `token` matches any built-in root subcommand or subcommand alias.
pub fn is_reserved_command_name(token: &str) -> bool {
    let root = Cli::command();
    token.eq_ignore_ascii_case("help")
        || root.get_subcommands().any(|sub| {
            sub.get_name().eq_ignore_ascii_case(token)
                || sub
                    .get_all_aliases()
                    .any(|a| a.eq_ignore_ascii_case(token))
        })
}

/// Suggests a similar subcommand name if the user made a typo (e.g. `instal` -> `install`).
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Language};

    #[test]
    fn renders_compact_parenthesized_aliases_in_en_and_zh() {
        set_language(Language::En);
        let help_en = render_root_help();
        assert!(help_en.contains("launch (r,run,start)"));
        assert!(help_en.contains("install (i,add)"));
        assert!(help_en.contains("Commands:"));
        assert!(!help_en.contains("[aliases:"));

        set_language(Language::Zh);
        let help_zh = render_root_help();
        assert!(help_zh.contains("launch (r,run,start)"));
        assert!(help_zh.contains("命令:"));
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
            "mp".into(),
            "i".into(),
        ];
        assert_eq!(contextual_help_command(&args2), "wml mp i --help");

        let args3 = vec!["wml".into(), "--unknown".into()];
        assert_eq!(contextual_help_command(&args3), "wml --help");
    }

    #[test]
    fn suggests_close_subcommand_typos() {
        assert_eq!(suggest_similar_command("instal").as_deref(), Some("install"));
        assert_eq!(suggest_similar_command("launc").as_deref(), Some("launch"));
        assert_eq!(suggest_similar_command("my-survival-world"), None);
    }
}
