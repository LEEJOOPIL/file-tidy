//! 아직 기능이 없는 빈 창. 메모리와 시작 속도를 재는 데 쓴다.
//!
//! 측정 스크립트는 창 제목을 보고 준비가 끝났는지 안다.

// 릴리스 실행 파일은 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() -> tauri::Result<()> {
    tauri::Builder::default()
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("file-tidy")
                .on_document_title_changed(|window, document_title| {
                    if let Some(title) = window_title(&document_title) {
                        // 실패하면 제목이 그대로라 측정 스크립트가 시간 초과로 알린다.
                        let _ = window.set_title(title);
                    }
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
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
}
