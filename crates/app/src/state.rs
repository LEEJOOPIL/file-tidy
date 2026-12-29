//! 앱의 상태와 작업. 창을 쓰지 않아서 폴더만 있으면 테스트할 수 있다.

use std::{
    collections::HashSet,
    fs, io, mem,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    str::Utf8Error,
    sync::{
        Mutex, MutexGuard, PoisonError, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use file_tidy_core::{
    Connection, Error,
    annotate::{self, TagCount},
    backup::{self, Outcome},
    browse::{self, Inside},
    db,
    organize::{self, Item},
    platform::FileIds,
    reconnect,
    roots::{self, Root},
    scan::{self, Report},
    search::{self, FileRow},
};
use serde::{Deserialize, Serialize};

use crate::{
    drops::Drops,
    message::{self, Choice, FileChoice, Message, NOT_CONTENT, Told},
};

/// 화면에 한 번에 더 보이는 파일의 수와, 모두 합쳐 보이는 수의 한도.
const PAGE: usize = 100;
const MAX_FILES: usize = 1_000;
/// 검색어의 한도. 화면의 `maxlength`처럼 UTF-16으로 센다.
const MAX_QUERY: usize = 200;
/// 태그 하나의 한도. UTF-16으로 센다. 넘는 글을 말없이 자르지 않도록 화면에는 한도를 두지
/// 않고 여기서 거부한다.
const MAX_TAG: usize = 100;
/// 메모의 한도. 세는 방법과 거부하는 이유는 태그와 같다.
const MAX_MEMO: usize = 10_000;
/// 정리용 폴더의 이름과 노트의 제목, 노트 본문의 한도. 역시 태그처럼 세고 거부한다.
const MAX_NAME: usize = 100;
const MAX_NOTE: usize = 100_000;

/// 한 번에 하나만 하는 작업.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    /// DB를 열고 백업한다.
    Startup,
    /// 폴더를 고르고 등록한다. 등록하면 이어서 `Scan`이 된다.
    AddFolder,
    RemoveFolder,
    Scan,
    /// 백업으로 되살린다.
    Restore,
    /// 지금 상태를 백업으로 삼는다.
    Replace,
    /// 켠 뒤에 하루에 한 번 하는 백업.
    Backup,
    /// 고른 폴더에 백업 파일을 저장한다.
    SaveFile,
    /// 불러올 백업 파일을 고르고 확인한다.
    PickFile,
    /// 확인한 백업 파일을 불러온다.
    LoadFile,
}

/// 시작한 뒤의 작업을 마치지 못한 이유.
enum Failure {
    /// 알리기만 하고 앱은 계속 쓴다.
    Told(Told),
    /// DB를 믿을 수 없어 전체 화면으로 막는다.
    Blocked(Message),
}

enum Phase {
    Opening,
    Ready,
    /// DB를 쓸 수 없어 전체 화면 안내만 보인다.
    Blocked(Message),
}

struct Inner {
    phase: Phase,
    job: Option<Job>,
    /// 마지막으로 백업한 결과. `Made`나 `AlreadyMade`가 아니면 정리한 내용(태그, 메모,
    /// 정리용 폴더, 노트, 폴더에 넣은 파일)을 고치지 못하게 한다.
    backup: Option<Result<Outcome, Message>>,
    /// 마지막으로 백업해 본 날. 날이 바뀌면 정리한 내용을 고친 뒤에 다시 백업한다.
    backup_day: Option<String>,
    /// 백업 사본의 경로.
    copy: PathBuf,
    /// 확인을 받는 백업 파일. 화면에는 경로를 알리지 않는다.
    picked: Option<PathBuf>,
    /// 등록한 폴더. 화면이 물을 때마다 DB를 읽지 않도록 바꿀 때마다 새로 담는다.
    folders: Vec<Root>,
    /// 검색 결과가 달라질 수 있을 때마다 늘어난다. 화면은 이것이 바뀌면 다시 찾는다.
    list_version: u64,
    /// 되살릴 때마다 늘어난다. 파일 번호는 같은 `epoch`에서 받은 것만 쓸 수 있다. 되살리면
    /// 같은 번호가 다른 파일에 붙기 때문이다. `editor`와 `reader`를 모두 잠근 채로 바꾸므로,
    /// 둘 중 하나를 잠그고 읽으면 그 연결을 쓰는 동안 바뀌지 않는다.
    epoch: u64,
    /// 마지막 작업의 결과.
    told: Option<Told>,
    /// 마지막으로 마친 훑기의 결과. 취소하거나 실패한 훑기는 바꾸지 않는다.
    report: ScanReport,
}

/// 훑고 나서 사용자가 알아야 할 곳. DB에 남지 않으므로 앱을 끄면 사라진다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    /// 바뀔 때마다 늘어난다. 화면은 이것으로 펼쳐 둔 목록이 옛것인지 안다.
    version: u64,
    unseen: Vec<Place>,
    unsure: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Place {
    path: String,
    reason: Option<String>,
}

pub struct AppState {
    inner: Mutex<Inner>,
    /// 지금 하는 훑기를 멈추라는 표시와, 그 훑기가 지금까지 확인한 수.
    cancel: AtomicBool,
    checked: AtomicU64,
    /// 화면에 저장하지 않은 글이 있는지. 창을 닫을 때 화면에 묻지 않고 이것을 보므로, 화면이
    /// 멈춰도 닫을 수 있다.
    unsaved: AtomicBool,
    /// 창에 끌어다 놓은 파일. 되살리면 버린다.
    pub drops: Drops,
    /// 작업이 쓰는 연결. 작업하는 동안 잠겨 있으므로 작업이 아닌 것은 기다리지 않는다.
    writer: Mutex<Option<Connection>>,
    /// 정리한 내용을 고치는 연결. 훑는 동안에도 고칠 수 있게 `writer`와 따로 두고, 다른 연결이 쓰는
    /// 동안 기다려도 검색이 멈추지 않게 `reader`와 따로 둔다.
    editor: Mutex<Option<Connection>>,
    /// 작업하는 동안에도 읽을 수 있는 연결. 백업을 되살리거나 바꾸는 동안만 잠겨 있다.
    ///
    /// 여럿을 함께 잠글 때는 `writer`, `editor`, `reader`, `inner` 순서로 잠근다.
    reader: Mutex<Option<Connection>>,
}

/// 화면이 그릴 내용 전부. 화면은 새로고침해도 이것만으로 다시 그린다.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: &'static str,
    /// 곧 바뀌므로 화면이 다시 물어야 하는지.
    busy: bool,
    progress: &'static str,
    /// 훑는 동안 확인한 수.
    count: Option<String>,
    scanning: bool,
    can_cancel: bool,
    told: Option<Told>,
    folders: Vec<Folder>,
    list_version: u64,
    /// 바뀌면 화면이 가진 폴더와 파일의 번호는 모두 옛것이다.
    epoch: u64,
    remove_detail: &'static str,
    report: ReportSummary,
    notice: Option<Message>,
    /// 알림에 [결정하기] 단추를 함께 보일지.
    can_choose: bool,
    /// 알림에 [다시 백업하기] 단추를 함께 보일지.
    can_retry: bool,
    /// 정리한 내용을 고칠 수 없는 이유.
    edit_blocked: Option<&'static str>,
    problem: Option<Message>,
}

#[derive(Serialize)]
struct Folder {
    id: i64,
    path: String,
}

/// 훑은 결과의 수만 알리는 문장. 목록은 길 수 있어 화면이 펼칠 때 따로 묻는다.
#[derive(Serialize)]
struct ReportSummary {
    version: u64,
    unseen: Option<String>,
    unsure: Option<String>,
}

/// 검색 결과.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    files: Vec<FoundFile>,
    /// 찾은 수나, 찾지 못했다는 문장.
    summary: String,
    /// 검색어를 고치라는 도움말.
    hint: Option<&'static str>,
    /// [더 보기] 단추의 이름. 더 보일 것이 없으면 없다.
    more: Option<String>,
    /// 한도 때문에 다 보이지 못했다는 안내.
    capped: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct FoundFile {
    id: i64,
    /// 파일을 열 때 번호와 함께 돌려받는다.
    epoch: u64,
    /// 원본의 이름.
    name: String,
    /// 사용자가 붙인, 앱에서만 보이는 이름.
    label: Option<String>,
    folder: String,
    size: String,
    /// 크기 순서로 늘어놓는 데만 쓴다.
    bytes: i64,
    /// 유닉스 시각(밀리초). 이 PC의 시간대는 화면이 안다.
    modified_ms: i64,
    /// 마지막으로 훑을 때 없던 파일이라는 표시.
    missing: Option<&'static str>,
}

/// 파일 하나의 정보와 태그, 메모.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Details {
    file: FoundFile,
    tags: Vec<String>,
    memo: String,
}

/// 앱 안의 정리용 폴더 전부. `Status`의 `folders`는 등록한 원본 폴더로, 이것과 다르다.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct TidyFolders {
    /// 폴더의 번호와 함께 돌려받는다.
    epoch: u64,
    folders: Vec<TidyFolder>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct TidyFolder {
    id: i64,
    /// 맨 위 폴더에는 없다.
    parent_id: Option<i64>,
    name: String,
}

/// 옮겼거나 이름을 바꾼 것 같은 파일. 화면은 사용자가 고른 짝의 번호만 돌려준다.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct MovedFiles {
    /// 몇 개인지 알리는 문장. 없으면 알릴 것이 없다.
    summary: Option<String>,
    files: Vec<MovedFile>,
    /// 후보가 하나뿐이고 이름, 크기, 날짜가 모두 같은 옛 번호와 새 번호.
    sure: Vec<(i64, i64)>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct MovedFile {
    file: FoundFile,
    candidates: Vec<MovedTo>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct MovedTo {
    file: FoundFile,
    /// 무엇이 같은지 알리는 문장.
    why: &'static str,
    /// 이으면 이 파일의 태그, 메모, 폴더 자리와 합쳐지는지.
    merges: bool,
}

/// 등록한 컴퓨터 폴더나 그 하위 폴더에 바로 든 것.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ComputerContents {
    folders: Vec<ComputerFolder>,
    files: Vec<FoundFile>,
    /// 많아서 다 보이지 못했다는 안내.
    capped: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct ComputerFolder {
    name: String,
    /// 이 폴더 안의 파일 번호. 폴더를 열 때 돌려받는다.
    file: i64,
}

/// 정리용 폴더에 바로 든 노트와 파일.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct TidyContents {
    notes: Vec<NoteTitle>,
    files: Vec<FoundFile>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct NoteTitle {
    id: i64,
    title: String,
}

/// 화면에서 고른 항목 하나. 종류와 번호뿐이고 다른 값이 있으면 받지 않는다.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TidyItem {
    kind: TidyKind,
    id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TidyKind {
    Folder,
    Note,
    File,
}

/// 노트의 제목과 본문.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteText {
    title: String,
    body: String,
}

/// 노트를 저장한 결과.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SavedNote {
    told: &'static str,
    /// 앞뒤 공백을 빼고 저장한 제목. 화면은 다음에 저장할 때 이것을 `old`로 보낸다.
    title: String,
}

