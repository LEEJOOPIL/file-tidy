//! 화면이 부르는 명령. 화면에서 받는 값은 폴더나 파일의 번호와 그 번호를 준 때, 검색어,
//! 보일 수, 태그 이름, 메모, 저장하지 않은 글이 있는지, 확인 여부, 확인한 내용의 지문뿐이고
//! 경로는 받지 않는다. `async`여야 화면 스레드가 아닌 곳에서 실행된다.

use file_tidy_core::platform::online_only;
use tauri::{AppHandle, Manager, State, WebviewWindow, async_runtime::spawn_blocking};

use crate::{
    message::{self, Choice},
    native, open,
    state::{AppState, Details, Found, ScanReport, Status, Tag},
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

#[tauri::command(async)]
pub fn set_unsaved(state: State<'_, AppState>, unsaved: bool) {
    state.set_unsaved(unsaved);
}

#[tauri::command]
pub async fn add_folder(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    wait_for(app, move |state| {
        state.add_folder(|| native::pick_folder(&window))
    })
    .await
}

#[tauri::command]
pub async fn remove_folder(app: AppHandle, id: i64, epoch: u64) -> Result<(), String> {
    wait_for(app, move |state| state.remove_folder(id, epoch)).await
}

#[tauri::command]
pub async fn start_scan(app: AppHandle) -> Result<(), String> {
    wait_for(app, AppState::start_scan).await
}

#[tauri::command]
pub async fn search(
    app: AppHandle,
    query: String,
    tags: Vec<String>,
    limit: usize,
) -> Result<Found, String> {
    wait_for(app, move |state| state.find(&query, &tags, limit)).await
}

#[tauri::command]
pub async fn all_tags(app: AppHandle) -> Result<Vec<Tag>, String> {
    wait_for(app, AppState::tags).await
}

#[tauri::command]
pub async fn file_details(app: AppHandle, id: i64, epoch: u64) -> Result<Details, String> {
    wait_for(app, move |state| state.file_details(id, epoch)).await
}

/// 결과를 알리는 문장을 돌려준다.
#[tauri::command]
pub async fn add_tag(
    app: AppHandle,
    id: i64,
    epoch: u64,
    name: String,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.add_tag(id, epoch, &name)).await
}

#[tauri::command]
pub async fn remove_tag(
    app: AppHandle,
    id: i64,
    epoch: u64,
    name: String,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.remove_tag(id, epoch, &name)).await
}

#[tauri::command]
pub async fn save_memo(
    app: AppHandle,
    id: i64,
    epoch: u64,
    old: String,
    text: String,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.save_memo(id, epoch, &old, &text)).await
}

#[tauri::command]
pub async fn retry_backup(app: AppHandle) -> Result<(), String> {
    wait_for(app, AppState::retry_backup).await
}

/// 멈춘 백업을 어떻게 할지 고르는 창의 내용.
#[tauri::command]
pub async fn backup_choice(app: AppHandle) -> Result<Choice, String> {
    wait_for(app, AppState::choice).await
}

/// `seen`은 화면이 보여 준 `Choice`의 지문이다.
#[tauri::command]
pub async fn restore_backup(app: AppHandle, seen: String) -> Result<(), String> {
    wait_for(app, move |state| state.restore_backup(&seen)).await
}

#[tauri::command]
pub async fn replace_backup(app: AppHandle, seen: String) -> Result<(), String> {
    wait_for(app, move |state| state.replace_backup(&seen)).await
}

/// 온라인 전용이라 먼저 물어야 하면 열지 않고 물을 말을 돌려준다.
#[tauri::command]
pub async fn open_file(
    app: AppHandle,
    id: i64,
    epoch: u64,
    confirmed: bool,
) -> Result<Option<&'static str>, String> {
    with_file(app, id, epoch, move |path| {
        open::open(
            path,
            confirmed,
            native::is_dangerous,
            online_only,
            native::open_file,
        )
    })
    .await
}

#[tauri::command]
pub async fn show_in_folder(app: AppHandle, id: i64, epoch: u64) -> Result<(), String> {
    with_file(app, id, epoch, |path| {
        open::show_in_folder(path, online_only, native::show_in_folder)
    })
    .await
}

/// 번호로 찾은 파일의 경로로 `work`를 한다. 느린 드라이브에서 오래 걸려도 아무것도 잠그지
/// 않는다.
async fn with_file<T: Send + 'static>(
    app: AppHandle,
    id: i64,
    epoch: u64,
    work: impl FnOnce(&str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    wait_for(app, move |state| {
        let path = state.file_path(id, epoch)?;
        if cfg!(not(windows)) {
            return Err(message::ONLY_WINDOWS.into());
        }
        work(&path)
    })
    .await
}

/// 오래 걸리는 작업을 하고 끝나기를 기다린다. 다른 명령이 쓰는 스레드를 붙잡지 않는다.
/// 한 번에 하나만 하는 작업은 거부한 이유만 오류로 돌려주고, 결과는 `status`로 알린다.
async fn wait_for<T: Send + 'static, E: Into<String> + Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppState) -> Result<T, E> + Send + 'static,
) -> Result<T, String> {
    spawn_blocking(move || work(&app.state::<AppState>()))
        .await
        .map_err(|_| message::job_crashed().text)?
        .map_err(E::into)
}

#[tauri::command(async)]
pub fn open_data_folder(app: AppHandle) -> Result<(), String> {
    let folder = app
        .path()
        .app_local_data_dir()
        .map_err(|_| message::no_data_folder().body.concat())?;
    native::open_folder(&folder).map_err(|_| message::folder_not_opened(&folder))
}
