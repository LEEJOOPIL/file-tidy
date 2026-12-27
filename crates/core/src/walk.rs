//! 폴더 훑기. 목록 정보만 모으고 파일은 열지 않는다.

use std::{
    ffi::OsStr,
    fs::{self, DirEntry, Metadata},
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{
    Error, Result,
    platform::{self, FileId, FileIds, Volume},
};

/// 찾은 파일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// 훑은 폴더의 경로에 이름을 이은 것. 정규화하지 않은 원래 철자다.
    pub path: String,
    pub name: String,
    pub size: i64,
    /// 유닉스 시각(밀리초). 1970년 이전은 음수다.
    pub modified_ms: i64,
    /// 내용이 이 PC에 없을 수 있는 파일. 열면 내려받을 수 있다. Windows에서만 구분한다.
    pub online_only: bool,
    /// `None`은 ID가 없다는 뜻이 아니라 모른다는 뜻이다. 저장해 둔 ID를 지우면 안 된다.
    pub file_id: Option<FileId>,
}

/// 확인하지 못한 곳. `path`뿐 아니라 그 아래 전체를 확인하지 못했다는 뜻이다.
/// 이 아래에 있던 DB 행을 사라진 파일로 다루면 안 된다.
#[derive(Debug)]
pub struct Unseen {
    pub path: PathBuf,
    pub reason: Error,
}

/// 훑은 결과. `files`에 없다고 해서 사라진 파일은 아니다. `unseen`이나 `links` 아래인지
/// 먼저 봐야 한다.
#[derive(Debug, Default)]
pub struct Walk {
    /// 순서는 정해져 있지 않다.
    pub files: Vec<FileEntry>,
    pub unseen: Vec<Unseen>,
    /// 따라가지 않은 링크와 정션. 전에는 보통 폴더였을 수 있으므로, 그 자리와 아래에 있던
    /// DB 행은 확인하지 못한 것이다.
    pub links: Vec<PathBuf>,
}

/// `root` 아래의 모든 파일을 모은다. 읽지 못한 곳은 `unseen`에 남기고 계속한다.
///
/// 안쪽의 링크(심볼릭 링크, Windows 정션)는 따라가지 않고 `links`에 남긴다.
/// `root` 자체가 링크면 그 대상을 훑는다.
///
/// 온라인 전용 폴더는 들어가지 않고 `unseen`에 남긴다.
///
/// `ids`가 `On`이면 파일 ID도 얻는다. 얻지 못한 파일은 `file_id`가 `None`이고 훑기는 계속한다.
///
/// 폴더와 항목마다 `cancelled`를 부르고, 참이면 바로 `Err(Cancelled)`를 돌려준다.
/// `Err`는 결과가 없다는 뜻이다. 파일이 없다는 뜻으로 다루면 안 된다.
pub fn walk(root: &Path, ids: FileIds, mut cancelled: impl FnMut() -> bool) -> Result<Walk> {
    let mut walk = Walk::default();
    let io_root = match platform::io_path(root) {
        Ok(path) => path,
        Err(e) => {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            walk.skip(root.to_path_buf(), e);
            return Ok(walk);
        }
    };
    let mut volume = None;
    // `root` 아래의 상대 경로. 읽을 때는 `io_root`에, 결과에는 `root`에 잇는다.
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if folder.as_os_str().is_empty() {
            // 안쪽 폴더는 `inspect`가 이미 확인했다.
            if let Err(e) = platform::check_root(platform::root_attributes(&io_root)) {
                walk.skip(root.to_path_buf(), e);
                continue;
            }
            if ids == FileIds::On {
                volume = Volume::of(&io_root);
            }
        }
        let io_folder = under(&io_root, &folder);
        let entries = match fs::read_dir(&io_folder) {
            Ok(entries) => entries,
            Err(e) => {
                walk.skip(under(root, &folder), e);
                continue;
            }
        };
        let file_ids = volume.as_ref().and_then(|v| v.ids_in(&io_folder).ok());
        for entry in entries {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let entry = match entry {
                Ok(entry) => entry,
                // 나머지 항목을 알 수 없다. 이미 찾은 파일은 그대로 둔다.
                Err(e) => {
                    walk.skip(under(root, &folder), e);
                    break;
                }
            };
            // `entry.path()`는 `io_root` 아래의 경로라 쓰지 않는다.
            let relative = folder.join(entry.file_name());
            let path = root.join(&relative);
            match inspect(&entry, &path) {
                Ok(Found::Link) => walk.links.push(path),
                Ok(Found::Folder) => folders.push(relative),
                Ok(Found::File(mut file)) => {
                    file.file_id = file_ids.as_ref().and_then(|ids| {
                        let name: Vec<u16> = file.name.encode_utf16().collect();
                        ids.get(&name).copied()
                    });
                    walk.files.push(file);
                }
                Err(e) => walk.skip(path, e),
            }
        }
    }
    Ok(walk)
}

/// `relative`가 비어 있으면 `base` 그대로다. `join`은 끝에 구분자를 붙인다.
fn under(base: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(relative)
    }
}

impl Walk {
    fn skip(&mut self, path: PathBuf, reason: impl Into<Error>) {
        let reason = reason.into();
        self.unseen.push(Unseen { path, reason });
    }
}

enum Found {
    Link,
    Folder,
    File(FileEntry),
}

/// `DirEntry`가 주는 정보만 쓴다. Windows에서 `fs::metadata`는 파일 핸들을 연다.
fn inspect(entry: &DirEntry, path: &Path) -> Result<Found> {
    let kind = entry.file_type()?;
    // Windows에서는 정션도 여기에 걸린다.
    if kind.is_symlink() {
        return Ok(Found::Link);
    }
    if path.to_str().is_none() {
        return Err(Error::NonUnicodePath);
    }
    let attributes = platform::listed_attributes(entry)?;
    if kind.is_dir() {
        platform::check_folder(attributes)?;
        return Ok(Found::Folder);
    }
    // 특수 파일도 말없이 빠지지 않도록 `is_file`로 거르지 않는다.
    Ok(Found::File(FileEntry {
        online_only: platform::is_online_only(attributes),
        ..file_entry(path, &entry.file_name(), &entry.metadata()?)?
    }))
}

/// 이미 읽은 목록 정보로 만든다. 온라인 전용인지와 파일 ID는 채우지 않는다.
pub(crate) fn file_entry(path: &Path, name: &OsStr, metadata: &Metadata) -> Result<FileEntry> {
    let text = |s: Option<&str>| s.map(str::to_owned).ok_or(Error::NonUnicodePath);
    Ok(FileEntry {
        path: text(path.to_str())?,
        name: text(name.to_str())?,
        size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
        modified_ms: unix_ms(metadata.modified()?),
        online_only: false,
        file_id: None,
    })
}

/// 유닉스 시각(밀리초). 밀리초보다 작은 부분은 0 쪽으로 버린다.
fn unix_ms(time: SystemTime) -> i64 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}
