//! 화면이 부르는 명령. 화면에서 받는 값은 등록한 폴더의 번호뿐이고 경로는 받지 않는다.
//! `async`여야 화면 스레드가 아닌 곳에서 실행된다.

use tauri::{AppHandle, Manager, State, WebviewWindow, async_runtime::spawn_blocking};

use crate::{
    message, native,
    state::{AppState, ScanReport, Status},
};

#[tauri::command(async)]
pub fn status(state: State<'_, AppState>) -> Status {
    state.status()
}

#[tauri::command(async)]
pub fn scan_report(state: State<'_, AppState>) -> ScanReport {
    state.scan_report()
}

#[tauri::command(async)]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.cancel_scan();
}

#[tauri::command]
pub async fn add_folder(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    wait_for(app, move |state| {
        state.add_folder(|| native::pick_folder(&window))
    })
    .await
}

#[tauri::command]
pub async fn remove_folder(app: AppHandle, id: i64) -> Result<(), String> {
    wait_for(app, move |state| state.remove_folder(id)).await
}

#[tauri::command]
pub async fn start_scan(app: AppHandle) -> Result<(), String> {
    wait_for(app, AppState::start_scan).await
}

/// 오래 걸리는 작업을 하고 끝나기를 기다린다. 다른 명령이 쓰는 스레드를 붙잡지 않는다.
/// 거부한 이유만 오류로 돌려주고, 작업의 결과는 `status`로 알린다.
async fn wait_for(
    app: AppHandle,
    work: impl FnOnce(&AppState) -> Result<(), &'static str> + Send + 'static,
) -> Result<(), String> {
    spawn_blocking(move || work(&app.state::<AppState>()))
        .await
        .map_err(|_| message::job_crashed().text)?
        .map_err(String::from)
}

#[tauri::command(async)]
pub fn open_data_folder(app: AppHandle) -> Result<(), String> {
    let folder = app
        .path()
        .app_local_data_dir()
        .map_err(|_| message::no_data_folder().body.concat())?;
    native::open_folder(&folder).map_err(|_| message::folder_not_opened(&folder))
}