/// 검색 결과를 좁힐 때 고를 태그와 그 태그가 달린 파일의 수.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Tag {
    name: String,
    files: String,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                phase: Phase::Opening,
                job: None,
                backup: None,
                backup_day: None,
                copy: PathBuf::new(),
                picked: None,
                folders: Vec::new(),
                list_version: 0,
                epoch: 0,
                told: None,
                report: ScanReport::default(),
            }),
            cancel: AtomicBool::new(false),
            checked: AtomicU64::new(0),
            unsaved: AtomicBool::new(false),
            drops: Drops::default(),
            writer: Mutex::new(None),
            editor: Mutex::new(None),
            reader: Mutex::new(None),
        }
    }

    pub fn status(&self) -> Status {
        let inner = lock(&self.inner);
        let scanning = inner.job == Some(Job::Scan);
        let cancelled = self.cancel.load(Relaxed);
        let (phase, progress) = match (&inner.phase, inner.job) {
            (Phase::Opening, _) => ("opening", message::OPENING),
            (Phase::Ready, Some(Job::Startup | Job::Backup)) => ("ready", message::CHECKING_BACKUP),
            (Phase::Ready, Some(Job::AddFolder)) => ("ready", message::ADDING),
            (Phase::Ready, Some(Job::RemoveFolder)) => ("ready", message::REMOVING),
            (Phase::Ready, Some(Job::Scan)) if cancelled => ("ready", message::CANCELLING),
            (Phase::Ready, Some(Job::Scan)) => ("ready", message::SCANNING),
            (Phase::Ready, Some(Job::Restore)) => ("ready", message::RESTORING),
            (Phase::Ready, Some(Job::Replace)) => ("ready", message::REPLACING),
            (Phase::Ready, Some(Job::SaveFile)) => ("ready", message::SAVING_FILE),
            (Phase::Ready, Some(Job::PickFile)) => ("ready", message::CHECKING_FILE),
            (Phase::Ready, Some(Job::LoadFile)) => ("ready", message::LOADING_FILE),
            (Phase::Ready, None) if inner.folders.is_empty() => ("ready", message::NO_FOLDERS),
            (Phase::Ready, None) => ("ready", message::READY),
            (Phase::Blocked(_), _) => ("blocked", ""),
        };
        let problem = match &inner.phase {
            Phase::Blocked(m) => Some(m.clone()),
            _ => None,
        };
        let notice = match &inner.backup {
            // 막힌 뒤에는 할 일이 전체 화면 안내와 어긋날 수 있다.
            _ if problem.is_some() => None,
            Some(Ok(outcome)) => message::backup_outcome(*outcome),
            Some(Err(m)) => Some(m.clone()),
            None => None,
        };
        let folder = |root: &Root| Folder {
            id: root.id,
            path: root.path.clone(),
        };
        Status {
            phase,
            busy: phase == "opening" || inner.job.is_some(),
            progress,
            count: scanning.then(|| message::scan_count(self.checked.load(Relaxed))),
            scanning,
            can_cancel: scanning && !cancelled,
            told: inner.told.clone(),
            folders: inner.folders.iter().map(folder).collect(),
            list_version: inner.list_version,
            epoch: inner.epoch,
            remove_detail: message::REMOVE_DETAIL,
            report: ReportSummary {
                version: inner.report.version,
                unseen: message::unseen(inner.report.unseen.len()),
                unsure: message::unsure(inner.report.unsure.len()),
            },
            can_choose: notice.is_some() && inner.waits_for_choice(),
            can_retry: notice.is_some() && matches!(inner.backup, Some(Err(_))),
            edit_blocked: inner.edit_blocked(),
            notice,
            problem,
        }
    }

    pub fn scan_report(&self) -> ScanReport {
        lock(&self.inner).report.clone()
    }

    pub fn set_unsaved(&self, unsaved: bool) {
        self.unsaved.store(unsaved, Relaxed);
    }

    pub fn has_unsaved(&self) -> bool {
        self.unsaved.load(Relaxed)
    }

    /// 등록한 폴더의 파일을 찾는다. 검색어가 비었으면 모든 파일이 맞고, `tags`가 있으면 그
    /// 태그가 모두 달린 파일만 남긴다. 백업을 되살리거나 바꾸는 동안에는 끝나기를 기다리고,
    /// 다른 작업은 기다리지 않는다.
    pub fn find(&self, query: &str, tags: &[String], limit: usize) -> Result<Found, String> {
        if query.encode_utf16().count() > MAX_QUERY {
            return Err(message::QUERY_TOO_LONG.into());
        }
        let limit = limit.clamp(1, MAX_FILES);
        let (found, epoch) = self.read(
            |conn| {
                let epoch = lock(&self.inner).epoch;
                Ok((search::search(conn, query, tags, limit)?, epoch))
            },
            message::search_failed,
        )?;
        let (total, shown) = (found.total, found.files.len());
        let next = (total - shown).min(PAGE).min(MAX_FILES - shown);
        let summary = match total {
            0 if !tags.is_empty() => message::none_tagged(query),
            0 => {
                let job = lock(&self.inner).job;
                let scanning = matches!(job, Some(Job::AddFolder | Job::Scan));
                message::none_found(query, scanning)
            }
            _ => message::found(total, shown),
        };
        let file = |row| FoundFile::new(row, epoch);
        Ok(Found {
            files: found.files.into_iter().map(file).collect(),
            summary,
            hint: query.contains('/').then_some(message::SLASH),
            more: (next > 0).then(|| message::more(next)),
            capped: (total > shown && next == 0).then_some(message::CAPPED),
        })
    }

    /// 등록한 폴더의 파일에 달린 모든 태그.
    pub fn tags(&self) -> Result<Vec<Tag>, String> {
        let tags = self.read(annotate::all_tags, message::tags_failed)?;
        let tag = |tag: TagCount| Tag {
            name: tag.name,
            files: message::number(tag.files.into()),
        };
        Ok(tags.into_iter().map(tag).collect())
    }

    /// 화면이 준 번호로 파일의 경로를 찾는다. 등록한 폴더의 파일만 찾는다. 번호를 받은 뒤에
    /// 백업을 되살렸으면 그 번호가 다른 파일의 것일 수 있어 찾지 않는다.
    pub fn file_path(&self, id: i64, epoch: u64) -> Result<String, String> {
        let find = |conn: &Connection| match lock(&self.inner).epoch == epoch {
            true => search::file(conn, id),
            false => Err(Error::FileNotFound(id)),
        };
        Ok(self.read(find, message::lookup_failed)?.path)
    }

    /// 파일의 정보와 태그, 메모. 번호는 `file_path`와 똑같이 확인한다.
    pub fn file_details(&self, id: i64, epoch: u64) -> Result<Details, String> {
        let find = |conn: &Connection| {
            if lock(&self.inner).epoch != epoch {
                return Err(Error::FileNotFound(id));
            }
            Ok(Details {
                file: FoundFile::new(search::file(conn, id)?, epoch),
                tags: annotate::tags(conn, id)?,
                memo: annotate::memo(conn, id)?,
            })
        };
        self.read(find, message::details_failed)
    }

    /// 태그를 달고 결과를 알리는 문장을 돌려준다.
    pub fn add_tag(&self, id: i64, epoch: u64, name: &str) -> Result<&'static str, String> {
        if name.trim().encode_utf16().count() > MAX_TAG {
            return Err(message::TAG_TOO_LONG.into());
        }
        self.edit(epoch, |conn| {
            let before = annotate::tags(conn, id)?;
            annotate::add_tag(conn, id, name)?;
            Ok(match annotate::tags(conn, id)? == before {
                true => message::TAG_ALREADY,
                false => message::SAVED,
            })
        })
    }

    pub fn remove_tag(&self, id: i64, epoch: u64, name: &str) -> Result<&'static str, String> {
        self.edit(epoch, |conn| annotate::remove_tag(conn, id, name))?;
        Ok(message::SAVED)
    }

    /// 메모를 적은 그대로 저장한다. `old`는 화면이 마지막으로 읽었거나 저장한 메모다.
    pub fn save_memo(
        &self,
        id: i64,
        epoch: u64,
        old: &str,
        text: &str,
    ) -> Result<&'static str, String> {
        let length = text.encode_utf16().count();
        if length > MAX_MEMO {
            return Err(message::memo_too_long(length));
        }
        self.edit(epoch, |conn| {
            match annotate::set_memo(conn, id, old, text) {
                // 이미 저장하려는 글과 같으면 덮어쓸 것이 없다.
                Err(Error::MemoChanged) if annotate::memo(conn, id)? == text => Ok(()),
                result => result,
            }
        })?;
        Ok(message::SAVED)
    }

    /// 앱에서만 보이는 이름을 붙인다. 비어 있으면 원래 이름으로 되돌린다. 원본은 바꾸지 않는다.
    pub fn label_file(&self, id: i64, epoch: u64, name: &str) -> Result<&'static str, String> {
        check_name(name)?;
        self.edit(epoch, |conn| annotate::set_label(conn, id, name))?;
        Ok(match name.trim().is_empty() {
            true => message::LABEL_REMOVED,
            false => message::LABELED,
        })
    }

    /// 앱 안의 모든 정리용 폴더.
    pub fn tidy_folders(&self) -> Result<TidyFolders, String> {
        let find = |conn: &Connection| {
            let epoch = lock(&self.inner).epoch;
            Ok((organize::folders(conn)?, epoch))
        };
        let (folders, epoch) = self.read(find, message::tidy_failed)?;
        let folder = |folder: organize::Folder| TidyFolder {
            id: folder.id,
            parent_id: folder.parent_id,
            name: folder.name,
        };
        Ok(TidyFolders {
            epoch,
            folders: folders.into_iter().map(folder).collect(),
        })
    }

    /// 정리용 폴더에 바로 든 노트와 파일. `online_only`로 원본이 제자리에 있는지 본다.
    pub fn tidy_contents(
        &self,
        id: i64,
        epoch: u64,
        online_only: impl Fn(&Path) -> io::Result<bool>,
    ) -> Result<TidyContents, String> {
        let found = self.read_tidy(epoch, |conn| organize::contents(conn, id))?;
        // 느린 드라이브일 수 있으므로 연결을 놓은 다음에 본다. 다른 오류로는 원본이 없다고
        // 할 수 없다.
        let file = |row: FileRow| {
            let gone = online_only(Path::new(&row.path))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
            let mut file = FoundFile::new(row, epoch);
            if gone {
                file.missing = Some(message::NO_ORIGINAL);
            }
            file
        };
        let note = |note: organize::NoteTitle| NoteTitle {
            id: note.id,
            title: note.title,
        };
        Ok(TidyContents {
            notes: found.notes.into_iter().map(note).collect(),
            files: found.files.into_iter().map(file).collect(),
        })
    }

    /// 사라진 파일과 같은 파일로 보이는 것들. 고르기 전에는 아무것도 바꾸지 않는다.
    /// `online_only`로 등록하지 않은 폴더의 원본이 제자리에 있는지 본다.
    pub fn moved_files(
        &self,
        epoch: u64,
        online_only: impl Fn(&Path) -> io::Result<bool>,
    ) -> Result<MovedFiles, String> {
        let find = |present: &HashSet<i64>| {
            self.read_tidy(epoch, |conn| reconnect::find(conn, present, PAGE))
        };
        let mut found = find(&HashSet::new())?;
        // 느린 드라이브일 수 있으므로 연결을 놓은 다음에 본다. 다른 오류로는 원본이 없다고
        // 할 수 없다.
        let is_present = |path: &str| {
            !online_only(Path::new(path)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        let unchecked = found.unchecked.iter();
        let present: HashSet<i64> = unchecked
            .filter(|(_, path)| is_present(path))
            .map(|(id, _)| *id)
            .collect();
        if !present.is_empty() {
            found = find(&present)?;
        }
        let candidate = |c: reconnect::Candidate| MovedTo {
            file: FoundFile::new(c.file, epoch),
            why: message::matched(c.kind),
            merges: c.has_items,
        };
        let moved = |lost: reconnect::Lost| MovedFile {
            file: FoundFile::new(lost.file, epoch),
            candidates: lost.candidates.into_iter().map(candidate).collect(),
        };
        Ok(MovedFiles {
            summary: message::moved_files(found.total, found.lost.len()),
            files: found.lost.into_iter().map(moved).collect(),
            sure: found.sure,
        })
    }

    /// 사용자가 같은 파일이라고 고른 짝을 잇는다. 하나라도 할 수 없으면 아무것도 잇지 않는다.
    pub fn link_files(
        &self,
        pairs: &[(i64, i64)],
        merge: bool,
        epoch: u64,
    ) -> Result<String, String> {
        self.edit(epoch, |conn| reconnect::link(conn, pairs, merge))?;
        // 검색 결과와 열어 둔 파일도 새 위치로 다시 읽게 한다.
        lock(&self.inner).list_version += 1;
        Ok(message::relinked(pairs.len()))
    }

    /// 사용자가 모두 다른 파일이라고 답한 것을 기억한다.
    pub fn refuse_files(&self, old: i64, new: &[i64], epoch: u64) -> Result<&'static str, String> {
        self.edit(epoch, |conn| reconnect::refuse(conn, old, new))?;
        Ok(message::NOT_SAME)
    }

    /// 등록한 컴퓨터 폴더나 그 하위 폴더에 든 것. 마지막으로 훑은 목록만 읽고 디스크는 보지 않는다.
    /// 하위 폴더는 그 안의 파일 번호 `inside`와 몇 단계 안쪽인지로 가리켜 경로를 받지 않는다.
    pub fn computer_contents(
        &self,
        root: i64,
        inside: Option<i64>,
        depth: usize,
        epoch: u64,
    ) -> Result<ComputerContents, String> {
        let inside = inside.map(|file| Inside { file, depth });
        let found = self.read_tidy(epoch, |conn| browse::list(conn, root, inside))?;
        let (folders, files) = (found.folders, found.files);
        let capped = folders.len() > MAX_FILES || files.len() > MAX_FILES;
        let folder = |folder: browse::Subfolder| ComputerFolder {
            name: folder.name,
            file: folder.file,
        };
        let file = |row| FoundFile::new(row, epoch);
        Ok(ComputerContents {
            folders: folders.into_iter().take(MAX_FILES).map(folder).collect(),
            files: files.into_iter().take(MAX_FILES).map(file).collect(),
            capped: capped.then_some(message::FOLDER_CAPPED),
        })
    }

    /// `parent` 안에 정리용 폴더를 만들고 번호를 돌려준다. 없으면 맨 위에 만든다.
    pub fn create_tidy_folder(
        &self,
        parent: Option<i64>,
        epoch: u64,
        name: &str,
    ) -> Result<i64, String> {
        check_name(name)?;
        self.edit(epoch, |conn| organize::add_folder(conn, parent, name))
    }

    pub fn rename_tidy_folder(
        &self,
        id: i64,
        epoch: u64,
        name: &str,
    ) -> Result<&'static str, String> {
        check_name(name)?;
        self.edit(epoch, |conn| organize::rename_folder(conn, id, name))?;
        Ok(message::RENAMED)
    }

    /// 정리용 폴더를 지우면 함께 지워지는 것과 남는 것을 알리는 말. 지우지는 않는다.
    pub fn tidy_folder_size(&self, id: i64, epoch: u64) -> Result<Vec<String>, String> {
        let size = self.read_tidy(epoch, |conn| organize::folder_size(conn, id))?;
        Ok(message::delete_folder_detail(size))
    }

    /// 정리용 폴더를 그 안의 모든 것과 함께 지운다. 원본 파일과 그 태그, 메모는 남는다.
    pub fn delete_tidy_folder(&self, id: i64, epoch: u64) -> Result<&'static str, String> {
        self.edit(epoch, |conn| organize::remove_folder(conn, id))?;
        Ok(message::FOLDER_DELETED)
    }

    /// 창에 놓은 파일을 정리용 폴더에 넣고 결과를 알리는 문장을 돌려준다. `ticket`은 놓을 때
    /// 화면에 알린 번호로, 넣지 못해도 다시 쓸 수 없다.
    pub fn link_dropped(&self, ticket: u64, folder: i64, epoch: u64) -> Result<String, String> {
        let paths = self.drops.take(ticket).ok_or(message::DROP_GONE)?;
        let added = self.edit(epoch, |conn| {
            // 파일이 아닌 것만 놓으면 경로가 하나도 없을 수 있다.
            if paths.is_empty() {
                return Err(Error::NotAFile);
            }
            // 이미 든 파일은 그대로 두므로 연결의 수로 새로 넣은 수를 안다. 고치는 연결은
            // 하나뿐이라 그사이 다른 곳에서 넣거나 빼지 않는다.
            let before = organize::folder_size(conn, folder)?.files;
            organize::add_files(conn, folder, &paths)?;
            Ok(organize::folder_size(conn, folder)?.files - before)
        })?;
        Ok(message::linked(added as usize, paths.len()))
    }

    /// 화면의 [삭제]. 정리용 폴더에서 파일을 뺀다. 연결만 지운다.
    pub fn unlink_file(&self, folder: i64, id: i64, epoch: u64) -> Result<&'static str, String> {
        self.edit(epoch, |conn| organize::remove_file(conn, folder, id))?;
        Ok(message::UNLINKED)
    }

    /// 본문이 빈 노트를 만들고 번호를 돌려준다.
    pub fn create_note(&self, folder: i64, epoch: u64, title: &str) -> Result<i64, String> {
        check_name(title)?;
        self.edit(epoch, |conn| organize::add_note(conn, folder, title))
    }

    pub fn read_note(&self, id: i64, epoch: u64) -> Result<NoteText, String> {
        let note = self.read_tidy(epoch, |conn| organize::note(conn, id))?;
        Ok(NoteText {
            title: note.title,
            body: note.body,
        })
    }

    /// 노트의 제목과 본문을 저장한다. `old`는 화면이 마지막으로 읽었거나 저장한 것이다.
    pub fn save_note(
        &self,
        id: i64,
        epoch: u64,
        old: &NoteText,
        text: &NoteText,
    ) -> Result<SavedNote, String> {
        check_name(&text.title)?;
        let length = text.body.encode_utf16().count();
        if length > MAX_NOTE {
            return Err(message::note_too_long(length));
        }
        let title = self.edit(epoch, |conn| {
            let result =
                organize::set_note(conn, id, (&old.title, &old.body), (&text.title, &text.body));
            if !matches!(result, Err(Error::NoteChanged)) {
                result?;
                return Ok(organize::note(conn, id)?.title);
            }
            // 이미 저장하려는 글과 같으면 덮어쓸 것이 없다.
            let now = organize::note(conn, id)?;
            match now.title == text.title.trim() && now.body == text.body {
                true => Ok(now.title),
                false => Err(Error::NoteChanged),
            }
        })?;
        Ok(SavedNote {
            told: message::SAVED,
            title,
        })
    }

    /// 노트와 파일을 `folder`에도 두고 결과를 알리는 문장을 돌려준다. 노트와, 파일의 태그와
    /// 메모는 하나라서 어느 폴더에서 고쳐도 함께 바뀐다. 하나라도 할 수 없으면 아무것도 하지
    /// 않는다.
    pub fn copy_items(
        &self,
        items: &[TidyItem],
        folder: i64,
        epoch: u64,
    ) -> Result<String, String> {
        let list = chosen(items)?;
        let placed = self
            .edit(epoch, |conn| organize::copy_items(conn, &list, folder))
            .map_err(|reason| message::nothing_done(false, items.len(), reason))?;
        Ok(message::copied(&placed))
    }

    /// 폴더, 노트, 파일을 `from`에서 `folder`로 옮기고 결과를 알리는 문장을 돌려준다. 없는
    /// 값은 맨 위다. 하나라도 할 수 없으면 아무것도 하지 않는다.
    pub fn move_items(
        &self,
        items: &[TidyItem],
        from: Option<i64>,
        folder: Option<i64>,
        epoch: u64,
    ) -> Result<String, String> {
        let list = chosen(items)?;
        let placed = self
            .edit(epoch, |conn| {
                organize::move_items(conn, &list, from, folder)
            })
            .map_err(|reason| message::nothing_done(true, items.len(), reason))?;
        Ok(match from == folder {
            true => message::ALREADY_HERE.into(),
            false => message::moved(&placed),
        })
    }

    /// 복사하거나(`cut`이 아니면) 잘라내려고 고른 항목마다 아직 그럴 수 있는지. 잘라낸 것은
    /// `from`에 그대로 있어야 한다. 지운 번호는 다시 쓰일 수 있어 화면이 옛것을 잊게 한다.
    pub fn items_left(
        &self,
        items: &[TidyItem],
        from: Option<i64>,
        cut: bool,
        epoch: u64,
    ) -> Result<Vec<bool>, String> {
        let list = chosen(items)?;
        self.read_tidy(epoch, |conn| match cut {
            true => organize::items_in(conn, &list, from),
            false => organize::items_anywhere(conn, &list),
        })
    }

    /// `folder`에서 노트를 지우면 없어지는 것과 남는 것을 알리는 말. 지우지는 않는다.
    pub fn note_places(&self, id: i64, folder: i64, epoch: u64) -> Result<Vec<String>, String> {
        let others = self.read_tidy(epoch, |conn| organize::other_folders(conn, id, folder))?;
        Ok(message::delete_note_detail(others))
    }

    /// `folder`에서 노트를 지운다. 다른 폴더에도 있으면 거기에는 남는다.
    pub fn delete_note(&self, id: i64, folder: i64, epoch: u64) -> Result<&'static str, String> {
        let deleted = self.edit(epoch, |conn| organize::remove_note(conn, id, folder))?;
        Ok(match deleted {
            true => message::NOTE_DELETED,
            false => message::NOTE_TAKEN_OUT,
        })
    }

    /// 정리용 폴더나 노트를 번호로 읽는다. 번호를 받은 뒤에 백업을 되살렸으면 읽지 않는다.
    fn read_tidy<T>(
        &self,
        epoch: u64,
        work: impl FnOnce(&Connection) -> file_tidy_core::Result<T>,
    ) -> Result<T, String> {
        let find = |conn: &Connection| match lock(&self.inner).epoch == epoch {
            true => work(conn).map(Some),
            false => Ok(None),
        };
        let found = self.read(find, message::tidy_failed)?;
        found.ok_or_else(|| message::LIST_CHANGED.into())
    }

    /// 태그와 메모, 정리용 폴더와 노트를 고친다. 훑는 중에도 할 수 있다. 백업이 온전하다고
    /// 확인하지 못했거나, 번호를 받은 뒤에 백업을 되살렸으면 고치지 않는다.
    fn edit<T>(
        &self,
        epoch: u64,
        work: impl FnOnce(&mut Connection) -> file_tidy_core::Result<T>,
    ) -> Result<T, String> {
        let (result, today) = {
            let mut editor = lock(&self.editor);
            {
                // 연결을 기다리는 사이에 막혔거나 되살렸을 수 있어 잠근 다음에 본다.
                let inner = lock(&self.inner);
                if !matches!(inner.phase, Phase::Ready) {
                    return Err(message::NOT_READY.into());
                }
                if let Some(reason) = inner.edit_blocked() {
                    return Err(reason.into());
                }
                if inner.epoch != epoch {
                    return Err(message::LIST_CHANGED.into());
                }
            }
            let conn = editor.as_mut().ok_or(message::NOT_READY)?;
            (work(conn), backup::today(conn).ok())
        };
        let done = result.map_err(|e| match message::sqlite_code(&e) {
            // 저장하지 않은 것은 확실하다. DB를 읽지도 못하는 상태면 다음 검색이 막는다.
            Some(message::IO) => message::edit_failed(&e).text,
            _ => self.told_or_stop(&e, message::edit_failed),
        })?;
        // 그날 처음 고쳤으면 백업한다. 다른 작업을 하고 있으면 다음에 고칠 때 한다. 백업하지
        // 못해도 저장은 되었고, 백업의 결과는 `status`로 알린다.
        if today.is_some() && lock(&self.inner).backup_day != today {
            let _ = self.retry_backup();
        }
        Ok(done)
    }

    /// 다시 백업해 본다. 백업하지 못해 고칠 수 없을 때 앱을 다시 켜지 않고 푼다.
    pub fn retry_backup(&self) -> Result<(), &'static str> {
        self.work(Job::Backup, || {
            let copy = lock(&self.inner).copy.clone();
            self.with_writer(|conn| Ok(self.back_up(conn, &copy)))
                .map_err(|e| self.failure(&e, message::retry_failed))?
                .map_err(Failure::Blocked)?;
            Ok(match lock(&self.inner).backup {
                Some(Err(_)) => Some(message::still_no_backup()),
                _ => None,
            })
        })
    }

    /// 멈춘 백업을 어떻게 할지 고르도록 지금과 백업의 차이를 알려 준다. 아무것도 바꾸지
    /// 않는다.
    pub fn choice(&self) -> Result<Choice, String> {
        let copy = {
            let inner = lock(&self.inner);
            if !inner.waits_for_choice() {
                return Err(message::nothing_to_choose().text);
            }
            inner.copy.clone()
        };
        let found = self.read(|conn| backup::compare(conn, &copy), message::choice_failed)?;
        Ok(message::choice(&found))
    }

    /// 멈춘 백업으로 되살린다. 지금 목록에 태그나 메모가 있으면 바꾸지 않는다.
    pub fn restore_backup(&self, seen: &str) -> Result<(), &'static str> {
        self.settle(Job::Restore, seen, backup::restore)
    }

    /// 멈춘 백업을 지금 상태로 바꾼다.
    pub fn replace_backup(&self, seen: &str) -> Result<(), &'static str> {
        self.settle(Job::Replace, seen, |conn, copy| backup::replace(conn, copy))
    }

    /// 답을 기다리는 백업에 `change`를 하고 다시 백업해 본다. `seen`은 화면이 보여 준
    /// `Choice`의 지문이다. 그 뒤에 어느 쪽이든 바뀌었으면 잃는 것이 확인 창에 보인 것과
    /// 다를 수 있어 아무것도 하지 않는다.
    fn settle(
        &self,
        job: Job,
        seen: &str,
        change: impl FnOnce(&mut Connection, &Path) -> file_tidy_core::Result<()>,
    ) -> Result<(), &'static str> {
        let (done, failed): (_, fn(&Error) -> Told) = match job {
            Job::Restore => (message::restored(), message::restore_failed),
            _ => (message::replaced(), message::replace_failed),
        };
        self.work(job, || {
            let copy = {
                let inner = lock(&self.inner);
                if !inner.waits_for_choice() {
                    return Err(Failure::Told(message::nothing_to_choose()));
                }
                inner.copy.clone()
            };
            let unusable = |e| self.failure(&e, failed);
            let mut outdated = false;
            let result = self
                .with_writer(|conn| {
                    // 번호와 목록이 함께 바뀌도록 끝날 때까지 검색과 열기, 태그 고치기를
                    // 기다리게 한다.
                    let _editor = lock(&self.editor);
                    let _reader = lock(&self.reader);
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        // 손상된 사본이 마지막 사본일 수 있어, 바꾸기도 온전할 때만 한다.
                        outdated = backup::compare(conn, &copy).map_err(unusable)?.stamp != seen;
                        if outdated {
                            return Err(Failure::Told(message::choice_changed()));
                        }
                        // 이 오류는 어느 파일의 것인지 모르므로 다시 견주어, 지금 DB를 읽지
                        // 못하면 막는다.
                        change(conn, &copy).map_err(|e| {
                            match backup::compare(conn, &copy).map_err(unusable) {
                                Err(blocked @ Failure::Blocked(_)) => blocked,
                                _ => Failure::Told(failed(&e)),
                            }
                        })
                    }));
                    if job == Job::Restore && !outdated {
                        self.numbers_changed(matches!(result, Ok(Ok(()))));
                    }
                    Ok(result)
                })
                .map_err(unusable)?;
            let result = match result {
                Ok(Err(e)) if outdated || matches!(e, Failure::Blocked(_)) => return Err(e),
                result => result,
            };

            self.catch_up(&copy, failed)?;
            result.unwrap_or_else(|panic| resume_unwind(panic))?;
            Ok(Some(done))
        })
    }

    /// DB를 통째로 바꾼 뒤에 옛 번호를 쓰지 못하게 한다. 마무리에서 실패해 `done`이 아니어도
    /// 번호는 이미 바뀌었을 수 있다. `editor`와 `reader`를 모두 잠근 채로 부른다.
    fn numbers_changed(&self, done: bool) {
        self.drops.forget();
        let mut inner = lock(&self.inner);
        inner.epoch += 1;
        inner.list_version += 1;
        if done {
            inner.report = ScanReport {
                version: inner.report.version + 1,
                ..ScanReport::default()
            };
        }
    }

    /// DB나 사본을 통째로 바꾼 뒤에 백업의 상태와 폴더 목록을 새로 읽는다. 바꾸다 실패했어도
    /// 상태가 달라졌을 수 있다.
    fn catch_up(&self, copy: &Path, failed: fn(&Error) -> Told) -> Result<(), Failure> {
        self.with_writer(|conn| Ok(self.back_up(conn, copy)))
            .map_err(|e| self.failure(&e, failed))?
            .map_err(Failure::Blocked)?;
        if let Err(e) = self.reload_folders() {
            // 옛 번호로 다른 폴더를 빼지 않게 한다.
            lock(&self.inner).folders.clear();
            return Err(self.failure(&e, message::reload_failed));
        }
        Ok(())
    }

    /// `pick`으로 고른 폴더에 지금 정리한 내용을 새 백업 파일로 저장한다.
    pub fn save_backup_file(
        &self,
        pick: impl FnOnce() -> io::Result<Option<PathBuf>>,
    ) -> Result<(), &'static str> {
        self.work(Job::SaveFile, || {
            let picked = pick().map_err(|e| Failure::Told(message::file_dialog_failed(&e)))?;
            let Some(folder) = picked else {
                return Ok(None);
            };
            let saved = self
                .with_writer(|conn| backup::export(conn, &folder))
                .map_err(|e| self.failure(&e, message::file_not_saved))?;
            Ok(Some(message::file_saved(&saved)))
        })
    }

    /// `pick`으로 고른 백업 파일을 확인하고, 불러오기 전에 보일 내용을 돌려준다. 아직 아무것도
    /// 바꾸지 않는다. 고르지 않았거나 불러올 수 없는 파일이면 없다.
    pub fn pick_backup_file(
        &self,
        pick: impl FnOnce() -> io::Result<Option<PathBuf>>,
    ) -> Result<Option<FileChoice>, &'static str> {
        let mut choice = None;
        self.work(Job::PickFile, || {
            lock(&self.inner).picked = None;
            self.may_load()?;
            let picked = pick().map_err(|e| Failure::Told(message::file_dialog_failed(&e)))?;
            let Some(file) = picked else {
                return Ok(None);
            };
            let found = self
                .with_writer(|conn| backup::inspect(conn, &file))
                .map_err(|e| self.failure(&e, message::file_not_loaded))?;
            if found.saved == 0 {
                return Err(Failure::Told(message::file_empty()));
            }
            choice = Some(message::file_choice(&file, &found));
            lock(&self.inner).picked = Some(file);
            Ok(None)
        })?;
        Ok(choice)
    }

    /// 확인한 백업 파일의 내용으로 지금 정리한 내용을 모두 바꾼다. `seen`은 화면이 보여 준
    /// `FileChoice`의 지문이다.
    pub fn load_backup_file(&self, seen: &str) -> Result<(), &'static str> {
        self.work(Job::LoadFile, || {
            self.may_load()?;
            let (copy, file) = {
                let mut inner = lock(&self.inner);
                (inner.copy.clone(), inner.picked.take())
            };
            let file = file.ok_or_else(|| Failure::Told(message::file_changed()))?;
            let result = self
                .with_writer(|conn| {
                    // 번호와 목록이 함께 바뀌도록 `settle`처럼 다른 연결을 기다리게 한다.
                    let _editor = lock(&self.editor);
                    let _reader = lock(&self.reader);
                    let changes = conn.total_changes();
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        let loaded = backup::import(conn, &file, seen, &copy);
                        if matches!(loaded, Ok(true)) {
                            // 하루 백업에는 바꾸기 전의 것이 있어 잃은 것으로 보인다. `import`가
                            // 지금 것과 하루 백업에만 있던 것을 따로 남겼으므로 새 내용으로 바꾼다. 실패하면 아래에서 알린다.
                            let _ = backup::replace(conn, &copy);
                        }
                        loaded
                    }));
                    // 바꾸기 전에 실패했으면 번호가 그대로라 쓰던 글을 저장할 수 있게 둔다.
                    if conn.total_changes() != changes {
                        self.numbers_changed(matches!(result, Ok(Ok(true))));
                    }
                    Ok(result)
                })
                .map_err(|e| self.failure(&e, message::file_not_loaded))?;
            let result = match result {
                Ok(Err(e)) => Ok(Err(self.failure(&e, message::file_not_loaded))),
                Ok(Ok(loaded)) => Ok(Ok(loaded)),
                Err(panic) => Err(panic),
            };
            if let Ok(Err(blocked @ Failure::Blocked(_))) = result {
                return Err(blocked);
            }
            self.catch_up(&copy, message::file_not_loaded)?;
            match result.unwrap_or_else(|panic| resume_unwind(panic))? {
                true => Ok(Some(message::file_loaded())),
                false => Err(Failure::Told(message::file_changed())),
            }
        })
    }

    /// 백업이 멈춰 있으면 불러오지 않는다. 사본에만 남은 것을 덮어쓰게 된다.
    fn may_load(&self) -> Result<(), Failure> {
        match lock(&self.inner).edit_blocked() {
            Some(reason) => Err(Failure::Told(Told::failed(reason))),
            None => Ok(()),
        }
    }

    /// 하루에 한 번 백업하고 결과를 남긴다. DB를 계속 쓸 수 없으면 전체 화면 안내를 낸다.
    fn back_up(&self, writer: &Connection, copy: &Path) -> Result<(), Message> {
        // 백업하는 사이에 날이 바뀌면 다음에 한 번 더 백업하도록 먼저 읽는다.
        let day = backup::today(writer).ok();
        let backup = match backup::daily(writer, copy) {
            Ok(outcome) => Ok(outcome),
            Err(e) if can_go_on(&e) => Err(message::backup_failed(&e)),
            Err(e) => return Err(message::check_failed(&e, has_backup(copy))),
        };
        let mut inner = lock(&self.inner);
        inner.backup = Some(backup);
        inner.backup_day = day;
        Ok(())
    }

    /// 작업과 상관없이 DB를 읽는다. DB를 믿을 수 없는 오류가 나면 막는다.
    fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> file_tidy_core::Result<T>,
        told: fn(&Error) -> Told,
    ) -> Result<T, String> {
        if !matches!(lock(&self.inner).phase, Phase::Ready) {
            return Err(message::NOT_READY.into());
        }
        let result = {
            let reader = lock(&self.reader);
            // 기다리는 사이에 막혔을 수 있다.
            work(reader.as_ref().ok_or(message::NOT_READY)?)
        };
        result.map_err(|e| self.told_or_stop(&e, told))
    }

    /// 작업이 아닌 일을 하다 난 오류를 알릴 문장. DB를 믿을 수 없으면 막는다. 연결을 하나도
    /// 잠그지 않은 채로 부른다.
    fn told_or_stop(&self, error: &Error, told: fn(&Error) -> Told) -> String {
        match self.failure(error, told) {
            Failure::Told(told) => told.text,
            Failure::Blocked(problem) => {
                self.stop(problem);
                message::NOT_READY.into()
            }
        }
    }

    /// `pick`으로 고른 폴더를 등록하고 이어서 훑는다. 고르지 않으면 아무것도 바꾸지 않는다.
    pub fn add_folder(
        &self,
        pick: impl FnOnce() -> io::Result<Option<PathBuf>>,
    ) -> Result<(), &'static str> {
        self.work(Job::AddFolder, || {
            let picked = pick().map_err(|e| Failure::Told(message::pick_failed(&e)))?;
            let Some(folder) = picked else {
                return Ok(None);
            };
            self.with_writer(|conn| roots::add(conn, &folder))
                .map_err(|e| self.failure(&e, message::add_failed))?;
            lock(&self.inner).list_version += 1;
            self.reload_folders()
                .map_err(|e| self.failure(&e, message::reload_failed))?;
            lock(&self.inner).job = Some(Job::Scan);
            self.scan()
        })
    }

    /// 폴더를 목록에서 뺀다. 파일과 태그, 메모는 그대로다. 번호를 받은 뒤에 백업을 되살렸으면
    /// 그 번호가 다른 폴더의 것일 수 있어 빼지 않는다.
    pub fn remove_folder(&self, id: i64, epoch: u64) -> Result<(), &'static str> {
        self.work(Job::RemoveFolder, || {
            let removed = {
                let inner = lock(&self.inner);
                if inner.epoch != epoch {
                    let changed = message::remove_failed(&Error::RootNotFound(id));
                    return Err(Failure::Told(changed));
                }
                inner.folders.iter().find(|root| root.id == id).cloned()
            };
            self.with_writer(|conn| roots::remove(conn, id))
                .map_err(|e| self.failure(&e, message::remove_failed))?;
            lock(&self.inner).list_version += 1;
            if let Some(root) = removed {
                self.forget_unseen(&root);
            }
            self.reload_folders()
                .map_err(|e| self.failure(&e, message::reload_failed))?;
            Ok(Some(message::folder_removed()))
        })
    }

    /// 등록한 폴더를 모두 훑는다. 끝날 때까지 돌아오지 않는다.
    pub fn start_scan(&self) -> Result<(), &'static str> {
        self.work(Job::Scan, || {
            if lock(&self.inner).folders.is_empty() {
                // 화면은 폴더가 없을 때의 안내를 그대로 보인다.
                return Ok(None);
            }
            self.scan()
        })
    }

    /// 지금 하는 훑기를 멈추게 한다. 훑는 중이 아니면 다음 훑기에 남지 않게 무시한다.
    pub fn cancel_scan(&self) {
        let inner = lock(&self.inner);
        if inner.job == Some(Job::Scan) {
            self.cancel.store(true, Relaxed);
        }
    }

    fn scan(&self) -> Result<Option<Told>, Failure> {
        let cancelled = || {
            self.checked.fetch_add(1, Relaxed);
            self.cancel.load(Relaxed)
        };
        let report = self
            .with_writer(|conn| scan::rescan(conn, FileIds::On, cancelled))
            .map_err(|e| self.failure(&e, message::scan_failed))?;
        let mut inner = lock(&self.inner);
        inner.list_version += 1;
        inner.report = ScanReport::new(report, inner.report.version + 1);
        Ok(Some(message::scan_done(self.cancel.load(Relaxed))))
    }

    /// 뺀 폴더에서 확인하지 못한 곳은 "이전 목록 그대로 둔다"는 말이 더는 맞지 않아 지운다.
    /// 직접 확인할 파일은 태그와 메모가 그대로 남아 있고 다시 알려 주지 않으므로 남긴다.
    fn forget_unseen(&self, root: &Root) {
        let mut inner = lock(&self.inner);
        let folder = Path::new(&root.path);
        let report = &mut inner.report;
        let before = report.unseen.len();
        report
            .unseen
            .retain(|place| !roots::is_within(Path::new(&place.path), folder, cfg!(windows)));
        if report.unseen.len() != before {
            report.version += 1;
        }
    }

    fn reload_folders(&self) -> file_tidy_core::Result<()> {
        let folders = match lock(&self.reader).as_ref() {
            Some(conn) => roots::list(conn)?,
            None => return Err(Error::Cancelled),
        };
        lock(&self.inner).folders = folders;
        Ok(())
    }

    /// 작업하는 사이에 검색이 DB의 손상을 찾아 막았으면 더 쓰지 않고 `Cancelled`를 낸다.
    /// 그때는 화면이 전체 화면 안내만 보이므로 작업의 결과는 보이지 않는다.
    fn with_writer<T>(
        &self,
        work: impl FnOnce(&mut Connection) -> file_tidy_core::Result<T>,
    ) -> file_tidy_core::Result<T> {
        let mut writer = lock(&self.writer);
        match writer.as_mut() {
            Some(conn) if !self.is_blocked() => work(conn),
            _ => Err(Error::Cancelled),
        }
    }

    fn is_blocked(&self) -> bool {
        matches!(lock(&self.inner).phase, Phase::Blocked(_))
    }

    /// DB의 손상일 수 있는 오류면 막고, 나머지는 `told`의 문구로 알린다.
    fn failure(&self, error: &Error, told: fn(&Error) -> Told) -> Failure {
        // SQLite는 글자가 깨진 것을 손상으로 보지 않지만, 되살리는 방법은 같다.
        let error = match is_broken_text(error) {
            true => &Error::DamagedDatabase,
            false => error,
        };
        let is_db = error.is_damaged_db() || matches!(error, Error::Sqlite(_));
        if !is_db || can_go_on(error) {
            return Failure::Told(told(error));
        }
        // 사본을 확인하는 동안 화면이 상태를 묻는 것을 막지 않는다.
        let copy = lock(&self.inner).copy.clone();
        Failure::Blocked(message::db_failed(error, has_backup(&copy)))
    }

    /// `folder`의 DB를 열고 하루에 한 번 백업한다. 오래 걸릴 수 있어 화면 스레드에서
    /// 부르지 않는다.
    pub fn start(&self, folder: &Path) {
        self.run(|| self.open_and_back_up(folder));
    }

    /// DB를 쓰지 못하게 하고 전체 화면 안내를 보인다. 훑는 중이면 훑기도 멈추게 한다.
    pub fn block(&self, problem: Message) {
        let mut inner = lock(&self.inner);
        inner.phase = Phase::Blocked(problem);
        self.cancel.store(true, Relaxed);
    }

    /// 시작하는 작업을 하고, 실패하거나 패닉하면 막는다.
    fn run(&self, work: impl FnOnce() -> Result<(), Message>) {
        let Ok(_job) = self.begin(Job::Startup) else {
            return;
        };
        // 여는 중에 패닉해도 화면이 "여는 중"에 머물지 않게 한다.
        let result = catch_unwind(AssertUnwindSafe(work));
        if let Err(problem) = result.unwrap_or_else(|_| Err(message::crashed())) {
            self.stop(problem);
        }
    }

    /// 시작을 마친 뒤의 작업을 하고 결과를 남긴다. 하지 못하면 이유를 돌려준다.
    fn work(
        &self,
        job: Job,
        work: impl FnOnce() -> Result<Option<Told>, Failure>,
    ) -> Result<(), &'static str> {
        let _job = self.begin(job)?;
        let result = catch_unwind(AssertUnwindSafe(work));
        // 패닉해도 하던 트랜잭션은 되돌려졌으므로 계속 쓸 수 있다.
        let result = result.unwrap_or_else(|_| Err(Failure::Told(message::job_crashed())));
        match result {
            Ok(told) => lock(&self.inner).told = told,
            Err(Failure::Told(told)) => lock(&self.inner).told = Some(told),
            Err(Failure::Blocked(problem)) => self.stop(problem),
        }
        Ok(())
    }

    /// 연결을 모두 더 쓰지 않고 막는다. 작업하는 중에 검색이 불러도 작업을 기다리지 않는다.
    fn stop(&self, problem: Message) {
        // 먼저 막아야, 아래에서 비켜 간 작업이 끝날 때 막힌 것을 알고 연결을 버린다.
        self.block(problem);
        // 연결을 닫으면 SQLite가 -wal을 손상된 DB에 합칠 수 있어 일부러 닫지 않는다.
        // 앱이 끝나면 운영체제가 파일을 놓는다.
        mem::forget(lock(&self.reader).take());
        // 태그나 메모를 고치는 중이면 길어도 몇 초 안에 끝난다.
        mem::forget(lock(&self.editor).take());
        match self.writer.try_lock() {
            Ok(mut writer) => mem::forget(writer.take()),
            Err(TryLockError::Poisoned(e)) => mem::forget(e.into_inner().take()),
            // 작업이 쓰고 있다. `JobGuard`가 버린다.
            Err(TryLockError::WouldBlock) => {}
        }
    }

    /// 다른 작업이 없으면 등록한다. 가드를 버리면 풀린다. 시작이 아닌 작업은 DB를 연
    /// 뒤에만 할 수 있다.
    fn begin(&self, job: Job) -> Result<JobGuard<'_>, &'static str> {
        let mut inner = lock(&self.inner);
        if inner.job.is_some() {
            return Err(message::WORKING);
        }
        if job != Job::Startup && !matches!(inner.phase, Phase::Ready) {
            return Err(message::NOT_READY);
        }
        inner.job = Some(job);
        inner.told = None;
        self.cancel.store(false, Relaxed);
        self.checked.store(0, Relaxed);
        Ok(JobGuard(self))
    }

    fn open_and_back_up(&self, folder: &Path) -> Result<(), Message> {
        let (path, copy) = (folder.join("meta.db"), folder.join("meta-backup.db"));
        let failed = |e: Error| message::open_failed(&e, has_backup(&copy));

        fs::create_dir_all(folder).map_err(|e| failed(e.into()))?;
        // 새 DB를 여러 연결이 동시에 만들면 실패할 수 있어 차례로 연다.
        let mut writer = lock(&self.writer);
        let writer = writer.insert(db::open(&path).map_err(failed)?);
        *lock(&self.editor) = Some(db::open(&path).map_err(failed)?);
        *lock(&self.reader) = Some(db::open(&path).map_err(failed)?);
        lock(&self.inner).copy.clone_from(&copy);
        self.reload_folders().map_err(|e| match can_go_on(&e) {
            true => failed(e),
            false => message::check_failed(&e, has_backup(&copy)),
        })?;
        lock(&self.inner).phase = Phase::Ready;
        self.back_up(writer, &copy)
    }
}

