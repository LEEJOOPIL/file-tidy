//! 창을 띄우고, 뒤에서 태그와 메모, 정리용 폴더와 노트가 든 DB를 열어 백업한다. 켤 때는 폴더를 훑지 않는다.
//!
//! 창 제목에 버전이 붙으면 준비가 끝난 것이다. 측정과 설치 확인 스크립트가 이것을 기다린다.
//! 앱 이름은 `tauri.conf.json`의 `productName`에서만 온다.

#![deny(unsafe_code)]
// 릴리스 실행 파일은 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod drops;
mod message;
#[allow(unsafe_code)]
mod native;
mod open;
mod state;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use drops::Spot;
use state::AppState;
use tauri::{
    DragDropEvent, Manager, PhysicalPosition, Url, WebviewUrl, WebviewWindowBuilder, Window,
    WindowEvent,
};

fn main() -> tauri::Result<()> {
    let context = tauri::generate_context!();
    // 두 개가 켜지면 백업과 훑기가 겹친다.
    if !native::is_first_instance() {
        native::show_message(&context.package_info().name, message::ALREADY_RUNNING);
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
            commands::tidy_folders,
            commands::tidy_contents,
            commands::create_tidy_folder,
            commands::rename_tidy_folder,
            commands::tidy_folder_size,
            commands::delete_tidy_folder,
            commands::watch_drops,
            commands::forget_drop,
            commands::link_dropped,
            commands::unlink_file,
            commands::create_note,
            commands::read_note,
            commands::save_note,
            commands::delete_note,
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
                .title(&app.package_info().name)
                .inner_size(960.0, 640.0)
                .min_inner_size(360.0, 320.0)
                .on_navigation(is_app_url)
                .on_document_title_changed(|window, signal| {
                    let package = window.package_info();
                    let version = package.version.to_string();
                    if let Some(title) = window_title(&signal, &package.name, &version) {
                        // 실패하면 제목이 그대로라 측정 스크립트가 시간 초과로 알린다.
                        let _ = window.set_title(&title);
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
            if let WindowEvent::DragDrop(event) = event {
                on_drag(window, event);
            }
        })
        .run(context)
}

/// 파일을 창 위로 끌거나 놓았다. 경로는 프로그램에만 두고 화면에는 자리만 알린다.
fn on_drag(window: &Window, event: &DragDropEvent) {
    let drops = &window.state::<AppState>().drops;
    let spot = |at: &PhysicalPosition<f64>| {
        let size = window.inner_size().ok()?;
        let scale = window.scale_factor().ok()?;
        // macOS는 이름과 달리 물리 픽셀이 아니라 배율을 곱하지 않은 값을 준다.
        let in_points = cfg!(target_os = "macos");
        Spot::new((at.x, at.y), (size.width, size.height), scale, in_points)
    };
    match event {
        DragDropEvent::Enter { position, .. } | DragDropEvent::Over { position } => {
            if let Some(at) = spot(position) {
                drops.over(at);
            }
        }
        DragDropEvent::Drop { paths, position } => match spot(position) {
            Some(at) => drops.drop(at, paths.clone()),
            None => drops.leave(),
        },
        // 나갔거나 아직 모르는 이벤트면 강조를 지운다.
        _ => drops.leave(),
    }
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
        let name = &window.package_info().name;
        let close = native::confirm(&window, name, message::CLOSE_UNSAVED);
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

/// 화면이 보낸 신호에 맞는 창 제목. 정해 둔 두 신호가 아니면 제목을 바꾸지 않는다.
fn window_title(signal: &str, name: &str, version: &str) -> Option<String> {
    match signal {
        "file-tidy-ready" => Some(format!("{name} {version}")),
        "file-tidy-csp-off" => Some(signal.into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-20261226-idle-measure REQ-1, REQ-2
    // SPEC-20261227-windows-installer AC-9
    #[test]
    fn only_the_two_agreed_signals_change_the_title() {
        for name in ["file-tidy", "내 파일 정리"] {
            let title = |signal| window_title(signal, name, "0.1.0");
            assert_eq!(title("file-tidy-ready"), Some(format!("{name} 0.1.0")));
            // 버전이 없어야 측정 스크립트가 준비된 것으로 보지 않는다.
            assert_eq!(title("file-tidy-csp-off"), Some("file-tidy-csp-off".into()));

            let named = format!("{name} 0.1.0");
            for other in ["", name, &named, "File-Tidy-Ready", "file-tidy-ready "] {
                assert_eq!(title(other), None, "{other:?}");
            }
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
