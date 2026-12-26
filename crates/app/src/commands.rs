//! 화면이 부르는 명령. 화면에서 경로나 다른 값을 받지 않는다.
//! `async`를 붙여야 화면 스레드가 아닌 곳에서 실행된다.

use tauri::{AppHandle, Manager, State};

use crate::{
    message, native,
    state::{AppState, Status},
};

#[tauri::command(async)]
pub fn status(state: State<'_, AppState>) -> Status {
    state.status()
}

#[tauri::command(async)]
pub fn open_data_folder(app: AppHandle) -> Result<(), String> {
    let folder = app
        .path()
        .app_local_data_dir()
        .map_err(|_| message::no_data_folder().body.concat())?;
    native::open_folder(&folder).map_err(|_| message::folder_not_opened(&folder))
}
