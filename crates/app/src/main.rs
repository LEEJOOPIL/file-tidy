//! 창을 띄우고, 뒤에서 태그와 메모가 든 DB를 열어 백업한다. 켤 때는 폴더를 훑지 않는다.
//!
//! 측정 스크립트는 창 제목을 보고 준비가 끝났는지 안다.

#![deny(unsafe_code)]
// 릴리스 실행 파일은 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod message;
#[allow(unsafe_code)]
mod native;
mod open;
mod state;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use state::AppState;
use tauri::{Manager, Url, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent};

fn main() -> tauri::Result<()> {
    // 두 개가 켜지면 백업과 훑기가 겹친다.
    if !native::is_first_instance() {
        native::show_message(message::ALREADY_RUNNING);
        return Ok(());
    }
    tauri::Builder::default()
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::scan_report,
            commands::add_folder,
            commands::remove_folder,
            commands::start_scan,
            commands::cancel_scan,
            commands::search,
            commands::file_details,
            commands::add_tag,
            commands::remove_tag,
            commands::save_memo,
            commands::set_unsaved,
            commands::all_tags,
            commands::retry_backup,
            commands::backup_choice,
            commands::restore_backup,
            commands::replace_backup,
            commands::open_file,
            commands::show_in_folder,
            commands::open_data_folder
        ])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("file-tidy")
                .inner_size(960.0, 640.0)
                .min_inner_size(360.0, 320.0)
                .on_navigation(is_app_url)
                .on_document_title_changed(|window, document_title| {
                    if let Some(title) = window_title(&document_title) {
                        // 실패하면 제목이 그대로라 측정 스크립트가 시간 초과로 알린다.
                        let _ = window.set_title(title);
                    }
                })
                .build()?;

            let app = app.handle().clone();
            // 끝나기를 기다리지 않는다. 결과는 화면이 `status`로 묻는다.
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<AppState>();
                match app.path().app_local_data_dir() {
                    Ok(folder) => state.start(&folder),
                    Err(_) => state.block(message::no_data_folder()),
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<AppState>().has_unsaved()
            {
                api.prevent_close();
                ask_to_close(window.clone());
            }
        })
        .run(tauri::generate_context!())
}

/// 저장하지 않은 글을 버리고 창을 닫을지 묻는다. 화면이 멈춰도 닫을 수 있게 화면이 아니라
/// Windows가 묻는다.
fn ask_to_close(window: Window) {
    static ASKING: AtomicBool = AtomicBool::new(false);
    if ASKING.swap(true, Relaxed) {
        return;
    }
    // 답을 기다리는 동안 창이 멈추지 않게 다른 스레드에서 묻는다.
    tauri::async_runtime::spawn_blocking(move || {
        let close = native::confirm(&window, message::CLOSE_UNSAVED);
        ASKING.store(false, Relaxed);
        if close {
            // `close`와 달리 다시 묻지 않는다. 실패하면 창이 남아 다시 닫을 수 있다.
            let _ = window.destroy();
        }
    });
}

/// 화면이 앱 주소 밖으로 옮겨 가지 못하게 한다. 창에 끌어다 놓은 파일도 열리지 않는다.
fn is_app_url(url: &Url) -> bool {
    // Tauri가 앱 화면을 내주는 주소는 운영체제마다 다르다.
    let (scheme, host) = if cfg!(windows) {
        ("http", "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    url.scheme() == scheme && url.host_str() == Some(host) && url.port().is_none()
}

/// 화면이 보낸 제목 가운데 정해 둔 두 개만 창 제목으로 쓴다.
fn window_title(document_title: &str) -> Option<&'static str> {
    ["file-tidy-ready", "file-tidy-csp-off"]
        .into_iter()
        .find(|title| *title == document_title)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-20261226-idle-measure REQ-1, REQ-2
    #[test]
    fn only_the_two_agreed_titles_reach_the_window() {
        assert_eq!(window_title("file-tidy-ready"), Some("file-tidy-ready"));
        assert_eq!(window_title("file-tidy-csp-off"), Some("file-tidy-csp-off"));

        for other in ["", "file-tidy", "File-Tidy-Ready", "file-tidy-ready "] {
            assert_eq!(window_title(other), None, "{other:?}");
        }
    }

    #[test]
    fn only_the_app_url_is_allowed() {
        let allowed = |url: &str| is_app_url(&Url::parse(url).unwrap());
        let (app, other_system) = if cfg!(windows) {
            ("http://tauri.localhost", "tauri://localhost")
        } else {
            ("tauri://localhost", "http://tauri.localhost")
        };
        for path in ["/", "/index.html", "/index.html?a#b"] {
            assert!(allowed(&format!("{app}{path}")), "{path}");
            assert!(!allowed(&format!("{other_system}{path}")), "{path}");
        }
        for other in [
            &format!("{app}:8080/"),
            &format!("{app}.example.com/"),
            "https://tauri.localhost/",
            "http://localhost/",
            "http://ipc.localhost/",
            "https://example.com/",
            "file:///C:/a.pdf",
            "about:blank",
            "data:text/html,a",
        ] {
            assert!(!allowed(other), "{other}");
        }
    }
}