impl Inner {
    /// 정리한 내용을 고칠 수 없는 이유. 백업을 비교하지 못했거나 사용자가 답하기 전에 고치면,
    /// 백업이 덮이거나 백업으로 되살릴 수 없게 된다.
    fn edit_blocked(&self) -> Option<&'static str> {
        match self.backup {
            Some(Ok(Outcome::Made | Outcome::AlreadyMade)) => None,
            Some(Ok(Outcome::Kept { .. } | Outcome::KeptUnmarked { .. })) => {
                Some(message::EDIT_UNDECIDED)
            }
            Some(Err(_)) => Some(message::EDIT_NO_BACKUP),
            None => Some(message::EDIT_CHECKING),
        }
    }

    /// 사용자가 백업을 어떻게 할지 고를 때까지 백업이 멈춰 있는지.
    fn waits_for_choice(&self) -> bool {
        matches!(
            self.backup,
            Some(Ok(Outcome::Kept { .. } | Outcome::KeptUnmarked { .. }))
        )
    }
}

impl ScanReport {
    fn new(report: Report, version: u64) -> Self {
        let unseen = report.unseen.iter().map(|place| Place {
            path: place.path.to_string_lossy().into_owned(),
            reason: Some(message::place_reason(&place.reason)),
        });
        let unsure = report
            .unsure
            .into_iter()
            .map(|path| Place { path, reason: None });
        Self {
            version,
            unseen: unseen.collect(),
            unsure: unsure.collect(),
        }
    }
}

impl FoundFile {
    fn new(file: FileRow, epoch: u64) -> Self {
        Self {
            id: file.id,
            epoch,
            folder: folder_of(&file.path, &file.name).into(),
            size: message::size(file.size),
            bytes: file.size,
            modified_ms: file.modified_ms,
            missing: file.missing.then_some(message::FILE_GONE),
            name: file.name,
            label: file.label,
        }
    }
}

/// 파일이 있는 폴더의 경로. `C:\`처럼 드라이브만 남으면 끝의 구분자를 떼지 않는다.
fn folder_of<'a>(path: &'a str, name: &str) -> &'a str {
    let folder = path.strip_suffix(name).unwrap_or(path);
    match folder.strip_suffix(['\\', '/']) {
        Some(rest) if !rest.is_empty() && !rest.ends_with(':') => rest,
        _ => folder,
    }
}

/// 정리용 폴더의 이름이나 노트의 제목이 한도를 넘지 않는지. 앞뒤 공백은 저장하지 않으므로
/// 세지 않는다.
fn check_name(name: &str) -> Result<(), &'static str> {
    match name.trim().encode_utf16().count() > MAX_NAME {
        true => Err(message::NAME_TOO_LONG),
        false => Ok(()),
    }
}

/// 화면에서 고른 항목들. 고른 것이 없으면 거부한다.
fn chosen(items: &[TidyItem]) -> Result<Vec<Item>, &'static str> {
    if items.is_empty() {
        return Err(message::NOTHING_CHOSEN);
    }
    let item = |item: &TidyItem| match item.kind {
        TidyKind::Folder => Item::Folder(item.id),
        TidyKind::Note => Item::Note(item.id),
        TidyKind::File => Item::File(item.id),
    };
    Ok(items.iter().map(item).collect())
}

struct JobGuard<'a>(&'a AppState);

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        // 작업하는 동안 막혔으면 `stop`이 비켜 간 연결을 닫지 않고 버린다.
        if self.0.is_blocked() {
            mem::forget(lock(&self.0.writer).take());
        }
        lock(&self.0.inner).job = None;
    }
}

/// 잠근 채 패닉한 스레드가 있어도 계속 쓴다. 여기 있는 값은 한 번에 통째로 바꾼다.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 되살릴 태그나 메모가 든 온전한 백업이 있는지. 손상된 DB를 옮겨도 되는 근거다.
fn has_backup(copy: &Path) -> bool {
    backup::restorable(copy).is_ok_and(|count| count > 0)
}

/// DB에 든 글자가 깨져 읽지 못했는지.
fn is_broken_text(error: &Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = cause {
        if error.is::<Utf8Error>() {
            return true;
        }
        cause = error.source();
    }
    false
}

