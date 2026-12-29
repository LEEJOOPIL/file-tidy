//! 화면이 부르는 명령. 화면에서 받는 값은 폴더, 파일, 노트의 번호와 그 번호를 준 때, 고른
//! 항목들의 종류와 번호, 검색어, 보일 수, 태그와 정리용 폴더의 이름, 메모, 노트의 제목과 본문,
//! 저장하지 않은 글이 있는지, 확인 여부, 확인한 내용의 지문, 놓은 파일을 가리키는 번호,
//! 프로그램이 알릴 채널뿐이고 경로는 받지 않는다. `async`여야 화면 스레드가 아닌 곳에서
//! 실행된다.
//!
//! `add_folder`와 `remove_folder`는 등록한 원본 폴더의 것이고, 앱 안의 정리용 폴더는 이름에
//! `tidy`가 있다.

use file_tidy_core::platform::online_only;
use tauri::{
    AppHandle, Manager, State, WebviewWindow, async_runtime::spawn_blocking, ipc::Channel,
};

use crate::{
    drops::Dragged,
    message::{self, Choice, FileChoice},
    native, open,
    state::{
        AppState, ComputerContents, Details, Found, MovedFiles, NoteText, SavedNote, ScanReport,
        Status, Tag, TidyContents, TidyFolders, TidyItem,
    },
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

/// 파일을 창 위로 끌거나 놓을 때 알릴 곳을 정한다. 경로는 알리지 않는다.
#[tauri::command(async)]
pub fn watch_drops(state: State<'_, AppState>, channel: Channel<Dragged>) {
    state.drops.watch(channel);
}

/// 놓은 파일을 받지 않기로 했다.
#[tauri::command(async)]
pub fn forget_drop(state: State<'_, AppState>, ticket: u64) {
    state.drops.take(ticket);
}

/// 놓은 파일을 폴더에 넣고 결과를 알리는 문장을 돌려준다.
#[tauri::command]
pub async fn link_dropped(
    app: AppHandle,
    ticket: u64,
    folder: i64,
    epoch: u64,
) -> Result<String, String> {
    wait_for(app, move |state| state.link_dropped(ticket, folder, epoch)).await
}

#[tauri::command]
pub async fn add_folder(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    wait_for(app, move |state| {
        state.add_folder(|| native::pick_folder(&window))
    })
    .await
}

#[tauri::command]
pub async fn save_backup_file(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    wait_for(app, move |state| {
        state.save_backup_file(|| native::pick_folder(&window))
    })
    .await
}

/// 불러오기 전에 확인할 내용을 돌려준다. 경로는 프로그램만 안다.
#[tauri::command]
pub async fn pick_backup_file(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<FileChoice>, String> {
    wait_for(app, move |state| {
        state.pick_backup_file(|| native::pick_backup(&window))
    })
    .await
}

#[tauri::command]
pub async fn load_backup_file(app: AppHandle, seen: String) -> Result<(), String> {
    wait_for(app, move |state| state.load_backup_file(&seen)).await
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
pub async fn label_file(
    app: AppHandle,
    id: i64,
    epoch: u64,
    name: String,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.label_file(id, epoch, &name)).await
}

#[tauri::command]
pub async fn tidy_folders(app: AppHandle) -> Result<TidyFolders, String> {
    wait_for(app, AppState::tidy_folders).await
}

#[tauri::command]
pub async fn tidy_contents(app: AppHandle, id: i64, epoch: u64) -> Result<TidyContents, String> {
    wait_for(app, move |state| {
        state.tidy_contents(id, epoch, online_only)
    })
    .await
}

#[tauri::command]
pub async fn computer_contents(
    app: AppHandle,
    root: i64,
    inside: Option<i64>,
    depth: usize,
    epoch: u64,
) -> Result<ComputerContents, String> {
    wait_for(app, move |state| {
        state.computer_contents(root, inside, depth, epoch)
    })
    .await
}

#[tauri::command]
pub async fn moved_files(app: AppHandle, epoch: u64) -> Result<MovedFiles, String> {
    wait_for(app, move |state| state.moved_files(epoch, online_only)).await
}

#[tauri::command]
pub async fn link_files(
    app: AppHandle,
    pairs: Vec<[i64; 2]>,
    merge: bool,
    epoch: u64,
) -> Result<String, String> {
    wait_for(app, move |state| {
        let pairs: Vec<_> = pairs.into_iter().map(|[old, new]| (old, new)).collect();
        state.link_files(&pairs, merge, epoch)
    })
    .await
}

#[tauri::command]
pub async fn refuse_files(
    app: AppHandle,
    old: i64,
    new: Vec<i64>,
    epoch: u64,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.refuse_files(old, &new, epoch)).await
}

#[tauri::command]
pub async fn create_tidy_folder(
    app: AppHandle,
    parent: Option<i64>,
    epoch: u64,
    name: String,
) -> Result<i64, String> {
    wait_for(app, move |state| {
        state.create_tidy_folder(parent, epoch, &name)
    })
    .await
}

#[tauri::command]
pub async fn rename_tidy_folder(
    app: AppHandle,
    id: i64,
    epoch: u64,
    name: String,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.rename_tidy_folder(id, epoch, &name)).await
}

