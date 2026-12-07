use std::io::{self, IsTerminal, Write};

use wml_core::auth::{login_microsoft_device_code, resolve_client_id};
use wml_core::config::Config;
use wml_core::error::{Result, WmlError};
use wml_core::i18n::{
    detect_system_language, is_zh, resolve_language, set_language, Language, LanguageSetting,
};
use wml_core::launch::{discover_all_javas, install_official_java_runtime, JavaSource};

use crate::cli::AppContext;

/// Returns true when we should automatically launch the first-run setup wizard.
pub fn should_auto_run_init_wizard(
    has_config_toml: bool,
    has_legacy_json: bool,
    json_mode: bool,
    quiet: bool,
    is_explicit_init_cmd: bool,
) -> bool {
    if has_config_toml || has_legacy_json || json_mode || quiet || is_explicit_init_cmd {
        return false;
    }
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Interactive setup wizard:
/// 1. Select default language (`auto` / `zh` / `en`)
/// 2. Select whether version isolation is enabled by default
/// 3. Scan local & managed Java installations first; NEVER auto-download unless user explicitly confirms
/// 4. Generate `config.toml` with comments localized to the selected language (`auto_download = false`)
/// 5. Optionally prompt to sign in with an official Microsoft account right away
pub async fn run_init_wizard(ctx: &mut AppContext, force: bool) -> Result<()> {
    let config_path = ctx.paths.config_file();
    if config_path.exists() && !force {
        if !io::stdin().is_terminal() {
            return Err(WmlError::Config(if is_zh() {
                "配置文件已存在；在非交互模式下请使用 `wml init --force` 覆盖。".into()
            } else {
                "Configuration already exists; pass `--force` to overwrite in non-interactive mode."
                    .into()
            }));
        }
        let prompt = if is_zh() {
            format!(
                "检测到已有配置文件 '{}'，是否重新初始化并覆盖？[y/N]: ",
                config_path.display()
            )
        } else {
            format!(
                "Configuration '{}' already exists. Re-initialize and overwrite? [y/N]: ",
                config_path.display()
            )
        };
        if !prompt_yes_no(&prompt, false)? {
            return Err(WmlError::Cancelled);
        }
    }

    if !io::stdin().is_terminal() {
        let lang = ctx.resolved.language;
        ctx.config.save_with_comments(&config_path, lang)?;
        if ctx.json {
            println!(
                "{}",
                serde_json::json!({
                    "initialized": true,
                    "config_file": config_path,
                    "language": ctx.config.language,
                    "isolate_versions": ctx.config.isolate_versions,
                    "java_auto_download": ctx.config.java.auto_download,
                })
            );
        }
        return Ok(());
    }

    let initial_zh = is_zh();
    if initial_zh {
        eprintln!("\n=== 欢迎使用 WML 首次初始化向导 ===");
        eprintln!("（直接按回车即可采用括号中的默认值，默认不会自动下载任何文件）\n");
    } else {
        eprintln!("\n=== Welcome to the WML First-Run Setup Wizard ===");
        eprintln!("(Press Enter to accept defaults; WML will NOT download anything automatically)\n");
    }

    // 1. Default language
    let lang_prompt = if initial_zh {
        "1) 默认界面语言 [1: auto(跟随系统), 2: zh(简体中文), 3: en(English)] (默认 auto): "
    } else {
        "1) Default language [1: auto(system), 2: zh(Simplified Chinese), 3: en(English)] (default auto): "
    };
    let lang_input = prompt_line(lang_prompt)?;
    let chosen_setting = match lang_input.trim().to_ascii_lowercase().as_str() {
        "" | "1" | "auto" => LanguageSetting::Auto,
        "2" | "zh" | "zh-cn" | "cn" | "chinese" => LanguageSetting::Zh,
        "3" | "en" | "en-us" | "english" => LanguageSetting::En,
        _ => LanguageSetting::Auto,
    };

    let effective_lang: Language = match chosen_setting {
        LanguageSetting::Auto => detect_system_language(),
        LanguageSetting::Zh => Language::Zh,
        LanguageSetting::En => Language::En,
    };
    set_language(effective_lang);

    // 2. Default version isolation
    let iso_prompt = if effective_lang == Language::Zh {
        "2) 是否默认开启版本隔离（每个实例独立目录）？[Y/n]: "
    } else {
        "2) Enable version isolation by default (separate directory per instance)? [Y/n]: "
    };
    let isolate_versions = prompt_yes_no(iso_prompt, true)?;

    // 3. Scan local Java FIRST before ever asking about downloads!
    let discovered_javas = discover_all_javas(&ctx.paths);
    let mut chosen_java_selection = "auto".to_string();
    if !discovered_javas.is_empty() {
        if effective_lang == Language::Zh {
            eprintln!("\n3) 已在你的电脑上检测到 {} 个 Java 运行时：", discovered_javas.len());
            for (idx, rt) in discovered_javas.iter().enumerate() {
                let src = match rt.source {
                    JavaSource::Managed => "官方托管",
                    JavaSource::System => "系统本机",
                };
                eprintln!(
                    "   [{}] Java {} ({}, {}) -> {}",
                    idx + 1,
                    rt.major_version,
                    rt.raw_version,
                    src,
                    rt.path.display()
                );
            }
            let pick = prompt_line(
                "   默认 Java 模板 [回车保持 auto(自动匹配系统 Java)，或输入序号绑定指定 Java]: ",
            )?;
            if let Ok(num) = pick.trim().parse::<usize>() {
                if num >= 1 && num <= discovered_javas.len() {
                    chosen_java_selection = discovered_javas[num - 1].path.display().to_string();
                }
            }
        } else {
            eprintln!("\n3) Found {} Java runtime(s) on your computer:", discovered_javas.len());
            for (idx, rt) in discovered_javas.iter().enumerate() {
                let src = match rt.source {
                    JavaSource::Managed => "managed",
                    JavaSource::System => "system",
                };
                eprintln!(
                    "   [{}] Java {} ({}, {}) -> {}",
                    idx + 1,
                    rt.major_version,
                    rt.raw_version,
                    src,
                    rt.path.display()
                );
            }
            let pick = prompt_line(
                "   Default Java template [Enter for auto (auto-match local Java), or enter a number]: ",
            )?;
            if let Ok(num) = pick.trim().parse::<usize>() {
                if num >= 1 && num <= discovered_javas.len() {
                    chosen_java_selection = discovered_javas[num - 1].path.display().to_string();
                }
            }
        }
    } else {
        if effective_lang == Language::Zh {
            eprintln!("\n3) 未在你的电脑上检测到已安装的 Java 运行时。");
        } else {
            eprintln!("\n3) No existing Java runtime was detected on your computer.");
        }
        let dl_prompt = if effective_lang == Language::Zh {
            "   是否现在从 Mojang 官方源下载 Java 21 运行时？[y/N]: "
        } else {
            "   Download the official Mojang Java 21 runtime now? [y/N]: "
        };
        if prompt_yes_no(dl_prompt, false)? {
            match ctx.downloader() {
                Ok(dl) => {
                    let sink = ctx.sink(3);
                    match install_official_java_runtime("21", &ctx.paths, &dl, &sink).await {
                        Ok((_, rt)) => {
                            if effective_lang == Language::Zh {
                                eprintln!(
                                    "   已下载并托管官方 Java {}: {}",
                                    rt.raw_version,
                                    rt.path.display()
                                );
                            } else {
                                eprintln!(
                                    "   Installed official Java {}: {}",
                                    rt.raw_version,
                                    rt.path.display()
                                );
                            }
                        }
                        Err(err) => {
                            if effective_lang == Language::Zh {
                                eprintln!("   下载官方 Java 未完成（{err}），你稍后可运行 `wml java install 21` 重试。");
                            } else {
                                eprintln!("   Java download skipped ({err}); you can run `wml java install 21` later.");
                            }
                        }
                    }
                }
                Err(err) => {
                    eprintln!("   {err}");
                }
            }
        }
    }

    let mut new_cfg = Config::default();
    new_cfg.language = chosen_setting;
    new_cfg.isolate_versions = isolate_versions;
    new_cfg.java.selection = chosen_java_selection;
    new_cfg.java.auto_download = false;
    new_cfg.save_with_comments(&config_path, effective_lang)?;

    ctx.config = new_cfg;
    ctx.resolved.language = resolve_language(None, ctx.env.lang, ctx.config.language);
    ctx.resolved.isolate_versions = ctx.config.isolate_versions;
    ctx.resolved.java_auto_download = ctx.config.java.auto_download;

    if effective_lang == Language::Zh {
        eprintln!(
            "\n已生成配置文件: {}（注释语言：简体中文）",
            config_path.display()
        );
    } else {
        eprintln!(
            "\nGenerated configuration: {} (comments: English)",
            config_path.display()
        );
    }

    // 4. Ask whether to sign in to an official Microsoft account now
    let login_prompt = if effective_lang == Language::Zh {
        "4) 是否现在登录官方 Microsoft 正版账号？[y/N]: "
    } else {
        "4) Would you like to sign in with your official Microsoft account now? [y/N]: "
    };
    if prompt_yes_no(login_prompt, false)? {
        match resolve_client_id(
            ctx.config.msa_client_id.as_deref(),
            ctx.env.msa_client_id.as_deref(),
        ) {
            Ok(client_id) => {
                let sink = ctx.sink(1);
                match login_microsoft_device_code(&client_id, &sink).await {
                    Ok(account) => {
                        let outcome = ctx.accounts.save_account(&account)?;
                        if let Some(notice) = outcome.first_fallback_notice {
                            eprintln!("! {notice}");
                        }
                        ctx.state.selected_account = Some(account.username.clone());
                        ctx.state.save(&ctx.paths.state_file())?;
                        if effective_lang == Language::Zh {
                            eprintln!(
                                "登录并校验正版所有权成功: {} (UUID: {})\n",
                                account.username, account.uuid
                            );
                        } else {
                            eprintln!(
                                "Signed in and verified game ownership: {} (UUID: {})\n",
                                account.username, account.uuid
                            );
                        }
                    }
                    Err(err) => {
                        if effective_lang == Language::Zh {
                            eprintln!("登录未完成（{err}），你稍后可随时运行 `wml auth login` 登录。\n");
                        } else {
                            eprintln!("Sign-in skipped ({err}). You can sign in later with `wml auth login`.\n");
                        }
                    }
                }
            }
            Err(err) => {
                if effective_lang == Language::Zh {
                    eprintln!("暂无法登录（{err}），你稍后可运行 `wml auth login`。\n");
                } else {
                    eprintln!("Cannot sign in yet ({err}). You can sign in later with `wml auth login`.\n");
                }
            }
        }
    } else if effective_lang == Language::Zh {
        eprintln!("初始化完成！你可随时运行 `wml auth login` 登录账号，或运行 `wml i latest --select` 安装游戏。\n");
    } else {
        eprintln!("Setup complete! Run `wml auth login` anytime to sign in, or `wml i latest --select` to install.\n");
    }

    Ok(())
}

pub fn prompt_line(prompt: &str) -> Result<String> {
    eprint!("{prompt}");
    let _ = io::stderr().flush();
    let mut buf = String::new();
    io::stdin().read_line(&mut buf)?;
    Ok(buf)
}

pub fn prompt_yes_no(prompt: &str, default_yes: bool) -> Result<bool> {
    let raw = prompt_line(prompt)?;
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(default_yes);
    }
    Ok(matches!(trimmed.as_str(), "y" | "yes" | "1" | "true"))
}
