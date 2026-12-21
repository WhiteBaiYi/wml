mod commands;
mod state;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use tauri::http::{header, Response, StatusCode};
use tauri::Manager;

use state::GuiState;

fn handle_wmlbg_request(
    app: &tauri::AppHandle,
    req: tauri::http::Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let state = app.state::<GuiState>();
    let Ok((_, paths, _)) = state.load_config_and_paths() else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap();
    };
    let Some((file_path, _)) = commands::find_custom_bg_file(&paths.data_dir) else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap();
    };
    let Ok(mut file) = File::open(&file_path) else {
        return Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap();
    };
    let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = commands::mime_for_bg(&file_path);

    if let Some(range_val) = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = range_val.strip_prefix("bytes=") {
            let parts: Vec<&str> = spec.split('-').collect();
            let start: u64 = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
            let max_chunk: u64 = 4 * 1024 * 1024;
            let requested_end: u64 = parts
                .get(1)
                .and_then(|s| if s.is_empty() { None } else { s.parse().ok() })
                .unwrap_or_else(|| (start + max_chunk - 1).min(total_len.saturating_sub(1)));
            let end = requested_end.min(total_len.saturating_sub(1));

            if start <= end && start < total_len {
                let len = (end - start + 1) as usize;
                let mut buf = vec![0u8; len];
                if file.seek(SeekFrom::Start(start)).is_ok() && file.read_exact(&mut buf).is_ok() {
                    return Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::CONTENT_TYPE, mime)
                        .header(header::ACCEPT_RANGES, "bytes")
                        .header(header::CONTENT_LENGTH, len.to_string())
                        .header(
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{total_len}"),
                        )
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .body(buf)
                        .unwrap();
                }
            }
        }
    }

    let mut full = Vec::new();
    let _ = file.read_to_end(&mut full);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, full.len().to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(full)
        .unwrap()
}

#[cfg(windows)]
fn show_startup_error_box(title: &str, message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: isize,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    let text: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
    let caption: Vec<u16> = OsStr::new(title).encode_wide().chain(Some(0)).collect();
    unsafe {
        // MB_OK | MB_ICONERROR = 0x0000_0010
        MessageBoxW(0, text.as_ptr(), caption.as_ptr(), 0x10);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let gui_state = match GuiState::initialize() {
        Ok(s) => s,
        Err(err) => {
            let msg = format!(
                "WML 启动器初始化失败 / Failed to initialize WML:\n\n{err}\n\n如安装在只读目录，请尝试移动程序或检查用户目录权限。"
            );
            #[cfg(windows)]
            show_startup_error_box("WML Startup Error", &msg);
            eprintln!("{msg}");
            std::process::exit(1);
        }
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_uri_scheme_protocol("wmlbg", |ctx, req| {
            handle_wmlbg_request(ctx.app_handle(), req)
        })
        .manage(gui_state)
        .invoke_handler(tauri::generate_handler![
            commands::app_bootstrap,
            commands::cfg_set,
            commands::open_path_in_os,
            commands::inst_list,
            commands::inst_info,
            commands::inst_use,
            commands::inst_inspect_modpack,
            commands::inst_add,
            commands::inst_set,
            commands::inst_check_upgrade,
            commands::inst_upgrade,
            commands::inst_remove,
            commands::inst_export_mrpack,
            commands::inst_search_versions,
            commands::inst_preflight,
            commands::inst_launch,
            commands::inst_stop,
            commands::task_cancel,
            commands::mod_list,
            commands::mod_search,
            commands::mod_add,
            commands::mod_update,
            commands::mod_toggle,
            commands::mod_remove,
            commands::mod_pending_sync,
            commands::world_list,
            commands::world_export,
            commands::world_remove,
            commands::server_list,
            commands::server_add,
            commands::server_remove,
            commands::pack_list,
            commands::pack_search,
            commands::pack_add,
            commands::pack_toggle,
            commands::pack_remove,
            commands::auth_login,
            commands::auth_use,
            commands::auth_logout,
            commands::auth_refresh,
            commands::skin_profile,
            commands::skin_upload,
            commands::skin_reset,
            commands::cape_set,
            commands::cape_hide,
            commands::wardrobe_list,
            commands::wardrobe_import,
            commands::wardrobe_remove,
            commands::wardrobe_apply,
            commands::java_list,
            commands::java_add,
            commands::java_use,
            commands::java_remove,
            commands::log_list,
            commands::log_export,
            commands::log_clean,
            commands::tools_doctor,
            commands::bg_get,
            commands::bg_set,
        ])
        .run(tauri::generate_context!())
        .expect("error while running WML GUI");
}