/// DB를 다루다 난 오류 가운데 DB의 손상이 아니라서 계속 써도 되는 것.
/// 여기에 없는 오류는 지금 DB의 내용을 읽지 못했다는 뜻일 수 있다.
fn can_go_on(error: &Error) -> bool {
    match error {
        Error::DamagedBackup
        | Error::BackupIo(_)
        | Error::Io(_)
        | Error::ForeignDatabase
        | Error::NewerVersion { .. } => true,
        _ => message::sqlite_code(error).is_some_and(|code| NOT_CONTENT.contains(&code)),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        slice,
        sync::{Arc, mpsc},
        thread,
        time::{Duration, Instant},
    };

    use file_tidy_core::{
        annotate::{add_tag, set_memo},
        organize::{Counts, Placed},
    };
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tempfile::TempDir;

    use super::*;
    use crate::drops::Spot;
    use crate::message::{
        BUSY, CANT_OPEN, FULL, IO, LOCKED, NO_MEMORY, PERMISSION, PROTOCOL, READ_ONLY,
    };

    // 아래 도우미는 임시 폴더의 DB 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
    #[allow(clippy::disallowed_methods)]
    fn bytes(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    #[allow(clippy::disallowed_methods)]
    fn put(path: &Path, content: &[u8]) {
        std::fs::write(path, content).unwrap();
    }

    #[allow(clippy::disallowed_methods)]
    fn set_read_only(path: &Path, read_only: bool) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    #[allow(clippy::disallowed_methods)]
    fn remove_folder_with_files(path: &Path) {
        std::fs::remove_dir_all(path).unwrap();
    }

    struct Data(TempDir);

    impl Data {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        /// 메모가 네 개인 DB와 그 백업이 있는 상태.
        fn with_backup() -> Self {
            let data = Self::new();
            let conn = data.open();
            conn.execute("INSERT INTO roots (id, path) VALUES (1, 'r')", [])
                .unwrap();
            for id in 1..=4 {
                conn.execute(
                    "INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
                     VALUES (?1, 1, ?1, ?1, ?1, ?1, 1, 1)",
                    [id],
                )
                .unwrap();
                set_memo(&conn, id, "", "메모").unwrap();
            }
            assert_eq!(backup::daily(&conn, &data.copy()).unwrap(), Outcome::Made);
            conn.close().unwrap();
            data
        }

        /// 실제 앱처럼 아직 없는 폴더를 쓴다.
        fn folder(&self) -> PathBuf {
            self.0.path().join("앱 데이터").join("file-tidy")
        }

        fn db(&self) -> PathBuf {
            self.folder().join("meta.db")
        }

        fn copy(&self) -> PathBuf {
            self.folder().join("meta-backup.db")
        }

        fn open(&self) -> Connection {
            fs::create_dir_all(self.folder()).unwrap();
            db::open(&self.db()).unwrap()
        }

        fn start(&self) -> AppState {
            let state = AppState::new();
            state.start(&self.folder());
            assert!(!state.status().busy);
            state
        }

        /// 빈 테스트 파일이 든 정리할 폴더를 만든다.
        fn files(&self, folder: &str, names: &[&str]) -> PathBuf {
            let folder = self.0.path().join(folder);
            fs::create_dir_all(&folder).unwrap();
            for name in names {
                put(&folder.join(name), b"");
            }
            folder
        }

        /// 첫 쪽만 남기고 망가뜨린다. 이런 파일도 열 수는 있다.
        fn damage_after_first_page(path: &Path) {
            let mut content = bytes(path);
            content[4096..].fill(0xAA);
            put(path, &content);
        }
    }

    fn problem(state: &AppState) -> Message {
        let status = state.status();
        assert_eq!(status.phase, "blocked");
        assert_eq!(status.progress, "");
        status.problem.unwrap()
    }

    fn notice(state: &AppState) -> Option<Message> {
        let status = state.status();
        assert_eq!(status.phase, "ready");
        let idle = match status.folders.is_empty() {
            true => message::NO_FOLDERS,
            false => message::READY,
        };
        assert_eq!(status.progress, idle);
        assert_eq!(status.problem, None);
        status.notice
    }

    /// 작업을 마친 뒤의 결과.
    fn told(state: &AppState) -> Option<Told> {
        let status = state.status();
        assert_eq!((status.phase, status.busy), ("ready", false));
        assert!(!status.scanning && !status.can_cancel && status.count.is_none());
        status.told
    }

    fn add(state: &AppState, folder: &Path) -> Result<(), &'static str> {
        state.add_folder(|| Ok(Some(folder.to_path_buf())))
    }

    fn folder_paths(state: &AppState) -> Vec<String> {
        let folders = state.status().folders;
        folders.into_iter().map(|folder| folder.path).collect()
    }

    /// DB에 있는 파일의 이름, 태그 수, 메모, 사라짐 표시.
    fn rows(state: &AppState) -> Vec<(String, i64, String, bool)> {
        let reader = lock(&state.reader);
        let mut stmt = reader
            .as_ref()
            .unwrap()
            .prepare(
                "SELECT name, (SELECT count(*) FROM file_tags WHERE file_id = id), memo, missing
                 FROM files ORDER BY name",
            )
            .unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
        rows.unwrap().map(|row| row.unwrap()).collect()
    }

    fn names(state: &AppState) -> Vec<String> {
        rows(state).into_iter().map(|row| row.0).collect()
    }

    /// 다른 스레드가 할 일을 기다리는 한도. 되지 않을 때만 여기까지 기다린다.
    const LIMIT: Duration = Duration::from_secs(20);

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < LIMIT, "기다려도 되지 않았다: {what}");
            thread::yield_now();
        }
    }

    /// `call`이 막히면 테스트가 멈추지 않고 실패하게 다른 스레드에서 부른다.
    fn in_time<T: Send + 'static>(
        state: &Arc<AppState>,
        call: impl FnOnce(&AppState) -> T + Send + 'static,
    ) -> T {
        let (state, (send, receive)) = (Arc::clone(state), mpsc::channel());
        thread::spawn(move || send.send(call(&state)));
        receive.recv_timeout(LIMIT).expect("끝나지 않았다")
    }

    impl AppState {
        /// 태그를 고르지 않고 찾는다.
        fn search(&self, query: &str, limit: usize) -> Result<Found, String> {
            self.find(query, &[], limit)
        }
    }

    fn found_names(state: &AppState, query: &str) -> Vec<String> {
        let found = state.search(query, MAX_FILES).unwrap();
        found.files.into_iter().map(|file| file.name).collect()
    }

    /// 훑기를 등록만 하고 첫 항목을 확인하기 전에 멈춰 둔 채 `during`을 한다.
    fn while_scanning(state: &AppState, during: impl FnOnce()) {
        // 훑기는 이 연결을 얻어야 시작한다.
        let writer = lock(&state.writer);
        thread::scope(|scope| {
            let scan = scope.spawn(|| state.start_scan());
            while !state.status().scanning {
                assert!(!scan.is_finished(), "훑기를 시작하지 못했다");
                thread::yield_now();
            }
            // 여기서 실패해도 훑기가 끝나야 테스트가 멈추지 않는다.
            let result = catch_unwind(AssertUnwindSafe(during));
            drop(writer);
            assert_eq!(scan.join().unwrap(), Ok(()));
            result.unwrap();
        });
    }

    fn stored(state: &AppState) -> Option<Outcome> {
        match &lock(&state.inner).backup {
            Some(Ok(outcome)) => Some(*outcome),
            _ => None,
        }
    }

    /// 버전 1 프로그램으로 백업한 뒤에 메모를 고친 상태.
    fn version_1_edited_after_the_backup() -> Data {
        let data = Data::new();
        fs::create_dir_all(data.folder()).unwrap();
        for path in [data.copy(), data.db()] {
            let conn = Connection::open(path).unwrap();
            conn.execute_batch(include_str!("../../core/tests/schema_v1.sql"))
                .unwrap();
            conn.close().unwrap();
        }
        let conn = Connection::open(data.db()).unwrap();
        // 버전 1 프로그램도 WAL로 쓴다.
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.execute("UPDATE files SET memo = '백업한 뒤에 쓴 메모'", [])
            .unwrap();
        conn.close().unwrap();
        data
    }

    fn version_and_memo(path: &Path) -> (i64, String) {
        let conn = Connection::open(path).unwrap();
        let sql = "SELECT (SELECT user_version FROM pragma_user_version), memo FROM files";
        conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    }

    /// 새 버전의 백업은 이전 버전으로 열 수 없으므로, 바꾸기 전의 사본은 따로 남는다.
    #[test]
    fn upgrade_keeps_a_separate_copy_of_the_old_db() {
        let data = version_1_edited_after_the_backup();
        let old = data.folder().join("meta-v1.db");
        let expected = (1, "백업한 뒤에 쓴 메모".to_string());
        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(stored(&state), Some(Outcome::Made));
        assert_eq!(version_and_memo(&old), expected);
        assert_eq!(version_and_memo(&data.copy()).0, db::SCHEMA_VERSION);
        drop(state);

        // 다음 백업도 이 사본을 바꾸지 않는다.
        let before = bytes(&old);
        let conn = Connection::open(data.copy()).unwrap();
        conn.execute("UPDATE backup SET day = '2000-01-01'", [])
            .unwrap();
        conn.close().unwrap();
        assert_eq!(stored(&data.start()), Some(Outcome::Made));
        assert!(bytes(&old) == before);
    }

    #[test]
    fn upgrade_without_a_copy_stops_and_changes_nothing() {
        let data = version_1_edited_after_the_backup();
        fs::create_dir(data.folder().join("meta-v1.tmp")).unwrap();
        let (db, copy) = (bytes(&data.db()), bytes(&data.copy()));
        let shown = problem(&data.start());
        assert!(
            shown.title.contains("사본을 남기지 못했습니다"),
            "{shown:?}"
        );
        assert!(bytes(&data.db()) == db);
        assert!(bytes(&data.copy()) == copy);
        assert_eq!(version_and_memo(&data.db()).0, 1);
    }

    #[test]
    fn first_start_makes_db_and_copy() {
        let data = Data::new();
        assert_eq!(AppState::new().status().phase, "opening");
        assert!(AppState::new().status().busy);

        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(stored(&state), Some(Outcome::Made));
        assert!(data.copy().exists());
        // 태그도 메모도 없는 백업은 되살릴 것이 없다.
        assert!(!has_backup(&data.copy()));
        for conn in [&state.writer, &state.editor, &state.reader] {
            let conn = lock(conn);
            let version: i64 = conn
                .as_ref()
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, db::SCHEMA_VERSION);
        }
        // 모든 연결은 같은 DB를 본다.
        lock(&state.writer)
            .as_ref()
            .unwrap()
            .execute("INSERT INTO roots (path) VALUES ('r')", [])
            .unwrap();
        let roots: i64 = lock(&state.reader)
            .as_ref()
            .unwrap()
            .query_row("SELECT count(*) FROM roots", [], |r| r.get(0))
            .unwrap();
        assert_eq!(roots, 1);
        drop(state);

        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(stored(&state), Some(Outcome::AlreadyMade));
    }

    #[test]
    fn damaged_db_blocks_everything_and_keeps_bytes() {
        // 열 때 드러나는 손상과, 열린 뒤 백업하다 드러나는 손상.
        for damage in [
            (|path| put(path, &[0xAA; 8192])) as fn(&Path),
            Data::damage_after_first_page,
        ] {
            let data = Data::with_backup();
            damage(&data.db());
            let before = (bytes(&data.db()), bytes(&data.copy()));

            let state = data.start();
            let shown = problem(&state);
            assert_eq!(shown, message::open_failed(&Error::DamagedDatabase, true));
            assert!(!shown.steps.is_empty());
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before);
            // 앱을 끄거나 다시 켜도 그대로다.
            drop(state);
            assert_eq!(problem(&data.start()), shown);
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before);
        }
    }

    /// 백업이 없으면 손상된 DB가 태그와 메모를 건질 마지막 파일이다.
    #[test]
    fn damaged_db_without_a_backup_is_not_moved() {
        let without_annotations = |copy: &Path| {
            let conn = Connection::open(copy).unwrap();
            conn.execute_batch("PRAGMA journal_mode = DELETE; UPDATE files SET memo = ''")
                .unwrap();
        };
        // 백업하지 못하고 남은 빈 파일, 태그와 메모가 없는 백업, 손상된 백업.
        let spoil: [&dyn Fn(&Path); 4] = [
            &|copy| put(copy, b""),
            &without_annotations,
            &Data::damage_after_first_page,
            &|copy| put(copy, &[0xAA; 8192]),
        ];
        // 열 때 드러나는 손상, 폴더 목록을 읽다 드러나는 손상, 백업하다 드러나는 손상.
        let damage: [&dyn Fn(&Path); 3] = [
            &|db| put(db, &[0xAA; 8192]),
            &|db| {
                let conn = Connection::open(db).unwrap();
                conn.execute_batch("ALTER TABLE roots RENAME TO gone")
                    .unwrap();
            },
            &Data::damage_after_first_page,
        ];
        for (i, spoil) in spoil.iter().enumerate() {
            for (j, damage) in damage.iter().enumerate() {
                let data = Data::with_backup();
                spoil(&data.copy());
                damage(&data.db());
                let before = files_in(&data.folder());
                for _ in 0..2 {
                    let shown = problem(&data.start());
                    assert!(shown.steps.is_empty(), "{i} {j}: {shown:?}");
                    assert!(!shown.open_folder, "{i} {j}");
                    let text = shown.body.concat();
                    assert!(text.contains("옮기거나 지우지 말고"), "{i} {j}: {text}");
                }
                // 확인하면서 사본을 바꾸거나 그 옆에 파일을 만들지 않는다.
                let copies = |files: &[(String, Vec<u8>)]| -> Vec<_> {
                    let mut files = files.to_vec();
                    files.retain(|(name, _)| name.starts_with("meta-backup"));
                    files
                };
                assert!(
                    copies(&files_in(&data.folder())) == copies(&before),
                    "{i} {j}"
                );
            }
        }
    }

    /// 폴더 안 파일의 이름과 내용.
    #[allow(clippy::disallowed_methods)]
    fn files_in(folder: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                let name = entry.file_name().into_string().unwrap();
                (name, bytes(&entry.path()))
            })
            .collect();
        files.sort();
        files
    }

    /// 안내한 순서대로 하면 백업에 태그와 메모가 있다고 알린다.
    #[test]
    fn moving_the_damaged_db_reports_what_the_backup_has() {
        let old = Data::with_backup();
        Data::damage_after_first_page(&old.db());
        problem(&old.start());
        // 막힌 연결은 테스트가 끝날 때까지 열려 있어 Windows에서는 DB를 옮길 수 없다.
        // 옮긴 뒤와 똑같이 백업만 있는 폴더를 만든다.
        let data = Data::new();
        fs::create_dir_all(data.folder()).unwrap();
        put(&data.copy(), &bytes(&old.copy()));
        let state = data.start();
        assert_eq!(stored(&state), Some(Outcome::Kept { lost: 4, total: 4 }));
    }

    #[test]
    fn db_that_cannot_be_opened_is_not_called_damaged() {
        let data = Data::with_backup();
        data.open()
            .pragma_update(None, "user_version", db::SCHEMA_VERSION + 1)
            .unwrap();
        let shown = problem(&data.start());
        assert!(shown.title.contains("새로운 버전"), "{shown:?}");

        // 폴더를 만들 자리에 파일이 있다.
        let data = Data::new();
        put(&data.0.path().join("앱 데이터"), b"");
        let shown = problem(&data.start());
        assert!(shown.steps.is_empty(), "{shown:?}");
        assert!(!shown.title.contains("손상"), "{shown:?}");
    }

    #[test]
    fn kept_is_reported_every_start() {
        let data = Data::with_backup();
        let conn = data.open();
        for id in 1..=3 {
            set_memo(&conn, id, "메모", "").unwrap();
        }
        conn.close().unwrap();
        let kept = Outcome::Kept { lost: 3, total: 4 };
        for _ in 0..3 {
            let state = data.start();
            assert_eq!(stored(&state), Some(kept));
            assert_eq!(notice(&state), message::backup_outcome(kept));
            assert!(notice(&state).is_some());
        }
    }

    #[test]
    fn kept_unmarked_is_reported() {
        let data = Data::with_backup();
        let conn = data.open();
        conn.execute("UPDATE files SET memo = ''", []).unwrap();
        conn.close().unwrap();
        let before = bytes(&data.copy());
        set_read_only(&data.copy(), true);
        let state = data.start();
        // Windows에서는 읽기 전용 파일이 있으면 임시 폴더를 지울 수 없다.
        set_read_only(&data.copy(), false);

        let unmarked = Outcome::KeptUnmarked { lost: 4, total: 4 };
        assert_eq!(stored(&state), Some(unmarked));
        assert_eq!(notice(&state), message::backup_outcome(unmarked));
        assert_eq!(bytes(&data.copy()), before);
    }

    #[test]
    fn damaged_copy_is_kept() {
        let data = Data::with_backup();
        Data::damage_after_first_page(&data.copy());
        let before = bytes(&data.copy());
        let state = data.start();
        let expected = message::backup_failed(&Error::DamagedBackup);
        assert_eq!(notice(&state), Some(expected));
        assert_eq!(bytes(&data.copy()), before);
    }

    /// 손상되었지만 SQLite가 손상이라고 알려 주지 않는 내용.
    const BROKEN: [&str; 3] = [
        "UPDATE files SET path_key = CAST(x'ff' AS TEXT) WHERE id = 1",
        "DROP TABLE file_tags",
        "ALTER TABLE files DROP COLUMN volume_serial",
    ];

    /// 사본만 읽을 수 없는데 멀쩡한 DB를 옮기라고 하면 안 된다.
    #[test]
    fn unreadable_copy_does_not_block_the_db() {
        for sql in BROKEN
            .into_iter()
            .chain(["CREATE TABLE kept (lost, total); INSERT INTO kept VALUES ('a', 'b')"])
        {
            let data = Data::with_backup();
            let copy = Connection::open(data.copy()).unwrap();
            copy.execute_batch(sql).unwrap();
            copy.close().unwrap();
            let before = (bytes(&data.db()), bytes(&data.copy()));
            let state = data.start();
            let expected = message::backup_failed(&Error::DamagedBackup);
            assert_eq!(notice(&state), Some(expected), "{sql}");
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before, "{sql}");
        }
    }

    /// 손상되었다고 알려 주지 않는 오류도 계속 쓰게 두지 않는다.
    #[test]
    fn unknown_backup_error_blocks() {
        for sql in BROKEN {
            let data = Data::with_backup();
            let conn = data.open();
            conn.execute_batch(sql).unwrap();
            conn.close().unwrap();
            let before = bytes(&data.copy());
            let shown = problem(&data.start());
            assert!(shown.title.contains("손상되었을 수"), "{sql}: {shown:?}");
            assert_eq!(bytes(&data.copy()), before, "{sql}");
        }
    }

    /// 강제 종료된 뒤라 -wal이 남은 손상된 DB. 연결을 닫으면 -wal이 DB에 합쳐진다.
    #[test]
    fn blocked_db_keeps_its_wal() {
        let source = Data::with_backup();
        let conn = source.open();
        conn.execute("INSERT INTO roots (id, path) VALUES (2, 's')", [])
            .unwrap();
        let data = Data::new();
        fs::create_dir_all(data.folder()).unwrap();
        for name in ["meta.db", "meta.db-wal", "meta-backup.db"] {
            put(
                &data.folder().join(name),
                &bytes(&source.folder().join(name)),
            );
        }
        Data::damage_after_first_page(&data.db());
        let wal = data.folder().join("meta.db-wal");
        let files = || [data.db(), wal.clone(), data.copy()].map(|path| bytes(&path));
        let before = files();
        assert!(!before[1].is_empty());

        let state = data.start();
        problem(&state);
        assert_eq!(files(), before);
        drop(state);
        assert_eq!(files(), before);
    }

    #[test]
    fn page_keeps_asking_during_the_backup() {
        let state = AppState::new();
        state.run(|| {
            lock(&state.inner).phase = Phase::Ready;
            let status = state.status();
            assert_eq!((status.phase, status.busy), ("ready", true));
            assert_eq!(status.progress, message::CHECKING_BACKUP);
            Ok(())
        });
        assert_eq!(notice(&state), None);
        assert!(!state.status().busy);
    }

    #[test]
    fn only_known_backup_errors_let_the_user_go_on() {
        let data = Data::new();
        let conn = data.open();
        let fail = |sql: &str| Error::from(conn.execute_batch(sql).unwrap_err());

        let locked = {
            let other = data.open();
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            conn.busy_timeout(Duration::ZERO).unwrap();
            fail("BEGIN IMMEDIATE")
        };
        let cant_open = Connection::open(data.folder().join("없음/a.db")).unwrap_err();
        let full = fail(
            "PRAGMA max_page_count = 1;
             CREATE TABLE big (a);
             INSERT INTO big VALUES (zeroblob(1000000));",
        );
        let read_only = fail("PRAGMA query_only = 1; CREATE TABLE t (a)");
        for (error, code) in [
            (locked, BUSY),
            (cant_open.into(), CANT_OPEN),
            (full, FULL),
            (read_only, READ_ONLY),
        ] {
            assert_eq!(message::sqlite_code(&error), Some(code), "{error:?}");
            assert!(can_go_on(&error), "{error:?}");
        }
        // 테스트에서 일으키기 어려운 오류는 목록에 있는지만 본다.
        for code in [PERMISSION, LOCKED, NO_MEMORY, PROTOCOL] {
            assert!(NOT_CONTENT.contains(&code), "{code}");
        }
        let disk_error = Error::Sqlite(std::io::Error::other("").into());
        assert_eq!(message::sqlite_code(&disk_error), Some(IO));
        for error in [
            Error::DamagedBackup,
            Error::BackupIo(std::io::Error::other("").into()),
            Error::Io(std::io::Error::other("")),
            Error::ForeignDatabase,
            Error::NewerVersion {
                found: 2,
                supported: 1,
            },
        ] {
            assert!(can_go_on(&error), "{error:?}");
        }
        let wrong_type = conn.query_row("SELECT 'a'", [], |r| r.get::<_, i64>(0));
        for error in [
            Error::DamagedDatabase,
            Error::NotADatabase,
            Error::BackupIsDatabase,
            // 사본의 것이 아니면 지금 DB를 읽지 못한 것이다.
            disk_error,
            fail("SELECT * FROM no_such_table"),
            wrong_type.unwrap_err().into(),
        ] {
            assert!(!can_go_on(&error), "{error:?}");
        }
    }

    #[test]
    fn panic_while_opening_is_shown_and_released() {
        let state = AppState::new();
        state.run(|| {
            assert!(state.begin(Job::Startup).is_err());
            let _writer = lock(&state.writer);
            let _inner = lock(&state.inner);
            panic!("테스트가 낸 패닉");
        });
        assert_eq!(problem(&state), message::crashed());
        assert!(!state.status().busy);
        assert!(lock(&state.writer).is_none());
    }

    #[test]
    fn panicked_job_is_released() {
        let state = AppState::new();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _job = state.begin(Job::Startup).unwrap();
            assert!(state.begin(Job::Startup).is_err());
            panic!("테스트가 낸 패닉");
        }));
        assert!(result.is_err());
        assert!(state.begin(Job::Startup).is_ok());

        // 켠 뒤의 작업은 알리고 나서 계속 쓸 수 있다.
        let data = Data::new();
        let state = data.start();
        let panics = || -> io::Result<Option<PathBuf>> { panic!("테스트가 낸 패닉") };
        assert_eq!(state.add_folder(panics), Ok(()));
        assert_eq!(told(&state), Some(message::job_crashed()));
        assert_eq!(add(&state, &data.files("문서", &["a.txt"])), Ok(()));
        assert_eq!(told(&state), Some(message::scan_done(false)));
    }

    #[test]
    fn add_then_list_and_remove_keeps_rows() {
        let data = Data::new();
        let state = data.start();
        assert_eq!(state.status().progress, message::NO_FOLDERS);

        let folder = data.files("문서", &["a.txt", "b.txt"]);
        let path = folder.to_str().unwrap().to_string();
        assert_eq!(add(&state, &folder), Ok(()));
        assert_eq!(folder_paths(&state), [path.as_str()]);
        let conn = &mut data.open();
        add_tag(conn, 1, "계약").unwrap();
        set_memo(conn, 1, "", "메모").unwrap();
        let before = rows(&state);
        assert_eq!(before.iter().map(|row| row.1).sum::<i64>(), 1);

        let id = state.status().folders[0].id;
        assert_eq!(state.remove_folder(id, 0), Ok(()));
        assert_eq!(told(&state), Some(message::folder_removed()));
        assert!(folder_paths(&state).is_empty());
        assert_eq!(rows(&state), before);
        // 다시 켜도 뺀 채로 남는다.
        drop(state);
        let state = data.start();
        assert!(folder_paths(&state).is_empty());

        // 다시 추가하면 태그와 메모가 같은 파일에 이어진다.
        assert_eq!(add(&state, &folder), Ok(()));
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(folder_paths(&state), [path.as_str()]);
        assert_eq!(rows(&state), before);
        // 다시 켜면 등록한 폴더가 바로 보이고, 켤 때는 훑지 않는다.
        drop(state);
        data.files("문서", &["c.txt"]);
        let state = data.start();
        assert_eq!(folder_paths(&state).len(), 1);
        assert_eq!(told(&state), None);
        assert_eq!(rows(&state), before);
    }

    #[test]
    fn unknown_folder_is_not_removed() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &[])).unwrap();
        assert_eq!(state.remove_folder(99, 0), Ok(()));
        let expected = message::remove_failed(&Error::RootNotFound(99));
        assert_eq!(told(&state), Some(expected));
        assert_eq!(folder_paths(&state).len(), 1);
    }

    /// 폴더 문제는 DB 문제와 구별해 알리기만 한다.
    #[test]
    fn overlapping_folder_is_explained() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt"]);
        add(&state, &folder).unwrap();

        let inside = data.files("문서/계약", &[]);
        for other in [&folder, &inside, &data.0.path().to_path_buf()] {
            assert_eq!(add(&state, other), Ok(()));
            let told = told(&state).unwrap();
            assert!(told.failed && told.text.contains("겹칩니다"), "{told:?}");
            assert_eq!(told.path.as_deref(), folder.to_str());
        }
        for (other, reason) in [
            (data.0.path().join("없음"), "찾을 수 없습니다"),
            (folder.join("a.txt"), "폴더가 아닙니다"),
        ] {
            assert_eq!(add(&state, &other), Ok(()));
            let told = told(&state).unwrap();
            assert!(told.failed && told.text.contains(reason), "{told:?}");
        }
        assert_eq!(folder_paths(&state).len(), 1);
    }

    #[test]
    fn cancelled_or_failed_choice_changes_nothing() {
        let data = Data::new();
        let state = data.start();
        // 선택 창이 열린 동안에는 다시 열 수 없고, 화면은 계속 물을 수 있다.
        let cancelled = state.add_folder(|| {
            assert_eq!(state.status().progress, message::ADDING);
            assert_eq!(
                state.add_folder(|| panic!("선택 창이 두 번 열렸다")),
                Err(message::WORKING)
            );
            assert_eq!(state.start_scan(), Err(message::WORKING));
            assert_eq!(state.remove_folder(1, 0), Err(message::WORKING));
            Ok(None)
        });
        assert_eq!(cancelled, Ok(()));
        assert_eq!(told(&state), None);

        let unsupported = || Err(io::ErrorKind::Unsupported.into());
        assert_eq!(state.add_folder(unsupported), Ok(()));
        assert!(told(&state).unwrap().text.contains("Windows에서만"));
        let broken = || Err(io::Error::other("선택 창이 고장 났다"));
        assert_eq!(state.add_folder(broken), Ok(()));
        assert_eq!(
            told(&state),
            Some(message::pick_failed(&io::Error::other("")))
        );
        assert!(folder_paths(&state).is_empty());
    }

    /// 폴더를 추가한 뒤 이어지는 훑기도 진행이 보이고 취소된다.
    #[test]
    fn scan_after_adding_shows_progress_and_is_cancelled() {
        let data = Data::new();
        let state = Arc::new(data.start());
        let folder = data.files("문서", &["a.txt"]);
        // 등록한 뒤 목록을 다시 읽을 때 멈춰 둔다.
        let reader = lock(&state.reader);
        let (send, added) = mpsc::channel();
        let adding = Arc::clone(&state);
        thread::spawn(move || send.send(add(&adding, &folder)));
        let db = data.open();
        wait_until("폴더 등록", || roots::list(&db).unwrap().len() == 1);
        // 이제 훑기를 시작하지 못하게 하고 목록을 읽게 둔다.
        let writer = lock(&state.writer);
        assert_eq!(state.status().progress, message::ADDING);
        assert!(!state.status().can_cancel);
        drop(reader);
        wait_until("훑기 시작", || state.status().scanning);
        let status = state.status();
        assert!(status.busy && status.can_cancel);
        assert_eq!(status.progress, message::SCANNING);
        assert_eq!(status.count, Some(message::scan_count(0)));
        assert_eq!(folder_paths(&state).len(), 1);
        state.cancel_scan();
        assert_eq!(state.status().progress, message::CANCELLING);
        drop(writer);

        assert_eq!(added.recv_timeout(LIMIT), Ok(Ok(())));
        assert_eq!(told(&state), Some(message::scan_failed(&Error::Cancelled)));
        assert_eq!(folder_paths(&state).len(), 1);
        assert_eq!(names(&state), [""; 0]);
    }

    /// DB에 반영한 뒤에 목록만 읽지 못하면 추가하거나 빼지 못했다고 하지 않는다.
    #[test]
    fn unread_folder_list_is_not_called_a_failed_change() {
        let data = Data::new();
        let state = data.start();
        // 다른 프로그램이 잠근 DB. 읽을 때 손상이 아닌 오류가 난다.
        let path = data.0.path().join("잠긴.db");
        let owner = Connection::open(&path).unwrap();
        owner
            .execute_batch("CREATE TABLE t (a); BEGIN EXCLUSIVE")
            .unwrap();
        let locked = Connection::open(&path).unwrap();
        locked.busy_timeout(Duration::ZERO).unwrap();
        let folder = data.files("문서", &["a.txt"]);

        let reader = lock(&state.reader).replace(locked);
        for change in [
            (|state: &AppState, folder: &Path| add(state, folder)) as fn(&AppState, &Path) -> _,
            |state, _| state.remove_folder(1, 0),
        ] {
            let before = state.status().list_version;
            assert_eq!(change(&state, &folder), Ok(()));
            let told = told(&state).unwrap();
            assert!(told.failed, "{told:?}");
            assert!(told.text.contains("목록은 바꿨지만"), "{told:?}");
            assert!(state.status().list_version > before);
        }
        // 추가와 빼기는 모두 DB에 반영되었다.
        *lock(&state.reader) = reader;
        let active: i64 = data
            .open()
            .query_row("SELECT active FROM roots", [], |r| r.get(0))
            .unwrap();
        assert_eq!(active, 0);
    }

    #[test]
    fn scan_fills_the_list() {
        let data = Data::new();
        let state = data.start();
        // 등록한 폴더가 없으면 훑지 않는다.
        assert_eq!(state.start_scan(), Ok(()));
        assert_eq!(told(&state), None);
        assert_eq!(state.scan_report().version, 0);

        let folder = data.files("문서", &["a.txt"]);
        data.files("문서/안쪽", &["b.txt"]);
        assert_eq!(add(&state, &folder), Ok(()));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
        // 폴더 둘과 항목 셋을 확인했다.
        assert_eq!(state.checked.load(Relaxed), 5);

        data.files("문서", &["c.txt"]);
        assert_eq!(state.start_scan(), Ok(()));
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(names(&state), ["a.txt", "b.txt", "c.txt"]);
        assert_eq!(state.scan_report().unseen, []);
    }

    #[test]
    fn second_scan_is_refused() {
        let data = Data::new();
        let state = Arc::new(data.start());
        let folder = data.files("문서", &["a.txt"]);
        add(&state, &folder).unwrap();
        while_scanning(&state, || {
            // 거부하지 않으면 훑기가 쓰는 연결을 기다린다.
            assert_eq!(in_time(&state, |s| s.start_scan()), Err(message::WORKING));
            let add_again = move |state: &AppState| add(state, &folder);
            assert_eq!(in_time(&state, add_again), Err(message::WORKING));
            let removed = in_time(&state, |s| s.remove_folder(1, 0));
            assert_eq!(removed, Err(message::WORKING));
            state.checked.store(12_345, Relaxed);
            let status = state.status();
            assert!(status.busy && status.can_cancel);
            assert_eq!(status.progress, message::SCANNING);
            assert!(status.count.unwrap().contains("12,345"));
        });
        assert_eq!(told(&state), Some(message::scan_done(false)));
    }

    /// 새 작업을 시작하면 이전 작업의 결과와 확인한 수가 남아 있지 않다.
    #[test]
    fn new_job_starts_without_old_results() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_ne!(state.checked.load(Relaxed), 0);
        while_scanning(&state, || {
            let status = state.status();
            assert_eq!(status.told, None);
            assert_eq!(status.count, Some(message::scan_count(0)));
        });
        // 화면은 버전이 바뀌어야 새 결과를 그리고 목록을 다시 찾는다.
        let versions = || (state.status().report.version, state.status().list_version);
        let before = versions();
        state.start_scan().unwrap();
        let after = versions();
        assert!(after.0 > before.0 && after.1 > before.1);
    }

    /// 다 훑고 목록에 반영하는 동안 누른 취소는 듣지 않고, 그렇게 알린다.
    #[test]
    fn late_cancel_is_explained() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        data.files("문서", &["b.txt"]);
        // 다른 연결이 쓰는 중이면 훑기는 반영하기 직전에 이 함수를 부르며 기다린다.
        let other = data.open();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (send, waiting) = mpsc::channel();
        state
            .with_writer(|conn| {
                Ok(conn.busy_handler(Some(move |_| {
                    let _ = send.send(());
                    thread::yield_now();
                    true
                }))?)
            })
            .unwrap();
        thread::scope(|scope| {
            let scan = scope.spawn(|| state.start_scan());
            let applying = waiting.recv_timeout(LIMIT);
            state.cancel_scan();
            let cancelling = state.status().progress;
            other.execute_batch("ROLLBACK").unwrap();
            assert_eq!(scan.join().unwrap(), Ok(()));
            assert_eq!((applying, cancelling), (Ok(()), message::CANCELLING));
        });
        assert_eq!(told(&state), Some(message::scan_done(true)));
        assert_ne!(message::scan_done(true), message::scan_done(false));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
    }

    #[test]
    fn search_finds_what_the_scan_listed() {
        let data = Data::new();
        let state = data.start();
        // 폴더가 없어도 오류가 아니다.
        assert_eq!(state.search("", PAGE).unwrap().files, []);

        let folder = data.files("문서", &["계약서 2026.txt", "b.txt"]);
        data.files("문서/안쪽", &["&lt;b&gt;.txt"]);
        add(&state, &folder).unwrap();
        assert_eq!(
            found_names(&state, " "),
            ["&lt;b&gt;.txt", "b.txt", "계약서 2026.txt"]
        );
        assert_eq!(found_names(&state, "2026 계약"), ["계약서 2026.txt"]);

        let found = state.search("안쪽", PAGE).unwrap();
        assert_eq!(found.summary, message::found(1, 1));
        assert_eq!((found.hint, found.more, found.capped), (None, None, None));
        let [file] = &found.files[..] else {
            panic!("{:?}", found.files);
        };
        assert_eq!(file.folder, folder.join("안쪽").to_str().unwrap());
        assert_eq!(file.size, message::size(0));
        assert_eq!(file.missing, None);
        let path = folder.join("안쪽").join("&lt;b&gt;.txt");
        assert_eq!(
            state.file_path(file.id, file.epoch).as_deref(),
            Ok(path.to_str().unwrap())
        );

        let none = state.search("없는/것", PAGE).unwrap();
        assert_eq!(none.summary, message::none_found("없는/것", false));
        assert_eq!(none.hint, Some(message::SLASH));

        // 뺀 폴더의 파일은 찾거나 열 수 없다.
        let id = file.id;
        state.remove_folder(1, 0).unwrap();
        assert_eq!(found_names(&state, ""), [""; 0]);
        for id in [id, 99] {
            assert_eq!(state.file_path(id, 0), Err(message::LIST_CHANGED.into()));
        }
    }

    #[test]
    fn missing_file_is_marked() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt", "b.txt"])).unwrap();
        data.open()
            .execute("UPDATE files SET missing = 1 WHERE name = 'a.txt'", [])
            .unwrap();
        let files = state.search("", PAGE).unwrap().files;
        let marks: Vec<_> = files.iter().map(|f| (f.name.as_str(), f.missing)).collect();
        assert_eq!(
            marks,
            [("b.txt", None), ("a.txt", Some(message::FILE_GONE))]
        );
    }

    #[test]
    fn limit_is_clamped() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &[])).unwrap();
        let conn = data.open();
        let put_files = |ids: std::ops::RangeInclusive<usize>| {
            conn.execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT {} UNION ALL SELECT i + 1 FROM n WHERE i < {})
                 INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
                 SELECT 1, i, i, i, i, 1, 1 FROM n",
                ids.start(),
                ids.end()
            ))
            .unwrap();
        };
        put_files(1..=1_000);
        let shown = |limit| {
            let found = state.search("", limit).unwrap();
            (found.files.len(), found.more, found.capped)
        };
        let more = |count| Some(message::more(count));
        assert_eq!(shown(0), (1, more(100), None));
        assert_eq!(shown(100), (100, more(100), None));
        assert_eq!(shown(950), (950, more(50), None));
        assert_eq!(shown(usize::MAX), (1_000, None, None));
        // 하나만 넘어도 한도 때문에 보이지 않는 것이 있다고 알린다.
        put_files(1_001..=1_001);
        assert_eq!(shown(usize::MAX), (1_000, None, Some(message::CAPPED)));
        assert_eq!(shown(1_001), (1_000, None, Some(message::CAPPED)));
        assert_eq!(
            state.search("", 1_000).unwrap().summary,
            message::found(1_001, 1_000)
        );
        assert!(message::CAPPED.starts_with("1,000개"));
    }

    #[test]
    fn long_query_is_refused() {
        let data = Data::new();
        let state = data.start();
        // 이 이모지는 UTF-16으로 두 자다.
        for (query, fits) in [
            ("가".repeat(MAX_QUERY), true),
            ("가".repeat(MAX_QUERY + 1), false),
            ("😀".repeat(MAX_QUERY / 2), true),
            ("😀".repeat(MAX_QUERY / 2) + "a", false),
        ] {
            match state.search(&query, PAGE) {
                Ok(_) => assert!(fits, "{query}"),
                Err(text) => assert!(!fits && text == message::QUERY_TOO_LONG, "{text}"),
            }
        }
        assert!(message::QUERY_TOO_LONG.contains("200자"));
    }

    /// 항목을 확인하던 훑기를 멈춰 둔 채 `during`을 한다. 훑기는 `writer`를 쥐고 있다.
    fn in_the_middle_of_a_scan(state: &AppState, during: impl FnOnce()) {
        let (reached, middle) = mpsc::channel();
        let (go_on, wait) = mpsc::channel::<()>();
        thread::scope(|scope| {
            let scan = scope.spawn(move || {
                state.work(Job::Scan, || {
                    let mut stops = Some((reached, wait));
                    let cancelled = || {
                        if let Some((reached, wait)) = stops.take() {
                            let _ = reached.send(());
                            // `go_on`을 버리면 이어 간다.
                            let _ = wait.recv();
                        }
                        state.cancel.load(Relaxed)
                    };
                    state
                        .with_writer(|conn| scan::rescan(conn, FileIds::On, cancelled))
                        .map_err(|e| state.failure(&e, message::scan_failed))?;
                    Ok(Some(message::scan_done(false)))
                })
            });
            let in_middle = middle.recv_timeout(LIMIT);
            let result = catch_unwind(AssertUnwindSafe(during));
            drop(go_on);
            assert_eq!(scan.join().unwrap(), Ok(()));
            assert_eq!(in_middle, Ok(()));
            result.unwrap();
        });
    }

    #[test]
    fn search_works_while_a_scan_is_running() {
        let data = Data::new();
        let state = Arc::new(data.start());
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        data.files("문서", &["b.txt"]);
        in_the_middle_of_a_scan(&state, || {
            assert!(state.writer.try_lock().is_err());
            assert_eq!(in_time(&state, |s| found_names(s, "txt")), ["a.txt"]);
            assert!(in_time(&state, |s| s.file_path(1, 0)).is_ok());
            let empty = in_time(&state, |s| s.search("", PAGE));
            assert_eq!(empty.unwrap().files.len(), 1);
            // 이 검색이 막히지 않아야 훑는 동안의 안내가 맞다.
            assert!(message::SCANNING.contains("검색할 수 있습니다"));
        });
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(found_names(&state, "txt"), ["a.txt", "b.txt"]);
    }

    #[test]
    fn empty_list_during_a_scan_says_to_wait() {
        let data = Data::new();
        let state = Arc::new(data.start());
        add(&state, &data.files("문서", &[])).unwrap();
        let summary = || in_time(&state, |s| s.search("", PAGE).unwrap().summary);
        assert_eq!(summary(), message::none_found("", false));
        while_scanning(&state, || {
            assert_eq!(summary(), message::none_found("", true));
        });
    }

    /// 파일 하나가 든 폴더를 훑은 뒤 다시 켜서, -wal에만 있는 내용을 두고 DB를 망가뜨린
    /// 상태. 망가뜨린 뒤의 DB, -wal, 사본의 내용도 돌려준다.
    fn damaged_while_running(data: &Data) -> (Arc<AppState>, [Vec<u8>; 3]) {
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        back_up_with_memo(data, &state);
        drop(state);
        let state = data.start();
        state
            .with_writer(|conn| {
                conn.execute("INSERT INTO roots (path, active) VALUES ('뺀 폴더', 0)", [])?;
                Ok(())
            })
            .unwrap();
        Data::damage_after_first_page(&data.db());
        let files = files_of(data);
        assert!(!files[1].is_empty());
        (Arc::new(state), files)
    }

    /// 첫 파일에 메모를 달고 백업한다. -wal에는 남기지 않는다.
    fn back_up_with_memo(data: &Data, state: &AppState) {
        state
            .with_writer(|conn| {
                set_memo(conn, 1, "", "메모")?;
                backup::replace(conn, &data.copy())?;
                Ok(conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?)
            })
            .unwrap();
    }

    fn files_of(data: &Data) -> [Vec<u8>; 3] {
        let wal = data.folder().join("meta.db-wal");
        [data.db(), wal, data.copy()].map(|path| bytes(&path))
    }

    #[test]
    fn damage_found_by_a_search_blocks() {
        for read in [
            (|state: &AppState| state.search("a", PAGE).map(drop)) as fn(&AppState) -> _,
            |state| state.file_path(1, 0).map(drop),
            |state| state.file_details(1, 0).map(drop),
            |state| state.add_tag(1, 0, "계약").map(drop),
            |state| state.remove_tag(1, 0, "계약").map(drop),
        ] {
            let data = Data::new();
            let (state, before) = damaged_while_running(&data);
            assert_eq!(read(&state), Err(message::NOT_READY.into()));
            let expected = message::open_failed(&Error::DamagedDatabase, true);
            assert_eq!(problem(&state), expected);
            assert!(!state.status().busy);
            assert_eq!(read(&state), Err(message::NOT_READY.into()));
            assert_eq!(state.start_scan(), Err(message::NOT_READY));
            assert!(lock(&state.reader).is_none() && lock(&state.writer).is_none());
            assert!(lock(&state.editor).is_none());
            drop(state);
            // 연결을 닫지 않아 손상된 DB에 -wal이 합쳐지지 않는다.
            assert_eq!(files_of(&data), before);
        }
    }

    /// 훑는 중에 검색이 손상을 찾으면 훑기를 기다리지 않고 막고, 훑기는 반영하지 않고
    /// 끝난다.
    #[test]
    fn damage_found_by_a_search_stops_the_scan() {
        // 항목을 확인하는 중일 때와, 연결을 얻기 전일 때.
        for pause in
            [in_the_middle_of_a_scan, while_scanning] as [fn(&AppState, Box<dyn FnOnce()>); 2]
        {
            let data = Data::new();
            let (state, before) = damaged_while_running(&data);
            let searching = Arc::clone(&state);
            pause(
                &state,
                Box::new(move || {
                    let found = in_time(&searching, |s| s.search("a", PAGE).map(drop));
                    assert_eq!(found, Err(message::NOT_READY.into()));
                    let status = in_time(&searching, |s| s.status());
                    assert_eq!((status.phase, status.busy), ("blocked", true));
                    assert!(status.problem.is_some());
                }),
            );
            let expected = message::open_failed(&Error::DamagedDatabase, true);
            assert_eq!(problem(&state), expected);
            assert!(!state.status().busy);
            assert!(lock(&state.reader).is_none() && lock(&state.writer).is_none());
            drop(state);
            assert_eq!(files_of(&data), before);
        }
    }

    /// 백업하는 중에 검색이 막아도 백업이 끝날 때 연결을 닫지 않는다.
    #[test]
    fn block_during_the_backup_drops_the_writer() {
        let data = Data::new();
        let state = Arc::new(AppState::new());
        // `run`은 패닉도 잡으므로 안에서 본 것을 밖에서 확인한다.
        let mut seen = None;
        state.run(|| {
            state.open_and_back_up(&data.folder())?;
            let writer = lock(&state.writer);
            in_time(&state, |s| s.stop(message::crashed()));
            let kept = writer.is_some();
            drop(writer);
            // 연결이 아직 남아 있어도 막힌 뒤에는 쓰지 않는다.
            let used = state.with_writer(|_| Ok(()));
            seen = Some((kept, matches!(used, Err(Error::Cancelled))));
            Ok(())
        });
        assert_eq!(seen, Some((true, true)));
        assert_eq!(problem(&state), message::crashed());
        assert!(lock(&state.writer).is_none());
    }

    /// 막힌 뒤에는 훑던 것도 DB에 반영하지 않는다.
    #[test]
    fn blocked_scan_writes_nothing() {
        let data = Data::new();
        let state = Arc::new(data.start());
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        data.files("문서", &["b.txt"]);
        in_the_middle_of_a_scan(&state, || {
            in_time(&state, |s| s.stop(message::crashed()));
        });
        assert_eq!(problem(&state), message::crashed());
        let files: i64 = data
            .open()
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(files, 1);
    }

    #[test]
    fn search_waits_for_the_db() {
        let state = AppState::new();
        assert_eq!(state.search("", PAGE), Err(message::NOT_READY.into()));
        assert_eq!(state.file_path(1, 0), Err(message::NOT_READY.into()));
    }

    #[test]
    fn folder_of_windows_paths() {
        for (path, name, folder) in [
            (r"C:\문서\a.pdf", "a.pdf", r"C:\문서"),
            (r"C:\a.pdf", "a.pdf", r"C:\"),
            (r"\\서버\공유\a.pdf", "a.pdf", r"\\서버\공유"),
            ("/문서/a.pdf", "a.pdf", "/문서"),
            ("/a.pdf", "a.pdf", "/"),
        ] {
            assert_eq!(folder_of(path, name), folder);
        }
    }

    #[test]
    fn cancelled_scan_changes_nothing() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        let (before, report) = (rows(&state), state.scan_report());
        data.files("문서", &["b.txt"]);

        // 훑지 않을 때 누른 취소는 다음 훑기에 남지 않는다. 아래에서 첫 상태로 확인한다.
        state.cancel_scan();
        while_scanning(&state, || {
            assert!(state.status().can_cancel);
            state.cancel_scan();
            let status = state.status();
            assert!(status.scanning && !status.can_cancel);
            assert_eq!(status.progress, message::CANCELLING);
        });
        assert_eq!(told(&state), Some(message::scan_failed(&Error::Cancelled)));
        assert_eq!(rows(&state), before);
        assert_eq!(state.scan_report(), report);

        // 취소한 다음 훑기는 끝까지 간다.
        assert_eq!(state.start_scan(), Ok(()));
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);

        // 폴더를 고르는 동안 온 취소는 이어지는 훑기를 멈추지 않는다.
        let other = data.files("다른 폴더", &["c.txt"]);
        let added = state.add_folder(|| {
            state.cancel_scan();
            Ok(Some(other))
        });
        assert_eq!(added, Ok(()));
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(names(&state), ["a.txt", "b.txt", "c.txt"]);
    }

    /// 확인하지 못한 곳이 하나 있는 상태. 등록한 폴더가 통째로 사라졌다.
    fn with_unseen(data: &Data) -> (AppState, PathBuf) {
        let state = data.start();
        let gone = data.files("사라질 폴더", &["a.txt"]);
        add(&state, &gone).unwrap();
        remove_folder_with_files(&gone);
        state.start_scan().unwrap();
        assert_eq!(told(&state), Some(message::scan_done(false)));
        (state, gone)
    }

    #[test]
    fn report_survives_reload() {
        let data = Data::new();
        let (state, gone) = with_unseen(&data);
        // 사라진 폴더의 파일은 이전 목록 그대로 둔다.
        assert_eq!(rows(&state), [("a.txt".into(), 0, String::new(), false)]);
        for _ in 0..2 {
            let summary = state.status().report;
            assert_eq!(summary.unseen, message::unseen(1));
            assert_eq!(summary.unsure, None);
            let report = state.scan_report();
            assert_eq!(report.version, summary.version);
            assert_eq!(report.unseen.len(), 1);
            assert_eq!(report.unseen[0].path, gone.to_str().unwrap());
            let reason = report.unseen[0].reason.as_ref().unwrap();
            assert!(reason.contains("찾을 수 없습니다"), "{reason}");
        }
    }

    #[test]
    fn removing_a_folder_drops_only_its_unseen_places() {
        let data = Data::new();
        let (state, gone) = with_unseen(&data);
        add(&state, &data.files("문서", &["b.txt"])).unwrap();
        let unsure = Place {
            path: gone.join("a.txt").to_str().unwrap().into(),
            reason: None,
        };
        lock(&state.inner).report.unsure.push(unsure.clone());
        let before = state.scan_report();
        assert_eq!(before.unseen.len(), 1);

        let [first, second] = &state.status().folders[..] else {
            panic!("폴더가 둘이어야 한다");
        };
        state.remove_folder(second.id, 0).unwrap();
        assert_eq!(state.scan_report(), before);
        state.remove_folder(first.id, 0).unwrap();
        let after = state.scan_report();
        assert_eq!(after.unseen, []);
        assert_eq!(after.unsure, [unsure]);
        assert!(after.version > before.version);
        assert!(state.status().report.unsure.is_some());
    }

    /// 다른 프로그램이 DB를 쓰고 있어 실패한 훑기. DB의 손상이 아니라서 막지 않는다.
    #[test]
    fn failed_scan_keeps_last_report() {
        let data = Data::new();
        let (state, _) = with_unseen(&data);
        data.files("사라질 폴더", &["b.txt"]);
        let (before, report) = (rows(&state), state.scan_report());
        let other = data.open();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        state
            .with_writer(|conn| Ok(conn.busy_timeout(Duration::ZERO)?))
            .unwrap();
        assert_eq!(state.start_scan(), Ok(()));
        let failed = told(&state).unwrap();
        assert!(failed.failed, "{failed:?}");
        assert!(failed.text.contains("다른 프로그램이"), "{failed:?}");
        assert_eq!(rows(&state), before);
        assert_eq!(state.scan_report(), report);

        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(state.start_scan(), Ok(()));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
        assert_eq!(state.scan_report().unseen, []);
    }

    /// 켠 뒤에 DB가 손상되면 막고, 손상된 DB에 -wal을 합치지 않는다.
    #[test]
    fn damage_found_while_scanning_blocks() {
        // 오늘 백업한 적이 있을 때와, 백업 사본도 쓸 수 없을 때.
        for has_backup in [true, false] {
            let data = Data::new();
            let state = data.start();
            add(&state, &data.files("문서", &["a.txt"])).unwrap();
            back_up_with_memo(&data, &state);
            drop(state);
            if !has_backup {
                Data::damage_after_first_page(&data.copy());
            }
            let state = data.start();
            assert_eq!(notice(&state).is_none(), has_backup);
            // 이 내용은 -wal에만 있다.
            data.files("문서", &["b.txt"]);
            state
                .with_writer(|conn| {
                    conn.execute("INSERT INTO roots (path, active) VALUES ('뺀 폴더', 0)", [])?;
                    Ok(conn.execute_batch("PRAGMA shrink_memory")?)
                })
                .unwrap();
            Data::damage_after_first_page(&data.db());
            let wal = data.folder().join("meta.db-wal");
            let files = || [data.db(), wal.clone(), data.copy()].map(|path| bytes(&path));
            let before = files();
            assert!(!before[1].is_empty());

            assert_eq!(state.start_scan(), Ok(()));
            let shown = problem(&state);
            let expected = message::open_failed(&Error::DamagedDatabase, has_backup);
            assert_eq!(shown, expected);
            assert_eq!(shown.steps.is_empty(), !has_backup);
            // 사본을 옮기라는 안내가 함께 보이지 않는다.
            assert_eq!(state.status().notice, None);
            assert_eq!(state.start_scan(), Err(message::NOT_READY));
            assert_eq!(state.remove_folder(1, 0), Err(message::NOT_READY));
            assert_eq!(files(), before);
            drop(state);
            assert_eq!(files(), before);
        }
    }

    /// 손상되었다고 확인되지 않은 DB 오류는 막되, DB를 옮기라고 하지 않는다.
    #[test]
    fn unknown_db_error_blocks_without_moving_the_db() {
        for break_and_run in [
            (|state: &AppState, _: &Path| state.start_scan().unwrap()) as fn(&AppState, &Path),
            |state, other| add(state, other).unwrap(),
            |state, _| state.remove_folder(1, 0).unwrap(),
        ] {
            let data = Data::new();
            let state = data.start();
            add(&state, &data.files("문서", &["a.txt"])).unwrap();
            let other = data.files("다른 폴더", &[]);
            data.open()
                .execute_batch("ALTER TABLE roots RENAME TO gone")
                .unwrap();
            break_and_run(&state, &other);
            let shown = problem(&state);
            assert!(shown.steps.is_empty(), "{shown:?}");
            let text = shown.body.concat();
            assert!(text.contains("옮기거나 지우지 마세요"), "{text}");
            assert!(!shown.title.contains("손상"), "{shown:?}");
        }
    }

    #[test]
    fn jobs_wait_for_the_backup() {
        let state = AppState::new();
        assert_eq!(state.start_scan(), Err(message::NOT_READY));
        state.run(|| {
            lock(&state.inner).phase = Phase::Ready;
            assert_eq!(state.start_scan(), Err(message::WORKING));
            assert_eq!(state.remove_folder(1, 0), Err(message::WORKING));
            assert_eq!(
                state.add_folder(|| panic!("선택 창이 열렸다")),
                Err(message::WORKING)
            );
            Ok(())
        });
        // `run`은 패닉도 잡으므로, 위에서 하나라도 어긋나면 막힌다.
        assert_eq!(state.status().phase, "ready");
    }

    /// 훑기는 태그와 메모를 지우지 않으므로, 답을 기다리는 백업의 비교를 바꾸지 않는다.
    #[test]
    fn scan_does_not_change_the_kept_backup() {
        for read_only in [false, true] {
            let data = Data::new();
            let state = data.start();
            let folder = data.files("문서", &["a.txt", "b.txt", "c.txt"]);
            add(&state, &folder).unwrap();
            let conn = data.open();
            for id in 1..=3 {
                set_memo(&conn, id, "", "메모").unwrap();
            }
            backup::replace(&conn, &data.copy()).unwrap();
            for id in 1..=2 {
                set_memo(&conn, id, "메모", "").unwrap();
            }
            drop((conn, state));

            set_read_only(&data.copy(), read_only);
            let before = data.start();
            let copy = bytes(&data.copy());
            data.files("문서", &["d.txt"]);
            before.start_scan().unwrap();
            let id = before.status().folders[0].id;
            before.remove_folder(id, 0).unwrap();
            add(&before, &folder).unwrap();
            assert_eq!(names(&before).len(), 4);
            let after = data.start();
            // Windows에서는 읽기 전용 파일이 있으면 임시 폴더를 지울 수 없다.
            set_read_only(&data.copy(), false);

            let (lost, total) = (2, 3);
            let expected = match read_only {
                false => Outcome::Kept { lost, total },
                true => Outcome::KeptUnmarked { lost, total },
            };
            assert_eq!(stored(&before), Some(expected));
            assert_eq!(stored(&after), Some(expected));
            assert_eq!(bytes(&data.copy()), copy);
        }
    }

    /// DB를 잃고 백업만 남은 뒤, 새 DB에 다른 폴더를 추가해 같은 번호가 다른 폴더와 파일에
    /// 붙은 상태. 잃은 DB의 내용과, 지금 `file_path`에 쓸 수 있는 번호를 함께 돌려준다.
    struct Lost {
        old: Data,
        data: Data,
        rows: Vec<(String, i64, String, bool)>,
        folders: Vec<String>,
    }

    impl Lost {
        fn new() -> Self {
            let old = Data::new();
            let state = old.start();
            add(&state, &old.files("문서", &["a.txt", "b.txt"])).unwrap();
            add(&state, &old.files("사진", &["c.jpg"])).unwrap();
            state
                .with_writer(|conn| {
                    set_memo(conn, 1, "", "첫 메모")?;
                    add_tag(conn, 1, "중요")?;
                    add_tag(conn, 1, "계약")?;
                    add_tag(conn, 3, "중요")?;
                    backup::replace(conn, &old.copy())
                })
                .unwrap();
            let (rows, folders) = (rows(&state), folder_paths(&state));
            assert_eq!(rows.iter().map(|row| row.1).sum::<i64>(), 3);

            let data = Data::new();
            fs::create_dir_all(data.folder()).unwrap();
            put(&data.copy(), &bytes(&old.copy()));
            Self {
                old,
                data,
                rows,
                folders,
            }
        }

        /// 다시 켜고, 훑은 결과에 알릴 곳이 있게 한다.
        fn start(&self) -> AppState {
            let state = self.data.start();
            assert_eq!(stored(&state), Some(Outcome::Kept { lost: 4, total: 4 }));
            let other = self.data.files("새 폴더", &["x.txt", "y.txt"]);
            add(&state, &other).unwrap();
            let gone = self.data.files("사라질 폴더", &[]);
            add(&state, &gone).unwrap();
            remove_folder_with_files(&gone);
            state.start_scan().unwrap();
            assert_eq!(state.scan_report().unseen.len(), 1);
            state
        }

        /// 다시 켜도 백업한 때의 내용이고 더 묻지 않는다.
        fn assert_restored(&self, state: AppState) {
            assert_eq!(rows(&state), self.rows);
            assert_eq!(folder_paths(&state), self.folders);
            assert_eq!(notice(&state), None);
            assert!(!state.status().can_choose);
            drop(state);
            let state = self.data.start();
            assert_eq!(notice(&state), None);
            assert_eq!((rows(&state), folder_paths(&state)), {
                (self.rows.clone(), self.folders.clone())
            });
            // 되살린 태그와 메모는 다시 훑어도 남는다.
            state.start_scan().unwrap();
            assert_eq!(rows(&state), self.rows);
            assert!(self.old.db().exists());
        }
    }

    /// 결정하는 창을 연 때의 지문. 창을 열 수 없으면 비어 있다.
    fn seen(state: &AppState) -> String {
        state.choice().map_or(String::new(), |choice| choice.stamp)
    }

    fn restore(state: &AppState) -> Result<(), &'static str> {
        state.restore_backup(&seen(state))
    }

    fn replace(state: &AppState) -> Result<(), &'static str> {
        state.replace_backup(&seen(state))
    }

    #[test]
    fn restore_brings_back_tags_memos_and_folders() {
        let lost = Lost::new();
        let state = lost.start();
        assert!(state.status().can_choose);
        let (before, report) = (state.status(), state.scan_report());

        assert_eq!(restore(&state), Ok(()));
        assert_eq!(told(&state), Some(message::restored()));
        let after = state.status();
        assert!(after.list_version > before.list_version);
        assert!(after.epoch > before.epoch);
        // 되살리기 전에 훑은 결과는 이제 없는 폴더의 것이다.
        assert!(after.report.version > report.version);
        assert_eq!((after.report.unseen, after.report.unsure), (None, None));
        assert!(state.scan_report().unseen.is_empty());
        lost.assert_restored(state);
    }

    /// 되살리면 같은 번호가 다른 파일에 붙는다. 전에 찾은 번호로는 열지 않는다.
    #[test]
    fn old_numbers_open_nothing_after_a_restore() {
        let lost = Lost::new();
        let state = lost.start();
        let find = |id: i64| {
            let files = state.search("", PAGE).unwrap().files;
            files.into_iter().find(|file| file.id == id).unwrap()
        };
        let old = find(1);
        assert!(state.file_path(1, old.epoch).unwrap().contains("새 폴더"));

        restore(&state).unwrap();
        let new = find(1);
        assert_ne!(new.name, old.name);
        let changed = Err(message::LIST_CHANGED.to_string());
        assert_eq!(state.file_path(1, old.epoch), changed);
        let path = state.file_path(1, new.epoch).unwrap();
        assert!(path.ends_with(&new.name), "{path}");

        // 폴더도 같은 번호가 다른 폴더에 붙었다.
        let before = folder_paths(&state);
        let (id, version) = (state.status().folders[0].id, state.status().list_version);
        assert_eq!(state.remove_folder(id, old.epoch), Ok(()));
        let changed = message::remove_failed(&Error::RootNotFound(id));
        assert_eq!(told(&state), Some(changed));
        assert_eq!(folder_paths(&state), before);
        assert_eq!(state.status().list_version, version);
        assert_eq!(state.remove_folder(id, new.epoch), Ok(()));
        assert_eq!(told(&state), Some(message::folder_removed()));
        assert_eq!(folder_paths(&state), before[1..]);
    }

    /// 확인 창에 보인 뒤에 어느 쪽이든 바뀌었으면 아무것도 하지 않고 다시 묻게 한다. 수가
    /// 같아도 알아챈다.
    #[test]
    fn outdated_choice_changes_nothing() {
        for call in [AppState::restore_backup, AppState::replace_backup] {
            for in_copy in [false, true] {
                let lost = Lost::new();
                let state = lost.start();
                let old = seen(&state);
                let before = state.choice().unwrap();
                let (conn, sql) = match in_copy {
                    false => (lost.data.open(), "UPDATE files SET path = path || '2'"),
                    true => {
                        let copy = Connection::open(lost.data.copy()).unwrap();
                        // 답을 기다린다는 표시가 없어도 그 자리에서 다시 남기지 않는다.
                        let sql = "UPDATE files SET memo = '고친 메모' WHERE memo <> '';
                                   DROP TABLE kept;";
                        (copy, sql)
                    }
                };
                conn.execute_batch(sql).unwrap();
                conn.close().unwrap();
                let (list, status) = (rows(&state), state.status());
                let copy = bytes(&lost.data.copy());

                assert_eq!(call(&state, &old), Ok(()));
                assert_eq!(told(&state), Some(message::choice_changed()));
                assert_eq!(rows(&state), list);
                assert!(bytes(&lost.data.copy()) == copy);
                let now = state.status();
                assert!(now.can_choose);
                assert_eq!(
                    (now.epoch, now.list_version),
                    (status.epoch, status.list_version)
                );
                // 보이는 수는 그대로여도 지문이 다르다.
                let mut again = state.choice().unwrap();
                let new = std::mem::replace(&mut again.stamp, old);
                assert_eq!(again, before);
                assert_eq!(call(&state, &new), Ok(()));
                assert!(!told(&state).unwrap().failed);
                assert!(!state.status().can_choose);
            }
        }
    }

    /// 되살린 뒤에 폴더 목록을 읽지 못하면 옛 폴더를 보이지 않는다. 보이면 옛 번호로 다른
    /// 폴더를 뺄 수 있다.
    #[test]
    fn unreadable_folders_are_not_shown_after_a_restore() {
        let lost = Lost::new();
        let state = lost.start();
        assert!(!state.status().folders.is_empty());
        // 다른 프로그램이 잠근 DB. 읽을 때 손상이 아닌 오류가 난다.
        let path = lost.data.0.path().join("잠긴.db");
        let owner = Connection::open(&path).unwrap();
        owner
            .execute_batch("CREATE TABLE t (a); BEGIN EXCLUSIVE")
            .unwrap();
        let locked = Connection::open(&path).unwrap();
        locked.busy_timeout(Duration::ZERO).unwrap();

        let stamp = seen(&state);
        let reader = lock(&state.reader).replace(locked);
        state.restore_backup(&stamp).unwrap();
        let shown = told(&state).unwrap();
        assert!(shown.text.contains("목록은 바꿨지만"), "{shown:?}");
        assert!(state.status().folders.is_empty());
        // 되살리는 일은 끝났다.
        *lock(&state.reader) = reader;
        assert_eq!(rows(&state), lost.rows);
    }

    /// 사용자가 스스로 지워서 멈춘 백업을 지금 상태로 바꾼다.
    #[test]
    fn replace_makes_the_current_list_the_backup() {
        let data = Data::with_backup();
        let conn = data.open();
        for id in 1..=3 {
            set_memo(&conn, id, "메모", "").unwrap();
        }
        conn.close().unwrap();
        let state = data.start();
        assert_eq!(stored(&state), Some(Outcome::Kept { lost: 3, total: 4 }));
        let (before, status) = (rows(&state), state.status());

        assert_eq!(replace(&state), Ok(()));
        assert_eq!(told(&state), Some(message::replaced()));
        assert_eq!(notice(&state), None);
        assert!(!state.status().can_choose);
        assert_eq!(rows(&state), before);
        assert_eq!(backup::restorable(&data.copy()).unwrap(), 1);
        // 목록은 바뀌지 않아 찾은 번호도 그대로 쓴다.
        assert_eq!(state.status().epoch, status.epoch);
        drop(state);
        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(rows(&state), before);
    }

    /// 지금 있는 태그와 메모를 지우면서 되살리지 않는다.
    #[test]
    fn restore_is_refused_when_the_list_has_annotations() {
        let lost = Lost::new();
        let state = lost.start();
        state
            .with_writer(|conn| set_memo(conn, 1, "", "새 메모"))
            .unwrap();
        let (before, copy) = (rows(&state), bytes(&lost.data.copy()));

        let choice = serde_json::to_value(state.choice().unwrap()).unwrap();
        assert!(choice["restore"]["confirm"].is_null(), "{choice}");
        assert!(choice["replace"]["confirm"].is_array(), "{choice}");
        // 화면이 막지 못해도 바꾸지 않는다.
        assert_eq!(restore(&state), Ok(()));
        let expected = message::restore_failed(&Error::HasAnnotations);
        assert_eq!(told(&state), Some(expected));
        assert_eq!(rows(&state), before);
        assert!(bytes(&lost.data.copy()) == copy);
        assert!(state.status().can_choose);
    }

    /// [나중에]는 아무 명령도 부르지 않는다. 물어보기만 한 것으로는 아무것도 바뀌지 않는다.
    #[test]
    fn asking_and_leaving_it_changes_nothing() {
        let lost = Lost::new();
        let state = lost.start();
        let before = rows(&state);
        let copy = bytes(&lost.data.copy());
        let first = state.choice().unwrap();
        assert_eq!(state.choice().unwrap(), first);
        assert_eq!(rows(&state), before);
        drop(state);
        for _ in 0..2 {
            let state = lost.data.start();
            assert!(state.status().can_choose);
            assert_eq!(state.choice().unwrap(), first);
            assert!(bytes(&lost.data.copy()) == copy);
        }
    }

    /// 답을 기다린다고 사본에 적지 못했어도 다시 켜면 또 묻고, 그 뒤에 고를 수 있다.
    #[test]
    fn unmarked_backup_is_asked_again_and_can_be_restored() {
        let lost = Lost::new();
        let copy = lost.data.copy();
        let unmarked = Some(Outcome::KeptUnmarked { lost: 4, total: 4 });
        for _ in 0..2 {
            set_read_only(&copy, true);
            let state = lost.data.start();
            assert!(state.choice().is_ok());
            replace(&state).unwrap();
            let failed = told(&state).unwrap();
            // Windows에서는 읽기 전용 파일이 있으면 임시 폴더를 지울 수 없다.
            set_read_only(&copy, false);
            assert!(failed.failed, "{failed:?}");
            assert_eq!(stored(&state), unmarked);
            assert!(state.status().can_choose);
            assert_eq!(backup::restorable(&copy).unwrap(), 4);
        }
        set_read_only(&copy, true);
        let state = lost.data.start();
        assert_eq!(stored(&state), unmarked);
        restore(&state).unwrap();
        let result = told(&state);
        set_read_only(&copy, false);
        assert_eq!(result, Some(message::restored()));
        lost.assert_restored(state);
    }

    #[test]
    fn restore_is_refused_during_a_scan() {
        let lost = Lost::new();
        let state = Arc::new(lost.start());
        let copy = bytes(&lost.data.copy());
        in_the_middle_of_a_scan(&state, || {
            let refused = Err(message::WORKING);
            assert_eq!(in_time(&state, restore), refused);
            assert_eq!(in_time(&state, replace), refused);
            // 차이는 훑는 동안에도 볼 수 있다.
            assert!(in_time(&state, AppState::choice).is_ok());
        });
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(names(&state), ["x.txt", "y.txt"]);
        assert!(bytes(&lost.data.copy()) == copy);
        assert!(state.status().can_choose);
    }

    #[test]
    fn nothing_is_changed_without_a_kept_backup() {
        let data = Data::with_backup();
        let state = data.start();
        let conn = data.open();
        conn.execute("UPDATE files SET memo = ''", []).unwrap();
        let copy = bytes(&data.copy());
        for call in [restore, replace] {
            assert_eq!(call(&state), Ok(()));
            assert_eq!(told(&state), Some(message::nothing_to_choose()));
            assert!(bytes(&data.copy()) == copy);
        }
        assert_eq!(state.choice(), Err(message::nothing_to_choose().text));
        assert_eq!(AppState::new().restore_backup(""), Err(message::NOT_READY));
    }

    /// 바꾸는 동안 검색과 열기, 태그 고치기는 옛 목록과 새 목록을 섞어 보지 않게 기다린다.
    #[test]
    fn readers_wait_while_the_backup_is_settled() {
        let lost = Lost::new();
        let state = lost.start();
        for (job, progress) in [
            (Job::Restore, message::RESTORING),
            (Job::Replace, message::REPLACING),
        ] {
            let (stamp, mut waited) = (seen(&state), None);
            let change = |_: &mut Connection, _: &Path| {
                let status = state.status();
                assert!(status.busy && !status.can_cancel && status.count.is_none());
                assert_eq!(status.progress, progress);
                assert!(status.progress.contains("취소할 수 없습니다"));
                assert_eq!(state.start_scan(), Err(message::WORKING));
                waited = Some([&state.reader, &state.editor].iter().all(|conn| {
                    let locked = conn.try_lock();
                    matches!(locked, Err(TryLockError::WouldBlock))
                }));
                Ok(())
            };
            state.settle(job, &stamp, change).unwrap();
            assert_eq!(waited, Some(true));
            assert!(!told(&state).unwrap().failed);
        }
    }

    /// 실패하거나 패닉해도 DB와 사본은 그대로고, 다시 고를 수 있다.
    #[test]
    fn failed_or_panicked_change_keeps_both_sides() {
        let lost = Lost::new();
        let state = lost.start();
        let (before, copy) = (rows(&state), bytes(&lost.data.copy()));
        let folders = folder_paths(&state);
        for job in [Job::Restore, Job::Replace] {
            for panics in [false, true] {
                let change = |conn: &mut Connection, _: &Path| {
                    let tx = conn.transaction()?;
                    tx.execute("DELETE FROM files", [])?;
                    assert!(!panics, "테스트가 낸 패닉");
                    Err(Error::NoBackup)
                };
                assert_eq!(state.settle(job, &seen(&state), change), Ok(()));
                let shown = told(&state).unwrap();
                assert!(shown.failed, "{shown:?}");
                assert_eq!(shown == message::job_crashed(), panics, "{shown:?}");
                assert_eq!(rows(&state), before);
                assert_eq!(folder_paths(&state), folders);
                assert_eq!(state.scan_report().unseen.len(), 1);
                assert!(bytes(&lost.data.copy()) == copy);
                assert!(state.status().can_choose);
            }
        }
        // 되살렸는지 알 수 없는 실패면 옛 번호를 쓰지 않는다.
        assert_eq!(state.status().epoch, 2);
        restore(&state).unwrap();
        assert_eq!(told(&state), Some(message::restored()));
        lost.assert_restored(state);
    }

    /// 다른 프로그램이 사본을 쓰고 있으면 어느 쪽도 바꾸지 않는다.
    #[test]
    fn locked_copy_is_not_replaced() {
        let lost = Lost::new();
        let state = lost.start();
        let (before, copy) = (rows(&state), bytes(&lost.data.copy()));
        let other = Connection::open(lost.data.copy()).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(state.choice().is_ok());
        replace(&state).unwrap();
        let failed = told(&state).unwrap();
        assert!(failed.failed, "{failed:?}");
        assert!(failed.text.contains("다른 프로그램이"), "{failed:?}");
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        assert_eq!(rows(&state), before);
        assert!(bytes(&lost.data.copy()) == copy);
        assert!(state.status().can_choose);
        restore(&state).unwrap();
        lost.assert_restored(state);
    }

    /// 묻는 사이에 사본이 손상되면 고를 수 없고, 손상된 사본도 덮어쓰지 않는다.
    #[test]
    fn damaged_copy_is_neither_restored_nor_replaced() {
        for (call, failed) in [
            (
                restore as fn(&AppState) -> _,
                message::restore_failed as fn(&Error) -> Told,
            ),
            (replace, message::replace_failed),
        ] {
            let lost = Lost::new();
            let state = lost.start();
            let before = rows(&state);
            Data::damage_after_first_page(&lost.data.copy());
            let copy = bytes(&lost.data.copy());
            let refused = message::choice_failed(&Error::DamagedBackup).text;
            assert_eq!(state.choice(), Err(refused));

            assert_eq!(call(&state), Ok(()));
            assert_eq!(told(&state), Some(failed(&Error::DamagedBackup)));
            assert_eq!(rows(&state), before);
            assert!(bytes(&lost.data.copy()) == copy);
            // 이제 알림은 손상된 사본을 어떻게 할지 알려 준다.
            let expected = message::backup_failed(&Error::DamagedBackup);
            assert_eq!(notice(&state), Some(expected));
            assert!(!state.status().can_choose);
        }
    }

    /// 고르는 사이에 지금 DB가 손상된 것을 알면 막고, 사본을 덮어쓰지 않는다.
    #[test]
    fn damaged_db_does_not_replace_the_copy() {
        for call in [
            (|state: &AppState, seen| state.replace_backup(seen).map_err(String::from))
                as fn(&AppState, &str) -> Result<(), String>,
            |state, seen| state.restore_backup(seen).map_err(String::from),
            |state, _| state.choice().map(drop).or(Ok(())),
        ] {
            let lost = Lost::new();
            // 켜고 끄면 -wal이 DB에 합쳐진다.
            drop(lost.start());
            let state = lost.data.start();
            Data::damage_after_first_page(&lost.data.db());
            let before = (bytes(&lost.data.db()), bytes(&lost.data.copy()));
            assert_eq!(call(&state, ""), Ok(()));
            let expected = message::open_failed(&Error::DamagedDatabase, true);
            assert_eq!(problem(&state), expected);
            assert!(!state.status().can_choose && !state.status().busy);
            assert!(lock(&state.reader).is_none() && lock(&state.writer).is_none());
            drop(state);
            assert!((bytes(&lost.data.db()), bytes(&lost.data.copy())) == before);
        }
    }

    /// 지금 DB에 없는 파일을 가리키는 태그가 있으면 온전한 사본을 덮어쓰지 않고, 그 사본으로
    /// 돌아가는 순서를 안내한다.
    #[test]
    fn db_with_broken_links_does_not_replace_the_copy() {
        let data = Data::with_backup();
        for (path, sql) in [
            (data.copy(), "UPDATE backup SET day = '2000-01-01'"),
            (
                data.db(),
                "PRAGMA foreign_keys = OFF; INSERT INTO file_tags VALUES (1, 99)",
            ),
        ] {
            let conn = Connection::open(path).unwrap();
            conn.execute_batch(sql).unwrap();
            conn.close().unwrap();
        }
        let copy = bytes(&data.copy());
        let expected = message::open_failed(&Error::DamagedDatabase, true);
        assert!(!expected.steps.is_empty());
        assert_eq!(problem(&data.start()), expected);
        assert!(bytes(&data.copy()) == copy);
    }

    /// 멈춘 백업이 온전한데 지금 DB의 글자가 깨졌으면 DB를 옮기는 순서를 안내하고, 그대로
    /// 하면 되살아난다. 되살릴 백업이 없으면 옮기라고 하지 않는다.
    #[test]
    fn unreadable_text_leads_back_to_the_kept_copy() {
        for sql in [
            "UPDATE files SET memo = CAST(x'2fff41' AS TEXT) WHERE id = 1",
            "INSERT INTO tags VALUES (1, CAST(x'2fff41' AS TEXT), 'a')",
        ] {
            let mut lost = Lost::new();
            drop(lost.start());
            let conn = lost.data.open();
            conn.execute_batch(sql).unwrap();
            conn.close().unwrap();
            let state = lost.data.start();
            assert!(state.status().can_choose);
            let copy = bytes(&lost.data.copy());
            assert!(state.choice().is_err());
            let shown = problem(&state);
            assert_eq!(shown, message::open_failed(&Error::DamagedDatabase, true));
            assert!(!shown.steps.is_empty() && shown.open_folder);
            assert!(bytes(&lost.data.copy()) == copy);

            // 앱을 닫고 DB 파일을 모두 옮긴 뒤 다시 켠다. 막힌 앱은 프로세스가 끝나야 DB
            // 파일을 놓아 Windows에서는 여기서 옮길 수 없다. 백업만 남은 폴더로 대신한다.
            drop(state);
            let moved = Data::new();
            fs::create_dir_all(moved.folder()).unwrap();
            put(&moved.copy(), &copy);
            lost.data = moved;
            let state = lost.data.start();
            assert!(state.status().can_choose);
            assert_eq!(restore(&state), Ok(()));
            assert_eq!(told(&state), Some(message::restored()));
            lost.assert_restored(state);

            let data = Data::new();
            let state = data.start();
            add(&state, &data.files("문서", &["a.txt"])).unwrap();
            drop(state);
            let conn = data.open();
            conn.execute_batch(sql).unwrap();
            conn.close().unwrap();
            // 태그도 메모도 없는 백업이라 되살릴 것이 없다.
            let conn = Connection::open(data.copy()).unwrap();
            conn.execute("UPDATE backup SET day = '2000-01-01'", [])
                .unwrap();
            conn.close().unwrap();
            let shown = problem(&data.start());
            assert_eq!(shown, message::open_failed(&Error::DamagedDatabase, false));
            assert!(shown.steps.is_empty() && !shown.open_folder);
        }
    }

    /// 켠 뒤에 검색하거나 파일 정보를 읽다가 깨진 글자를 만나도 같은 순서를 안내한다.
    #[test]
    fn unreadable_text_found_while_running_leads_to_the_copy() {
        for column in ["path_key", "name", "memo"] {
            for has_memo in [true, false] {
                let data = Data::new();
                let state = data.start();
                add(&state, &data.files("문서", &["a.txt"])).unwrap();
                if has_memo {
                    back_up_with_memo(&data, &state);
                }
                let sql = format!("UPDATE files SET {column} = CAST(x'2fff41' AS TEXT)");
                data.open().execute_batch(&sql).unwrap();
                let found = state.search("없는 말", PAGE).and(state.search("", PAGE));
                assert_eq!(found, Err(message::NOT_READY.into()), "{column}");
                let expected = message::open_failed(&Error::DamagedDatabase, has_memo);
                assert_eq!(problem(&state), expected, "{column}");
            }
        }
    }

    fn tags(state: &AppState, id: i64, epoch: u64) -> Vec<String> {
        state.file_details(id, epoch).unwrap().tags
    }

    #[test]
    fn tags_survive_restart() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt", "b.txt"]);
        add(&state, &folder).unwrap();
        // 번호는 훑은 순서대로 붙어 어느 파일의 것인지 정해져 있지 않다.
        let id = |name| state.search(name, PAGE).unwrap().files[0].id;
        let (a, b) = (id("a.txt"), id("b.txt"));
        set_memo(&data.open(), a, "", "첫 줄\r\n둘째 줄").unwrap();
        assert_eq!(state.add_tag(a, 0, " 계약 "), Ok(message::SAVED));
        assert_eq!(state.add_tag(a, 0, "ABC"), Ok(message::SAVED));
        assert_eq!(state.add_tag(a, 0, "abc"), Ok(message::TAG_ALREADY));
        assert_eq!(state.add_tag(a, 0, "지울 것"), Ok(message::SAVED));
        assert_eq!(state.remove_tag(a, 0, "지울 것"), Ok(message::SAVED));
        let check = |state: &AppState| {
            let details = state.file_details(a, 0).unwrap();
            assert_eq!(details.tags, ["ABC", "계약"]);
            assert_eq!(details.memo, "첫 줄\r\n둘째 줄");
            assert_eq!(details.file, state.search("a.txt", PAGE).unwrap().files[0]);
            assert_eq!(tags(state, b, 0), [""; 0]);
        };
        check(&state);
        drop(state);
        check(&data.start());
        // 정리하는 폴더에는 아무것도 만들지 않는다.
        let left: Vec<_> = files_in(&folder).into_iter().map(|file| file.0).collect();
        assert_eq!(left, ["a.txt", "b.txt"]);
    }

    #[test]
    fn unusable_tags_are_refused() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        // 이 이모지는 UTF-16으로 두 자다. 앞뒤의 공백은 저장하지 않으므로 세지 않는다.
        for (name, fits) in [
            ("가".repeat(MAX_TAG), true),
            (format!(" {} ", "나".repeat(MAX_TAG)), true),
            ("가".repeat(MAX_TAG + 1), false),
            ("😀".repeat(MAX_TAG / 2) + "a", false),
        ] {
            let expected = match fits {
                true => Ok(message::SAVED),
                false => Err(message::TAG_TOO_LONG.into()),
            };
            assert_eq!(state.add_tag(1, 0, &name), expected, "{name}");
        }
        assert!(message::TAG_TOO_LONG.contains("100자"));
        for name in ["", " ", "a\nb"] {
            let expected = message::edit_failed(&Error::InvalidTagName).text;
            assert_eq!(state.add_tag(1, 0, name), Err(expected));
        }
        assert_eq!(tags(&state, 1, 0).len(), 2);
        let changed = Err(message::LIST_CHANGED.to_string());
        assert_eq!(state.add_tag(99, 0, "a").map(drop), changed);
        assert_eq!(state.file_details(99, 0).map(drop), changed);
    }

    /// 백업을 비교하지 못했거나 사용자가 답하기 전에는 화면이 막지 못해도 고치지 않는다.
    #[test]
    fn edits_are_refused_until_the_backup_is_known() {
        let kept = Outcome::Kept { lost: 3, total: 4 };
        let unmarked = Outcome::KeptUnmarked { lost: 3, total: 4 };
        let failed = message::backup_failed(&Error::DamagedBackup);
        for (backup, reason) in [
            (None, message::EDIT_CHECKING),
            (Some(Ok(kept)), message::EDIT_UNDECIDED),
            (Some(Ok(unmarked)), message::EDIT_UNDECIDED),
            (Some(Err(failed)), message::EDIT_NO_BACKUP),
        ] {
            let data = Data::with_backup();
            let state = data.start();
            assert_eq!(state.status().edit_blocked, None);
            state.add_tag(1, 0, "계약").unwrap();
            let can_retry = matches!(backup, Some(Err(_)));
            lock(&state.inner).backup = backup;
            let (before, copy) = (rows(&state), bytes(&data.copy()));

            let status = state.status();
            assert_eq!(status.edit_blocked, Some(reason));
            assert_eq!(status.can_retry, can_retry);
            assert_eq!(state.add_tag(1, 0, "중요"), Err(reason.into()));
            assert_eq!(state.remove_tag(1, 0, "계약"), Err(reason.into()));
            assert_eq!(state.save_memo(1, 0, "메모", "새"), Err(reason.into()));
            assert_eq!(rows(&state), before);
            assert!(bytes(&data.copy()) == copy);
            // 볼 수는 있다.
            assert_eq!(tags(&state, 1, 0), ["계약"]);
        }
        let not_ready = Err(message::NOT_READY.to_string());
        assert_eq!(AppState::new().add_tag(1, 0, "a").map(drop), not_ready);
    }

    #[test]
    fn retry_backup_opens_editing() {
        let data = Data::with_backup();
        Data::damage_after_first_page(&data.copy());
        let state = data.start();
        assert!(state.status().can_retry);
        assert_eq!(state.retry_backup(), Ok(()));
        assert_eq!(told(&state), Some(message::still_no_backup()));
        assert!(state.add_tag(1, 0, "계약").is_err());

        // 안내한 대로 손상된 사본을 옮기면 앱을 다시 켜지 않아도 풀린다.
        fs::create_dir_all(data.0.path().join("옮긴 곳")).unwrap();
        move_file(&data.copy(), &data.0.path().join("옮긴 곳/meta-backup.db"));
        assert_eq!(state.retry_backup(), Ok(()));
        assert_eq!((told(&state), notice(&state)), (None, None));
        assert!(!state.status().can_retry);
        assert_eq!(backup::restorable(&data.copy()).unwrap(), 4);
        assert_eq!(state.add_tag(1, 0, "계약"), Ok(message::SAVED));
    }

    #[allow(clippy::disallowed_methods)]
    fn move_file(from: &Path, to: &Path) {
        std::fs::rename(from, to).unwrap();
    }

    /// 되살리면 같은 번호가 다른 파일에 붙는다. 전에 받은 번호로는 읽지도 고치지도 않는다.
    #[test]
    fn old_epoch_is_refused_after_restore() {
        let lost = Lost::new();
        let state = lost.start();
        let old = state.status().epoch;
        restore(&state).unwrap();
        let before = rows(&state);
        let changed = Err(message::LIST_CHANGED.to_string());
        assert_eq!(state.add_tag(1, old, "새 태그").map(drop), changed);
        assert_eq!(state.remove_tag(1, old, "계약").map(drop), changed);
        assert_eq!(state.file_details(1, old).map(drop), changed);
        assert_eq!(rows(&state), before);
        // 두 메모가 우연히 같아도 다른 파일의 것이다.
        let memo = state.file_details(1, state.status().epoch).unwrap().memo;
        assert_eq!(state.save_memo(1, old, &memo, "새").map(drop), changed);
        assert_eq!(rows(&state), before);
        let new = state.status().epoch;
        assert_eq!(state.add_tag(1, new, "새 태그"), Ok(message::SAVED));
        assert_eq!(tags(&state, 1, new), ["계약", "새 태그", "중요"]);
    }

    /// 창을 닫기 전에 물을지는 화면이 마지막으로 알린 값으로 정한다.
    #[test]
    fn unsaved_text_is_remembered_until_told_otherwise() {
        let state = AppState::new();
        assert!(!state.has_unsaved());
        state.set_unsaved(true);
        assert!(state.has_unsaved());
        state.set_unsaved(false);
        assert!(!state.has_unsaved());
    }

    #[test]
    fn memo_is_saved_as_written() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt", "b.txt"])).unwrap();
        let id = |name| state.search(name, PAGE).unwrap().files[0].id;
        let (a, b) = (id("a.txt"), id("b.txt"));
        let written = "  첫 줄\n\n둘째 줄 \t\n";
        assert_eq!(state.save_memo(a, 0, "", written), Ok(message::SAVED));
        let memo = |state: &AppState, id| state.file_details(id, 0).unwrap().memo;
        assert_eq!(memo(&state, a), written);
        assert_eq!(memo(&state, b), "");
        assert_eq!(found_names(&state, "둘째"), ["a.txt"]);

        // 화면이 읽은 뒤에 바뀐 메모는 덮어쓰지 않는다. 이미 같은 글이면 저장된 것이다.
        let changed = Err(message::edit_failed(&Error::MemoChanged).text);
        assert_eq!(state.save_memo(a, 0, "", "다른 글"), changed);
        assert_eq!(memo(&state, a), written);
        assert_eq!(state.save_memo(a, 0, "", written), Ok(message::SAVED));
        drop(state);
        let state = data.start();
        assert_eq!(memo(&state, a), written);
        assert_eq!(state.save_memo(a, 0, written, ""), Ok(message::SAVED));
        assert_eq!(memo(&state, a), "");
    }

    #[test]
    fn long_memo_is_refused_and_not_cut() {
        let data = Data::with_backup();
        let state = data.start();
        // 이 이모지는 UTF-16으로 두 자다. 앞뒤의 빈칸도 저장하므로 함께 센다.
        for (text, length) in [
            ("가".repeat(MAX_MEMO) + " ", MAX_MEMO + 1),
            ("😀".repeat(MAX_MEMO / 2) + "a", MAX_MEMO + 1),
        ] {
            let refused = state.save_memo(1, 0, "메모", &text);
            assert_eq!(refused, Err(message::memo_too_long(length)));
            assert_eq!(rows(&state)[0].2, "메모");
        }
        let longest = "가".repeat(MAX_MEMO);
        assert_eq!(state.save_memo(1, 0, "메모", &longest), Ok(message::SAVED));
        assert_eq!(rows(&state)[0].2, longest);
        let text = message::memo_too_long(MAX_MEMO + 1);
        assert!(text.contains("10,000자까지") && text.contains("10,001자"));
    }

    #[test]
    fn picked_tags_narrow_the_search() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt", "b.txt", "c.txt"]);
        add(&state, &folder).unwrap();
        assert_eq!(state.tags(), Ok(vec![]));
        let id = |name| state.search(name, PAGE).unwrap().files[0].id;
        let (a, b) = (id("a.txt"), id("b.txt"));
        for (id, tag) in [(a, "계약"), (b, "계약"), (b, "Work")] {
            state.add_tag(id, 0, tag).unwrap();
        }
        let tags = serde_json::to_value(state.tags().unwrap()).unwrap();
        assert_eq!(
            tags,
            serde_json::json!([
                { "name": "Work", "files": "1" },
                { "name": "계약", "files": "2" },
            ])
        );

        let find = |query: &str, tags: &[&str]| {
            let tags: Vec<_> = tags.iter().map(ToString::to_string).collect();
            let found = state.find(query, &tags, PAGE).unwrap();
            let names: Vec<_> = found.files.into_iter().map(|file| file.name).collect();
            (names, found.summary)
        };
        assert_eq!(find("", &["계약"]).0, ["a.txt", "b.txt"]);
        assert_eq!(find("", &["계약", "Work"]).0, ["b.txt"]);
        assert_eq!(find("a.txt", &["계약"]).0, ["a.txt"]);
        let none = (vec![], message::none_tagged("a.txt"));
        assert_eq!(find("a.txt", &["Work"]), none);
        assert_eq!(find("", &["없는 태그"]), (vec![], message::none_tagged("")));

        // 뺀 폴더의 태그는 고를 수 없다.
        state.remove_folder(1, 0).unwrap();
        assert_eq!(state.tags(), Ok(vec![]));
    }

    /// 연결을 기다리는 사이에 되살렸거나 막혔으면 고치지 않는다.
    #[test]
    fn waiting_edit_is_checked_again() {
        for (change, refused) in [
            (
                (|inner| inner.epoch += 1) as fn(&mut Inner),
                message::LIST_CHANGED,
            ),
            (
                |inner| inner.phase = Phase::Blocked(message::crashed()),
                message::NOT_READY,
            ),
        ] {
            let data = Data::with_backup();
            let state = data.start();
            thread::scope(|scope| {
                let editor = lock(&state.editor);
                let edit = scope.spawn(|| state.add_tag(1, 0, "계약"));
                // 늦게 시작해도 결과는 같다. 기다리는 도중에 바뀌는 경우를 보려고 잠시 둔다.
                thread::sleep(Duration::from_millis(100));
                change(&mut lock(&state.inner));
                drop(editor);
                assert_eq!(edit.join().unwrap(), Err(refused.into()));
            });
            assert_eq!(rows(&state)[0].1, 0);
        }
    }

    #[test]
    fn edit_works_in_the_middle_of_a_scan() {
        let data = Data::new();
        let state = Arc::new(data.start());
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        data.files("문서", &["b.txt"]);
        in_the_middle_of_a_scan(&state, || {
            // 날이 바뀌어 백업할 때여도 훑기를 기다리지 않고, 다음에 고칠 때로 미룬다.
            lock(&state.inner).backup_day = None;
            let added = in_time(&state, |s| s.add_tag(1, 0, "계약"));
            assert_eq!(added, Ok(message::SAVED));
            assert_eq!(in_time(&state, |s| tags(s, 1, 0)), ["계약"]);
            assert_eq!(lock(&state.inner).backup_day, None);
        });
        assert_eq!(told(&state), Some(message::scan_done(false)));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
        assert_eq!(tags(&state, 1, 0), ["계약"]);
    }

    /// 잠김과 디스크 오류는 알리기만 한다. 앱을 계속 쓸 수 있어 다시 저장할 수 있다.
    #[test]
    fn failed_save_is_told_and_changes_nothing() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        lock(&state.editor)
            .as_ref()
            .unwrap()
            .busy_timeout(Duration::ZERO)
            .unwrap();
        let other = data.open();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let busy = state.add_tag(1, 0, "계약").unwrap_err();
        assert!(busy.contains("저장하지 못했습니다"), "{busy}");
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(tags(&state, 1, 0), [""; 0]);

        let disk_error = || Error::Sqlite(io::Error::other("").into());
        let failed = state.edit(0, |_| Err::<(), _>(disk_error()));
        assert_eq!(failed, Err(message::edit_failed(&disk_error()).text));
        assert_eq!(state.status().phase, "ready");
        assert_eq!(state.add_tag(1, 0, "계약"), Ok(message::SAVED));
    }

    /// 며칠 켜 두어도 그날 처음 고친 뒤에 백업한다.
    #[test]
    fn first_save_of_a_new_day_is_backed_up() {
        let data = Data::new();
        let state = data.start();
        add(&state, &data.files("문서", &["a.txt"])).unwrap();
        let restorable = || backup::restorable(&data.copy()).unwrap();
        state.add_tag(1, 0, "계약").unwrap();
        // 오늘 백업한 뒤에 고친 것은 다음 백업에 들어간다.
        assert_eq!(restorable(), 0);

        let copy = Connection::open(data.copy()).unwrap();
        copy.execute("UPDATE backup SET day = '2000-01-01'", [])
            .unwrap();
        copy.close().unwrap();
        lock(&state.inner).backup_day = Some("2000-01-01".into());
        // 저장하지 못했으면 백업하지 않는다.
        assert!(state.add_tag(1, 0, "").is_err());
        assert_eq!(restorable(), 0);
        assert_eq!(state.add_tag(1, 0, "중요"), Ok(message::SAVED));
        assert_eq!(restorable(), 2);
        assert_ne!(lock(&state.inner).backup_day.as_deref(), Some("2000-01-01"));
        assert_eq!(notice(&state), None);
        state.add_tag(1, 0, "셋째").unwrap();
        assert_eq!(restorable(), 2);
    }

    /// 원본이 모두 제자리에 있는 것으로 본다.
    fn contents(state: &AppState, id: i64) -> TidyContents {
        let epoch = state.status().epoch;
        state.tidy_contents(id, epoch, |_| Ok(false)).unwrap()
    }

    fn folder_names(state: &AppState) -> Vec<String> {
        let folders = state.tidy_folders().unwrap().folders;
        folders.into_iter().map(|folder| folder.name).collect()
    }

    fn note(title: &str, body: &str) -> NoteText {
        NoteText {
            title: title.into(),
            body: body.into(),
        }
    }

    /// 창에 놓은 것처럼 경로를 보관하고 번호를 돌려준다. `state`마다 처음 부르면 1이다.
    fn drop_files(state: &AppState, paths: &[PathBuf]) -> u64 {
        let ticket = Arc::new(AtomicU64::new(0));
        let seen = ticket.clone();
        state.drops.watch(Channel::new(move |body| {
            let InvokeResponseBody::Json(text) = body else {
                panic!("JSON이 아니다");
            };
            let told: serde_json::Value = serde_json::from_str(&text).unwrap();
            seen.store(told["ticket"].as_u64().unwrap(), Relaxed);
            Ok(())
        }));
        let at = Spot::new((1.0, 1.0), (2, 2), 1.0, false).unwrap();
        state.drops.drop(at, paths.to_vec());
        ticket.load(Relaxed)
    }

    /// 같은 드라이브에서 옮기며 이름까지 바꾼 파일은 파일 ID로 알아보고 묻지 않는다.
    #[cfg(windows)]
    #[test]
    fn file_moved_on_the_same_drive_is_followed_without_asking() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt", "b.txt"]);
        add(&state, &folder).unwrap();
        let id = state.search("a.txt", 9).unwrap().files[0].id;
        state.add_tag(id, 0, "계약").unwrap();
        let moved = data.files("문서/안", &[]).join("새 이름.txt");
        move_file(&folder.join("a.txt"), &moved);
        put(&moved, b"changed");
        state.start_scan().unwrap();
        let details = state.file_details(id, 0).unwrap();
        assert_eq!(details.file.name, "새 이름.txt");
        assert!(details.file.folder.ends_with("안") && details.file.missing.is_none());
        assert_eq!(details.tags, ["계약"]);
        let gone = |_: &Path| Err(io::ErrorKind::NotFound.into());
        assert_eq!(state.moved_files(0, gone).unwrap().summary, None);
    }

    /// 붙인 이름은 앱에만 있고 원본의 이름은 그대로다. 비우면 원래 이름으로 돌아간다.
    #[test]
    fn labeled_file_keeps_its_name_on_disk() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt"]);
        add(&state, &folder).unwrap();
        let id = state.search("a.txt", 9).unwrap().files[0].id;
        assert_eq!(state.label_file(id, 0, " 계약서 "), Ok(message::LABELED));
        state.start_scan().unwrap();
        let file = state.file_details(id, 0).unwrap().file;
        assert_eq!(
            (file.name.as_str(), file.label.as_deref()),
            ("a.txt", Some("계약서"))
        );
        assert!(folder.join("a.txt").exists());
        assert_eq!(state.search("계약서", 9).unwrap().files[0].id, id);
        let long = "가".repeat(MAX_NAME + 1);
        assert_eq!(
            state.label_file(id, 0, &long),
            Err(message::NAME_TOO_LONG.into())
        );
        assert_eq!(
            state.label_file(id, 1, "x"),
            Err(message::LIST_CHANGED.into())
        );
        assert_eq!(state.label_file(id, 0, " "), Ok(message::LABEL_REMOVED));
        assert_eq!(state.file_details(id, 0).unwrap().file.label, None);
    }

    /// 옛 PC에서 저장한 파일을 새 PC에서 불러오고, 다른 위치에 있는 원본과 다시 잇는다.
    #[test]
    fn backup_file_moves_everything_to_another_pc() {
        let (old, usb) = (Data::new(), tempfile::tempdir().unwrap());
        let state = old.start();
        let folder = old.files("문서", &["a.txt"]);
        add(&state, &folder).unwrap();
        let id = state.search("a.txt", 9).unwrap().files[0].id;
        state.add_tag(id, 0, "계약").unwrap();
        state.save_backup_file(|| Ok(None)).unwrap();
        assert_eq!(told(&state), None);
        state
            .save_backup_file(|| Ok(Some(usb.path().into())))
            .unwrap();
        assert!(!told(&state).unwrap().failed);
        let file = fs::read_dir(usb.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();

        let new = Data::new();
        let state = new.start();
        let here = new.files("새 문서", &["b.txt"]);
        add(&state, &here).unwrap();
        let other = state.search("b.txt", 9).unwrap().files[0].id;
        state.save_memo(other, 0, "", "새 PC의 메모").unwrap();
        // 고르기만 해서는 바뀌지 않고, 고르지 않으면 묻지 않는다.
        assert_eq!(state.pick_backup_file(|| Ok(None)), Ok(None));
        let pick = || {
            state
                .pick_backup_file(|| Ok(Some(file.clone())))
                .unwrap()
                .unwrap()
        };
        let choice = pick();
        assert_eq!(state.search("새 PC", 9).unwrap().files.len(), 1);
        state.load_backup_file("다른 지문").unwrap();
        assert_eq!(told(&state), Some(message::file_changed()));
        assert_eq!(state.status().epoch, 0);
        // 고른 뒤에 없어진 파일이면 바뀐 것이 없으므로 쓰던 글을 저장할 수 있다.
        let gone = usb.path().join("gone.db");
        let stamp = pick().stamp;
        move_file(&file, &gone);
        state.load_backup_file(&stamp).unwrap();
        assert!(told(&state).unwrap().failed);
        assert_eq!(state.status().epoch, 0);
        move_file(&gone, &file);
        // 한 번 거절한 파일은 다시 골라야 한다.
        state.load_backup_file(&choice.stamp).unwrap();
        assert_eq!(told(&state), Some(message::file_changed()));

        state.load_backup_file(&pick().stamp).unwrap();
        assert_eq!(told(&state), Some(message::file_loaded()));
        assert_eq!(state.status().epoch, 1);
        assert_eq!(notice(&state), None);
        assert_eq!(state.status().edit_blocked, None);
        assert_eq!(folder_paths(&state), [folder.to_string_lossy()]);
        assert!(state.search("새 PC", 9).unwrap().files.is_empty());
        assert_eq!(
            state.save_memo(other, 0, "", "x"),
            Err(message::LIST_CHANGED.into())
        );

        // 다른 위치의 원본은 옛 폴더의 등록을 해제하고 새 폴더를 추가하면 이을 수 있다.
        let moved = new.files("옮긴 문서", &["a.txt"]);
        let root = state.status().folders[0].id;
        state.remove_folder(root, 1).unwrap();
        add(&state, &moved).unwrap();
        assert_eq!(
            state
                .moved_files(1, |_| Err(io::ErrorKind::NotFound.into()))
                .unwrap()
                .files
                .len(),
            1
        );
        drop(state);
        // 다시 켜도 잃은 것으로 보지 않는다.
        let state = new.start();
        assert_eq!(notice(&state), None);
        // 바꾸기 전의 것으로도 되돌아갈 수 있다.
        let before = new.db().with_file_name("meta-before-import.db");
        let choice = state
            .pick_backup_file(|| Ok(Some(before)))
            .unwrap()
            .unwrap();
        state.load_backup_file(&choice.stamp).unwrap();
        assert_eq!(state.search("새 PC", 9).unwrap().files.len(), 1);
    }

    /// 백업이 멈춰 있으면 사본에만 남은 것이 있으므로 불러오지 않는다.
    #[test]
    fn backup_file_is_not_loaded_while_the_backup_waits() {
        let lost = Lost::new();
        let state = lost.start();
        let asked = std::cell::Cell::new(false);
        let answer = state.pick_backup_file(|| {
            asked.set(true);
            Ok(None)
        });
        assert_eq!((answer, asked.get()), (Ok(None), false));
        assert_eq!(told(&state).unwrap().text, message::EDIT_UNDECIDED);
        state.load_backup_file("").unwrap();
        assert_eq!(told(&state).unwrap().text, message::EDIT_UNDECIDED);
        // 불러올 수 없는 파일은 이유를 알린다. 지금 DB의 문제로 보지 않는다.
        restore(&state).unwrap();
        for file in [lost.data.db(), lost.data.db().with_file_name("없음.db")] {
            assert_eq!(state.pick_backup_file(|| Ok(Some(file))), Ok(None));
            assert!(told(&state).unwrap().failed);
            assert_eq!(state.status().phase, "ready");
        }
    }

    /// 옮긴 파일을 알리기만 하고, 고른 것만 잇는다. 이은 뒤에는 화면이 다시 읽는다.
    #[test]
    fn moved_files_are_linked_only_when_chosen() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["a.txt", "b.txt"]);
        add(&state, &folder).unwrap();
        let none = |_: &Path| Err(io::ErrorKind::NotFound.into());
        let quiet = MovedFiles {
            summary: None,
            files: vec![],
            sure: vec![],
        };
        assert_eq!(state.moved_files(0, none).unwrap(), quiet);
        let id = state.search("a.txt", 9).unwrap().files[0].id;
        state.add_tag(id, 0, "계약").unwrap();
        // 다른 드라이브로 옮긴 것처럼 파일 ID가 다른 파일이 새 자리에 있다.
        data.files("문서/안", &["a.txt"]);
        move_file(&folder.join("a.txt"), &data.0.path().join("밖.txt"));
        state.start_scan().unwrap();

        let moved = state.moved_files(0, none).unwrap();
        assert!(moved.summary.as_ref().unwrap().contains("1개"));
        let new = moved.files[0].candidates[0].file.id;
        assert_eq!(moved.sure, [(id, new)]);
        assert!(!moved.files[0].candidates[0].merges);
        // 묻기만 했으므로 아직 옛 위치의 파일이다.
        let folder_of = |id| state.file_details(id, 0).unwrap().file.folder;
        assert!(!folder_of(id).ends_with("안"));
        assert_eq!(
            state.link_files(&[(id, new)], false, 1),
            Err(message::LIST_CHANGED.into())
        );

        let before = state.status().list_version;
        let told = state.link_files(&[(id, new)], false, 0).unwrap();
        assert!(told.contains("1개"), "{told}");
        assert!(state.status().list_version > before);
        assert!(folder_of(id).ends_with("안"));
        assert_eq!(state.file_details(id, 0).unwrap().tags, ["계약"]);
        assert_eq!(state.moved_files(0, none).unwrap(), quiet);
        // 이미 이은 짝이다.
        assert_eq!(
            state.link_files(&[(id, new)], false, 0),
            Err(message::LIST_CHANGED.into())
        );
    }

    /// 등록을 해제한 폴더의 파일은 원본이 제자리에 있으면 묻지 않고, 아니라고 답하면 잊지 않는다.
    #[test]
    fn present_originals_and_refused_files_are_not_asked() {
        let data = Data::new();
        let state = data.start();
        let (old, new) = (data.files("옛", &["a.txt"]), data.files("새", &["a.txt"]));
        add(&state, &old).unwrap();
        let id = state.search("a.txt", 9).unwrap().files[0].id;
        state.add_tag(id, 0, "계약").unwrap();
        add(&state, &new).unwrap();
        state
            .remove_folder(state.status().folders[0].id, 0)
            .unwrap();
        for present in [(|_| Ok(false)) as fn(&Path) -> _, |_| {
            Err(io::ErrorKind::PermissionDenied.into())
        }] {
            assert_eq!(state.moved_files(0, present).unwrap().files.len(), 0);
        }
        let gone = |_: &Path| Err(io::ErrorKind::NotFound.into());
        let moved = state.moved_files(0, gone).unwrap();
        let other = moved.files[0].candidates[0].file.id;
        assert_eq!(state.refuse_files(id, &[other], 0), Ok(message::NOT_SAME));
        assert_eq!(state.moved_files(0, gone).unwrap().summary, None);
    }

    /// 추가한 폴더를 번호와 단계만으로 둘러보고, 많으면 다 보이지 않았다고 알린다.
    #[test]
    fn computer_folders_are_browsed_without_paths() {
        let data = Data::new();
        let state = data.start();
        let folder = data.files("문서", &["b.txt", "a.txt"]);
        data.files("문서/안", &["c.txt"]);
        add(&state, &folder).unwrap();
        let root = state.status().folders[0].id;

        let top = state.computer_contents(root, None, 0, 0).unwrap();
        let names: Vec<_> = top.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
        assert_eq!(top.folders[0].name, "안");
        assert_eq!(top.capped, None);
        let inside = Some(top.folders[0].file);
        let inner = state.computer_contents(root, inside, 1, 0).unwrap();
        assert_eq!(inner.files[0].name, "c.txt");
        // 옛 번호로는 보이지 않는다.
        let old = state.computer_contents(root, inside, 1, 1);
        assert_eq!(old, Err(message::LIST_CHANGED.into()));

        let names: Vec<_> = (0..MAX_FILES).map(|i| format!("{i}.txt")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        data.files("문서", &names);
        state.start_scan().unwrap();
        let many = state.computer_contents(root, None, 0, 0).unwrap();
        assert_eq!(many.files.len(), MAX_FILES);
        assert_eq!(many.capped, Some(message::FOLDER_CAPPED));

        state.remove_folder(root, 0).unwrap();
        let gone = state.computer_contents(root, None, 0, 0);
        assert_eq!(gone, Err(message::NOT_REGISTERED.into()));
    }

    /// 놓은 파일을 넣고, 새로 넣은 수를 사실대로 알린다. 원본은 그대로 있다.
    #[test]
    fn dropped_files_are_linked_and_counted() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt", "b.txt", "c.txt"]);
        let path = |name: &str| files.join(name);
        let top = state.create_tidy_folder(None, 0, "A").unwrap();
        let inner = state.create_tidy_folder(Some(top), 0, "안쪽").unwrap();
        // 하위 폴더에 든 파일은 이 폴더에 든 것이 아니다.
        link(&data, inner, &path("a.txt"));

        let ticket = drop_files(&state, &[path("a.txt"), path("b.txt")]);
        let told = state.link_dropped(ticket, top, 0);
        assert_eq!(told, Ok(message::linked(2, 2)));
        let ticket = drop_files(&state, &[path("a.txt"), path("b.txt"), path("c.txt")]);
        let told = state.link_dropped(ticket, top, 0);
        assert_eq!(told, Ok(message::linked(1, 3)));
        let ticket = drop_files(&state, &[path("c.txt")]);
        let told = state.link_dropped(ticket, top, 0);
        assert_eq!(told, Ok(message::linked(0, 1)));

        let names: Vec<_> = contents(&state, top)
            .files
            .into_iter()
            .map(|file| file.name)
            .collect();
        assert_eq!(names, ["a.txt", "b.txt", "c.txt"]);
        assert_eq!(files_in(&files).len(), 3);
        // 쓴 번호로는 다시 넣지 않는다.
        state.unlink_file(top, 1, 0).unwrap();
        let again = state.link_dropped(ticket, top, 0);
        assert_eq!(again, Err(message::DROP_GONE.into()));
        assert_eq!(contents(&state, top).files.len(), 2);
    }

    /// 하나라도 넣을 수 없으면 아무것도 넣지 않고 그렇게 알린다.
    #[test]
    fn drop_with_something_unusable_links_nothing() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt"]);
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        let good = files.join("a.txt");
        let not_found = Error::Io(io::ErrorKind::NotFound.into());
        for (paths, reason) in [
            (vec![good.clone(), files.clone()], Error::NotAFile),
            (vec![good.clone(), files.join("없음.txt")], not_found),
            (vec![], Error::NotAFile),
        ] {
            let ticket = drop_files(&state, &paths);
            let refused = state.link_dropped(ticket, folder, 0);
            assert_eq!(refused, Err(message::edit_failed(&reason).text));
            assert!(refused.unwrap_err().contains("아무것도 넣지 않았습니다"));
            assert_eq!(contents(&state, folder).files, []);
            // 거부한 뒤에도 번호는 다시 쓸 수 없다.
            let again = state.link_dropped(ticket, folder, 0);
            assert_eq!(again, Err(message::DROP_GONE.into()));
        }
    }

    /// 되살리면 같은 번호가 다른 폴더에 붙으므로 놓아 둔 경로도 버린다.
    #[test]
    fn restore_forgets_the_dropped_files() {
        let lost = Lost::new();
        let state = lost.start();
        let ticket = drop_files(&state, &[PathBuf::from("a")]);
        restore(&state).unwrap();
        assert_eq!(state.drops.take(ticket), None);
    }

    /// 파일을 정리용 폴더에 넣는다.
    fn link(data: &Data, folder: i64, path: &Path) {
        organize::add_files(&mut data.open(), folder, &[path.to_path_buf()]).unwrap();
    }

    /// 원본 폴더를 등록하지 않아도 폴더와 노트를 만들고, 다시 켜도 남는다.
    #[test]
    fn tidy_folders_and_notes_work_without_a_registered_folder() {
        let data = Data::new();
        let state = data.start();
        assert_eq!(state.tidy_folders().unwrap().folders, []);
        let top = state.create_tidy_folder(None, 0, " A 프로젝트 ").unwrap();
        let inner = state.create_tidy_folder(Some(top), 0, "회의자료").unwrap();
        let id = state.create_note(top, 0, " 진행 메모 ").unwrap();
        assert_eq!(state.read_note(id, 0), Ok(note("진행 메모", "")));
        assert_eq!(
            state.rename_tidy_folder(inner, 0, "회의"),
            Ok(message::RENAMED)
        );
        assert!(state.status().folders.is_empty());
        drop(state);

        // 화면이 읽는 이름이 바뀌면 app.js도 함께 고쳐야 한다.
        let state = data.start();
        let json = serde_json::to_value(state.tidy_folders().unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "epoch": 0,
                "folders": [
                    { "id": top, "parentId": null, "name": "A 프로젝트" },
                    { "id": inner, "parentId": top, "name": "회의" },
                ],
            })
        );
        let json = serde_json::to_value(contents(&state, top)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "notes": [{ "id": id, "title": "진행 메모" }], "files": [] })
        );
        assert_eq!(contents(&state, inner).notes, []);

        assert_eq!(state.delete_note(id, top, 0), Ok(message::NOTE_DELETED));
        assert_eq!(contents(&state, top).notes, []);
        let gone = Err(message::tidy_failed(&Error::NoteNotFound(id)).text);
        assert_eq!(state.read_note(id, 0), gone);
    }

    /// 폴더에 든 노트의 제목.
    fn titles(state: &AppState, folder: i64) -> Vec<String> {
        let notes = contents(state, folder).notes;
        notes.into_iter().map(|note| note.title).collect()
    }

    impl TidyItem {
        fn note(id: i64) -> Self {
            let kind = TidyKind::Note;
            Self { kind, id }
        }
    }

    const NONE: Counts = Counts {
        folders: 0,
        notes: 0,
        files: 0,
    };

    fn one_note() -> Counts {
        Counts { notes: 1, ..NONE }
    }

    fn copied(added: Counts, already: Counts) -> String {
        message::copied(&Placed { added, already })
    }

    /// 한 폴더에서 고친 노트는 복사해 둔 다른 폴더에서도 바뀌어 있고, 한 폴더에서 지워도 다른
    /// 폴더에 남는다. 알리는 말은 실제로 한 일과 같다.
    #[test]
    fn copied_note_changes_everywhere_and_is_deleted_at_the_last_place() {
        let data = Data::new();
        let state = data.start();
        let a = state.create_tidy_folder(None, 0, "A").unwrap();
        let b = state.create_tidy_folder(None, 0, "B").unwrap();
        let id = state.create_note(a, 0, "메모").unwrap();
        let last = message::delete_note_detail(0);
        assert_eq!(state.note_places(id, a, 0), Ok(last.clone()));

        let item = [TidyItem::note(id)];
        assert_eq!(state.copy_items(&item, b, 0), Ok(copied(one_note(), NONE)));
        assert_eq!(state.copy_items(&item, b, 0), Ok(copied(NONE, one_note())));
        let written = note("새 제목", "본문");
        state.save_note(id, 0, &note("메모", ""), &written).unwrap();
        assert_eq!(titles(&state, a), ["새 제목"]);
        assert_eq!(contents(&state, a).notes, contents(&state, b).notes);

        let shared = message::delete_note_detail(1);
        assert_eq!(state.note_places(id, a, 0), Ok(shared));
        assert_eq!(state.delete_note(id, a, 0), Ok(message::NOTE_TAKEN_OUT));
        assert_eq!(titles(&state, a), [""; 0]);
        assert_eq!(state.read_note(id, 0), Ok(written));
        assert_eq!(state.note_places(id, b, 0), Ok(last));
        // 이제 A에는 없다.
        let gone = message::tidy_failed(&Error::NoteNotFound(id)).text;
        assert_eq!(state.note_places(id, a, 0), Err(gone.clone()));
        assert_eq!(state.delete_note(id, a, 0), Err(gone.clone()));
        assert_eq!(state.delete_note(id, b, 0), Ok(message::NOTE_DELETED));
        assert_eq!(state.read_note(id, 0).err(), Some(gone));
    }

    #[test]
    fn moved_note_is_told_as_it_was() {
        let data = Data::new();
        let state = data.start();
        let a = state.create_tidy_folder(None, 0, "A").unwrap();
        let b = state.create_tidy_folder(None, 0, "B").unwrap();
        let id = state.create_note(a, 0, "메모").unwrap();
        let item = [TidyItem::note(id)];
        let moved = |to| state.move_items(&item, Some(a), Some(to), 0);
        assert_eq!(moved(a), Ok(message::ALREADY_HERE.into()));
        assert_eq!(titles(&state, a), ["메모"]);
        assert_eq!(moved(b), Ok("노트 1개를 옮겼습니다.".into()));
        assert_eq!((titles(&state, a).len(), titles(&state, b).len()), (0, 1));
        // 옮길 폴더에 이미 있으면 원래 폴더에서만 빠진다.
        state.copy_items(&item, a, 0).unwrap();
        let merged = message::moved(&Placed {
            added: NONE,
            already: one_note(),
        });
        assert_eq!(moved(b), Ok(merged));
        assert_eq!((titles(&state, a).len(), titles(&state, b).len()), (0, 1));
        let gone = message::edit_failed(&Error::NoteNotFound(id)).text;
        assert_eq!(moved(b), Err(gone));

        // 폴더를 지울 때 밖에도 있는 노트는 남는다고 알린다.
        state.copy_items(&item, a, 0).unwrap();
        let size = organize::FolderSize {
            folders: 0,
            files: 0,
            notes: 0,
            notes_elsewhere: 1,
        };
        let detail = message::delete_folder_detail(size);
        assert_eq!(state.tidy_folder_size(b, 0), Ok(detail));
        state.delete_tidy_folder(b, 0).unwrap();
        assert_eq!(titles(&state, a), ["메모"]);
    }

    /// 화면이 보내는 모양 그대로 항목을 만든다.
    fn items(json: serde_json::Value) -> Vec<TidyItem> {
        serde_json::from_value(json).unwrap()
    }

    /// 여러 항목을 한 번에 옮긴다. 파일의 태그와 메모는 따라가고 원본은 그대로다.
    #[test]
    fn many_items_are_placed_at_once_or_not_at_all() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt", "b.txt", "c.txt"]);
        let a = state.create_tidy_folder(None, 0, "A").unwrap();
        let b = state.create_tidy_folder(None, 0, "B").unwrap();
        let inner = state.create_tidy_folder(Some(a), 0, "안쪽").unwrap();
        let id = state.create_note(a, 0, "메모").unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            link(&data, a, &files.join(name));
        }
        let ids: Vec<_> = contents(&state, a).files.iter().map(|f| f.id).collect();
        state.add_tag(ids[0], 0, "계약").unwrap();
        state.save_memo(ids[0], 0, "", "메모").unwrap();
        let before = files_in(&files);

        let file = |id: i64| serde_json::json!({ "kind": "file", "id": id });
        let note = serde_json::json!({ "kind": "note", "id": id });
        let folder = serde_json::json!({ "kind": "folder", "id": inner });
        let nothing = "아무것도 복사하지 않았습니다. ";
        let with_folder = items(serde_json::json!([note, folder]));
        let refused = message::edit_failed(&Error::CannotCopyFolder).text;
        assert_eq!(
            state.copy_items(&with_folder, b, 0),
            Err(format!("{nothing}{refused}"))
        );
        let list = items(serde_json::json!([note, file(ids[0]), file(999)]));
        let gone = message::edit_failed(&Error::FileNotFound(999)).text;
        assert_eq!(
            state.copy_items(&list, b, 0),
            Err(format!("{nothing}{gone}"))
        );
        assert_eq!(
            state.move_items(&list, Some(a), Some(b), 0),
            Err(format!("아무것도 옮기지 않았습니다. {gone}"))
        );
        assert_eq!(contents(&state, b).notes.len(), 0);

        let all = items(serde_json::json!([
            note,
            file(ids[0]),
            file(ids[1]),
            file(ids[2])
        ]));
        assert_eq!(
            state.move_items(&all, Some(a), Some(b), 0),
            Ok("노트 1개와 파일 3개를 옮겼습니다. 원본 파일은 제자리에 있습니다.".into())
        );
        assert_eq!(contents(&state, a).files, []);
        assert_eq!(contents(&state, b).files.len(), 3);
        // 다시 복사해 두 폴더에 두어도 태그와 메모는 하나다.
        state
            .copy_items(&items(serde_json::json!([file(ids[0])])), a, 0)
            .unwrap();
        assert_eq!(contents(&state, a).files[0].id, ids[0]);
        assert_eq!(tags(&state, ids[0], 0), ["계약"]);
        assert_eq!(rows(&state)[0], ("a.txt".into(), 1, "메모".into(), false));
        assert_eq!(files_in(&files), before);

        // 복사할 것은 어디든 있으면 되고, 잘라낸 것은 그 폴더에 있어야 한다.
        let left = |from, cut| state.items_left(&all, from, cut, 0).unwrap();
        assert_eq!(left(Some(a), false), [true; 4]);
        assert_eq!(left(Some(a), true), [false, true, false, false]);
        assert_eq!(left(Some(b), true), [true; 4]);

        // 폴더는 자기 안으로 갈 수 없고, 맨 위로는 갈 수 있다.
        let top = items(serde_json::json!([{ "kind": "folder", "id": a }]));
        let own = message::edit_failed(&Error::FolderIntoItself).text;
        assert_eq!(state.move_items(&top, None, Some(inner), 0), Err(own));
        let inner = items(serde_json::json!([folder]));
        assert_eq!(
            state.move_items(&inner, Some(a), None, 0),
            Ok("폴더 1개를 옮겼습니다.".into())
        );
        let folders = state.tidy_folders().unwrap().folders;
        assert!(folders.iter().all(|f| f.parent_id.is_none()));
    }

    /// 화면은 종류와 번호만 보낼 수 있다. 고른 것이 없으면 아무 일도 하지 않고 알린다.
    #[test]
    fn items_are_a_kind_and_a_number() {
        for bad in [
            serde_json::json!([{ "kind": "root", "id": 1 }]),
            serde_json::json!([{ "kind": "File", "id": 1 }]),
            serde_json::json!([{ "id": 1 }]),
            serde_json::json!([{ "kind": "file", "id": "1" }]),
            serde_json::json!([{ "kind": "file", "id": 1, "path": "a.txt" }]),
        ] {
            let parsed = serde_json::from_value::<Vec<TidyItem>>(bad.clone());
            assert!(parsed.is_err(), "{bad}");
        }
        let data = Data::new();
        let state = data.start();
        let a = state.create_tidy_folder(None, 0, "A").unwrap();
        let nothing = Err(message::NOTHING_CHOSEN.to_string());
        assert_eq!(state.copy_items(&[], a, 0), nothing);
        assert_eq!(state.move_items(&[], Some(a), None, 0), nothing);
        // 아주 긴 목록도 받는다.
        let id = state.create_note(a, 0, "메모").unwrap();
        let mut many: Vec<_> = (0..20_000).map(|_| TidyItem::note(id)).collect();
        assert!(state.move_items(&many, Some(a), Some(a), 0).is_ok());
        many.extend((1_000..21_000).map(TidyItem::note));
        assert!(state.move_items(&many, Some(a), Some(a), 0).is_err());
    }

    /// 지우기 전에 함께 지워지는 수를 알리고, 지워도 원본 파일과 태그, 메모는 남는다.
    #[test]
    fn deleting_a_tidy_folder_keeps_the_files() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt", "b.txt"]);
        let top = state.create_tidy_folder(None, 0, "A").unwrap();
        let inner = state.create_tidy_folder(Some(top), 0, "안쪽").unwrap();
        let other = state.create_tidy_folder(None, 0, "B").unwrap();
        state.create_note(inner, 0, "노트").unwrap();
        for (folder, name) in [(top, "a.txt"), (inner, "a.txt"), (inner, "b.txt")] {
            link(&data, folder, &files.join(name));
        }
        let id = contents(&state, top).files[0].id;
        state.add_tag(id, 0, "계약").unwrap();
        state.save_memo(id, 0, "", "메모").unwrap();

        let size = organize::FolderSize {
            folders: 1,
            files: 3,
            notes: 1,
            notes_elsewhere: 0,
        };
        let detail = message::delete_folder_detail(size);
        assert_eq!(state.tidy_folder_size(top, 0), Ok(detail));
        assert_eq!(folder_names(&state).len(), 3);

        assert_eq!(
            state.delete_tidy_folder(top, 0),
            Ok(message::FOLDER_DELETED)
        );
        assert_eq!(folder_names(&state), ["B"]);
        let left: Vec<_> = files_in(&files).into_iter().map(|file| file.0).collect();
        assert_eq!(left, ["a.txt", "b.txt"]);
        assert_eq!(rows(&state)[0], ("a.txt".into(), 1, "메모".into(), false));
        // 다른 폴더에 다시 넣으면 태그와 메모가 이어진다.
        link(&data, other, &files.join("a.txt"));
        assert_eq!(contents(&state, other).files[0].id, id);
        assert_eq!(tags(&state, id, 0), ["계약"]);

        // 없는 폴더에는 아무것도 하지 않고 다시 고르게 한다.
        let gone = message::tidy_failed(&Error::FolderNotFound(top)).text;
        for refused in [
            state.tidy_folder_size(top, 0).map(drop),
            state.delete_tidy_folder(top, 0).map(drop),
            state.rename_tidy_folder(top, 0, "C").map(drop),
            state.create_tidy_folder(Some(top), 0, "C").map(drop),
            state.create_note(top, 0, "C").map(drop),
            state.unlink_file(top, id, 0).map(drop),
            state.tidy_contents(top, 0, |_| Ok(false)).map(drop),
        ] {
            assert_eq!(refused, Err(gone.clone()));
        }
    }

    /// 정리용 폴더에 든 파일은 등록한 원본 폴더의 것이 아니어도 찾고, 보고, 고친다.
    #[test]
    fn linked_file_is_found_until_it_is_taken_out() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["보고서.hwp"]);
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        link(&data, folder, &files.join("보고서.hwp"));

        let file = &contents(&state, folder).files[0];
        assert_eq!(file.folder, files.to_str().unwrap());
        assert_eq!(state.search("보고서", PAGE).unwrap().files[0], *file);
        assert!(state.file_path(file.id, 0).is_ok());
        state.add_tag(file.id, 0, "계약").unwrap();
        assert_eq!(state.tags().unwrap().len(), 1);

        assert_eq!(state.unlink_file(folder, file.id, 0), Ok(message::UNLINKED));
        assert_eq!(contents(&state, folder).files, []);
        assert_eq!(found_names(&state, "보고서"), [""; 0]);
        assert!(state.file_details(file.id, 0).is_err());
        // 원본과 태그는 남는다.
        assert_eq!(files_in(&files).len(), 1);
        assert_eq!(rows(&state)[0].1, 1);
    }

    /// 원본이 없다고 확인했을 때만 표시한다. 느린 드라이브일 수 있어 보는 동안 아무것도
    /// 잠그지 않는다.
    #[test]
    fn only_absent_originals_are_marked() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt", "b.txt", "c.txt", "d.txt"]);
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            link(&data, folder, &files.join(name));
        }
        data.open()
            .execute("UPDATE files SET missing = 1 WHERE name = 'd.txt'", [])
            .unwrap();
        let look = |path: &Path| {
            assert!(state.reader.try_lock().is_ok() && state.inner.try_lock().is_ok());
            assert_eq!(path.parent(), Some(files.as_path()));
            match path.file_name().unwrap().to_str().unwrap() {
                "a.txt" => Err(io::ErrorKind::NotFound.into()),
                "b.txt" => Err(io::ErrorKind::PermissionDenied.into()),
                _ => Ok(true),
            }
        };
        let found = state.tidy_contents(folder, 0, look).unwrap().files;
        let marks: Vec<_> = found.iter().map(|f| (f.name.as_str(), f.missing)).collect();
        assert_eq!(
            marks,
            [
                ("a.txt", Some(message::NO_ORIGINAL)),
                ("b.txt", None),
                ("c.txt", None),
                ("d.txt", Some(message::FILE_GONE)),
            ]
        );
    }

    #[test]
    fn note_is_saved_as_written_except_around_the_title() {
        let data = Data::new();
        let state = data.start();
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        let id = state.create_note(folder, 0, "메모").unwrap();
        let empty = note("메모", "");
        let written = note(" 진행 메모 ", "  12/27 초안\n\n예산 \t\n");
        let saved = state.save_note(id, 0, &empty, &written).unwrap();
        // 화면은 돌려받은 제목으로 다음에 저장한다.
        assert_eq!((saved.told, &*saved.title), (message::SAVED, "진행 메모"));
        let stored = note(&saved.title, &written.body);
        assert_eq!(state.read_note(id, 0).as_ref(), Ok(&stored));

        // 화면이 읽은 뒤에 바뀐 노트는 덮어쓰지 않는다. 이미 같은 글이면 저장된 것이다.
        let changed = Err(message::edit_failed(&Error::NoteChanged).text);
        for other in [
            note("진행 메모", "다른 글"),
            note("다른 제목", &written.body),
        ] {
            assert_eq!(state.save_note(id, 0, &empty, &other), changed);
        }
        assert_eq!(state.save_note(id, 0, &empty, &written), Ok(saved));
        assert_eq!(state.read_note(id, 0).as_ref(), Ok(&stored));
        let next = note("진행 메모", "");
        assert!(state.save_note(id, 0, &stored, &next).is_ok());
        assert_eq!(state.read_note(id, 0), Ok(next));
        let gone = Err(message::edit_failed(&Error::NoteNotFound(99)).text);
        assert_eq!(state.save_note(99, 0, &empty, &written), gone);
    }

    #[test]
    fn unusable_names_and_long_notes_are_refused() {
        let data = Data::new();
        let state = data.start();
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        let id = state.create_note(folder, 0, "메모").unwrap();
        let old = note("메모", "");
        let bad = message::edit_failed(&Error::InvalidName).text;
        for (name, expected) in [
            // 앞뒤의 공백은 저장하지 않으므로 세지 않는다.
            (format!(" {} ", "가".repeat(MAX_NAME)), None),
            // 이 이모지는 UTF-16으로 두 자다.
            (
                "😀".repeat(MAX_NAME / 2) + "a",
                Some(message::NAME_TOO_LONG),
            ),
            ("가".repeat(MAX_NAME + 1), Some(message::NAME_TOO_LONG)),
            (" ".into(), Some(&*bad)),
            (String::new(), Some(&*bad)),
            ("a\nb".into(), Some(&*bad)),
        ] {
            let before = folder_names(&state);
            let body = "본문";
            for result in [
                state.create_tidy_folder(None, 0, &name).map(drop),
                state.create_note(folder, 0, &name).map(drop),
                state.rename_tidy_folder(folder, 0, &name).map(drop),
                state.save_note(id, 0, &old, &note(&name, body)).map(drop),
            ] {
                assert_eq!(result.err().as_deref(), expected, "{name}");
            }
            if expected.is_some() {
                assert_eq!(folder_names(&state), before);
            }
        }
        assert!(message::NAME_TOO_LONG.contains("100자"));

        let old = state.read_note(id, 0).unwrap();
        for (body, length) in [
            ("가".repeat(MAX_NOTE) + " ", MAX_NOTE + 1),
            ("😀".repeat(MAX_NOTE / 2) + "a", MAX_NOTE + 1),
        ] {
            let refused = state.save_note(id, 0, &old, &note("메모", &body));
            assert_eq!(refused, Err(message::note_too_long(length)));
        }
        let longest = note("메모", &"가".repeat(MAX_NOTE));
        assert!(state.save_note(id, 0, &old, &longest).is_ok());
        assert_eq!(state.read_note(id, 0), Ok(longest));
        let text = message::note_too_long(MAX_NOTE + 1);
        assert!(text.contains("100,000자까지") && text.contains("100,001자"));
    }

    /// 백업을 되살린 뒤의 옛 번호와, 백업이 어떻게 될지 모르는 동안의 쓰기를 모두 거부한다.
    #[test]
    fn tidy_edits_follow_the_same_rules_as_tags() {
        let data = Data::new();
        let state = data.start();
        let files = data.files("문서", &["a.txt", "b.txt"]);
        let other = files.join("b.txt");
        let folder = state.create_tidy_folder(None, 0, "A").unwrap();
        let empty = state.create_tidy_folder(None, 0, "빈 폴더").unwrap();
        let id = state.create_note(folder, 0, "메모").unwrap();
        link(&data, folder, &files.join("a.txt"));
        let old = note("메모", "");
        let item = [TidyItem::note(id)];
        let edits = |epoch: u64| {
            [
                state.create_tidy_folder(None, epoch, "B").map(drop),
                state.create_tidy_folder(Some(folder), epoch, "B").map(drop),
                state.rename_tidy_folder(folder, epoch, "B").map(drop),
                state.create_note(folder, epoch, "B").map(drop),
                state.save_note(id, epoch, &old, &note("B", "")).map(drop),
                state.unlink_file(folder, 1, epoch).map(drop),
                state
                    .link_dropped(drop_files(&state, slice::from_ref(&other)), folder, epoch)
                    .map(drop),
                state.copy_items(&item, empty, epoch).map(drop),
                state
                    .move_items(&item, Some(folder), Some(empty), epoch)
                    .map(drop),
                state.delete_note(id, folder, epoch).map(drop),
                state.delete_tidy_folder(folder, epoch).map(drop),
            ]
        };
        let refused = |reason: &str| [(); 11].map(|()| Err(reason.to_string()));

        let kept = Outcome::Kept { lost: 3, total: 4 };
        let made = lock(&state.inner).backup.replace(Ok(kept));
        assert_eq!(edits(0), refused(message::EDIT_UNDECIDED));
        // 볼 수는 있다.
        assert_eq!(state.read_note(id, 0), Ok(note("메모", "")));
        lock(&state.inner).backup = made;

        lock(&state.inner).epoch = 1;
        assert_eq!(edits(0), refused(message::LIST_CHANGED));
        let look = |_: &Path| -> io::Result<bool> { panic!("옛 번호의 파일을 보았다") };
        for read in [
            state.read_note(id, 0).map(drop),
            state.note_places(id, folder, 0).map(drop),
            state.items_left(&item, Some(folder), true, 0).map(drop),
            state.tidy_folder_size(folder, 0).map(drop),
            state.tidy_contents(folder, 0, look).map(drop),
        ] {
            assert_eq!(read, Err(message::LIST_CHANGED.to_string()));
        }
        assert_eq!(state.tidy_folders().unwrap().epoch, 1);
        assert_eq!(folder_names(&state), ["A", "빈 폴더"]);
        assert_eq!(contents(&state, empty).notes, []);
        let now = contents(&state, folder);
        assert_eq!((now.notes.len(), now.files.len()), (1, 1));
        assert!(state.read_note(id, 1) == Ok(old));
    }

    /// 폴더를 만들어도 그날 처음 고친 것이면 백업한다.
    #[test]
    fn first_folder_of_a_new_day_is_backed_up() {
        let data = Data::new();
        let state = data.start();
        let copy = Connection::open(data.copy()).unwrap();
        copy.execute("UPDATE backup SET day = '2000-01-01'", [])
            .unwrap();
        copy.close().unwrap();
        lock(&state.inner).backup_day = Some("2000-01-01".into());
        state.create_tidy_folder(None, 0, "A").unwrap();
        assert_eq!(backup::restorable(&data.copy()).unwrap(), 1);
        assert_eq!(notice(&state), None);
    }

    /// 바꾸다 난 오류가 지금 DB의 손상 때문이면 알리기만 하고 계속 쓰게 두지 않는다.
    #[test]
    fn db_damaged_during_the_change_blocks() {
        for job in [Job::Restore, Job::Replace] {
            let lost = Lost::new();
            drop(lost.start());
            let state = lost.data.start();
            let copy = bytes(&lost.data.copy());
            let change = |conn: &mut Connection, _: &Path| {
                conn.execute_batch("PRAGMA shrink_memory")?;
                Data::damage_after_first_page(&lost.data.db());
                Err(Error::NoBackup)
            };
            assert_eq!(state.settle(job, &seen(&state), change), Ok(()));
            let expected = message::open_failed(&Error::DamagedDatabase, true);
            assert_eq!(problem(&state), expected);
            assert!(bytes(&lost.data.copy()) == copy);
        }
    }

    /// 화면이 읽는 이름이 바뀌면 app.js도 함께 고쳐야 한다.
    #[test]
    fn choice_has_the_fields_the_page_reads() {
        let lost = Lost::new();
        let choice = serde_json::to_value(lost.start().choice().unwrap()).unwrap();
        let keys = |value: &serde_json::Value| -> Vec<String> {
            value.as_object().unwrap().keys().cloned().collect()
        };
        assert_eq!(
            keys(&choice),
            ["about", "later", "replace", "restore", "stamp"]
        );
        assert!(choice["stamp"].is_string());
        for way in ["restore", "replace"] {
            let way = &choice[way];
            assert_eq!(keys(way), ["body", "confirm", "openFolder", "steps"]);
            assert!(way["confirm"].is_array() && way["openFolder"] == false);
        }
    }

    /// 화면이 읽는 이름이 바뀌면 app.js도 함께 고쳐야 한다.
    #[test]
    fn status_has_the_fields_the_page_reads() {
        let state = AppState::new();
        state.block(message::crashed());
        let status = serde_json::to_value(state.status()).unwrap();
        assert_eq!(
            status,
            serde_json::json!({
                "phase": "blocked",
                "busy": false,
                "progress": "",
                "count": null,
                "scanning": false,
                "canCancel": false,
                "told": null,
                "folders": [],
                "listVersion": 0,
                "epoch": 0,
                "canChoose": false,
                "canRetry": false,
                "editBlocked": message::EDIT_CHECKING,
                "removeDetail": message::REMOVE_DETAIL,
                "report": { "version": 0, "unseen": null, "unsure": null },
                "notice": null,
                "problem": {
                    "title": message::crashed().title,
                    "body": message::crashed().body,
                    "steps": [],
                    "openFolder": false,
                },
            })
        );

        let data = Data::new();
        let (state, gone) = with_unseen(&data);
        let status = serde_json::to_value(state.status()).unwrap();
        assert_eq!(
            status["folders"],
            serde_json::json!([{ "id": 1, "path": gone }])
        );
        assert_eq!(
            status["told"],
            serde_json::json!({ "text": "파일 목록을 업데이트했습니다.", "path": null, "failed": false })
        );
        let report = serde_json::to_value(state.scan_report()).unwrap();
        assert_eq!(report["version"], status["report"]["version"]);
        assert_eq!(report["unseen"][0]["path"], serde_json::json!(gone));
        assert!(report["unseen"][0]["reason"].is_string());
        assert_eq!(report["unsure"], serde_json::json!([]));

        // 이름은 화면이 요소로 만들 때까지 글자 그대로다.
        lock(&state.reader)
            .as_ref()
            .unwrap()
            .execute("UPDATE files SET name = '<i>.txt', modified_ms = 5", [])
            .unwrap();
        let found = serde_json::to_value(state.search("", PAGE).unwrap()).unwrap();
        assert_eq!(
            found,
            serde_json::json!({
                "files": [{
                    "id": 1,
                    "epoch": 0,
                    "name": "<i>.txt",
                    "folder": gone.join("a.txt"),
                    "size": "0바이트",
                    "bytes": 0,
                    "modifiedMs": 5,
                    "missing": null,
                    "label": null,
                }],
                "summary": "파일 1개",
                "hint": null,
                "more": null,
                "capped": null,
            })
        );
        state.add_tag(1, 0, "<b>").unwrap();
        let details = serde_json::to_value(state.file_details(1, 0).unwrap()).unwrap();
        assert_eq!(
            details,
            serde_json::json!({ "file": found["files"][0], "tags": ["<b>"], "memo": "" })
        );
    }
}