/// 지우기 전에 확인 창에 보일 말을 돌려준다.
#[tauri::command]
pub async fn tidy_folder_size(app: AppHandle, id: i64, epoch: u64) -> Result<Vec<String>, String> {
    wait_for(app, move |state| state.tidy_folder_size(id, epoch)).await
}

#[tauri::command]
pub async fn delete_tidy_folder(
    app: AppHandle,
    id: i64,
    epoch: u64,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.delete_tidy_folder(id, epoch)).await
}

#[tauri::command]
pub async fn unlink_file(
    app: AppHandle,
    folder: i64,
    id: i64,
    epoch: u64,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.unlink_file(folder, id, epoch)).await
}

#[tauri::command]
pub async fn create_note(
    app: AppHandle,
    folder: i64,
    epoch: u64,
    title: String,
) -> Result<i64, String> {
    wait_for(app, move |state| state.create_note(folder, epoch, &title)).await
}

#[tauri::command]
pub async fn read_note(app: AppHandle, id: i64, epoch: u64) -> Result<NoteText, String> {
    wait_for(app, move |state| state.read_note(id, epoch)).await
}

#[tauri::command]
pub async fn save_note(
    app: AppHandle,
    id: i64,
    epoch: u64,
    old: NoteText,
    text: NoteText,
) -> Result<SavedNote, String> {
    wait_for(app, move |state| state.save_note(id, epoch, &old, &text)).await
}

/// 노트와 파일을 `folder`에도 두고 결과를 알리는 문장을 돌려준다.
#[tauri::command]
pub async fn copy_items(
    app: AppHandle,
    items: Vec<TidyItem>,
    folder: i64,
    epoch: u64,
) -> Result<String, String> {
    wait_for(app, move |state| state.copy_items(&items, folder, epoch)).await
}

/// 폴더, 노트, 파일을 `from`에서 `folder`로 옮기고 결과를 알리는 문장을 돌려준다. 폴더의
/// 번호가 없으면 맨 위다.
#[tauri::command]
pub async fn move_items(
    app: AppHandle,
    items: Vec<TidyItem>,
    from: Option<i64>,
    folder: Option<i64>,
    epoch: u64,
) -> Result<String, String> {
    wait_for(app, move |state| {
        state.move_items(&items, from, folder, epoch)
    })
    .await
}

/// 복사하거나 잘라내려고 고른 항목마다 아직 그럴 수 있는지 돌려준다.
#[tauri::command]
pub async fn items_left(
    app: AppHandle,
    items: Vec<TidyItem>,
    from: Option<i64>,
    cut: bool,
    epoch: u64,
) -> Result<Vec<bool>, String> {
    wait_for(app, move |state| state.items_left(&items, from, cut, epoch)).await
}

/// `folder`에서 노트를 지우기 전에 확인 창에 보일 말을 돌려준다.
#[tauri::command]
pub async fn note_places(
    app: AppHandle,
    id: i64,
    folder: i64,
    epoch: u64,
) -> Result<Vec<String>, String> {
    wait_for(app, move |state| state.note_places(id, folder, epoch)).await
}

/// `folder`에서 노트를 지우고 결과를 알리는 문장을 돌려준다.
#[tauri::command]
pub async fn delete_note(
    app: AppHandle,
    id: i64,
    folder: i64,
    epoch: u64,
) -> Result<&'static str, String> {
    wait_for(app, move |state| state.delete_note(id, folder, epoch)).await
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
