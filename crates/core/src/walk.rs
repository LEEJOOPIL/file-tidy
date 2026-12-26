//! 폴더 훑기. 목록 정보만 모으고 파일은 열지 않는다.

use std::{
    fs::{self, DirEntry},
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{Error, Result};

/// 찾은 파일 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// 훑은 폴더의 경로에 이름을 이은 것. 정규화하지 않은 원래 철자다.
    pub path: String,
    pub name: String,
    pub size: i64,
    /// 유닉스 시각(밀리초). 1970년 이전은 음수다.
    pub modified_ms: i64,
}

/// 확인하지 못한 곳. `path`뿐 아니라 그 아래 전체를 확인하지 못했다는 뜻이다.
/// 이 아래에 있던 DB 행을 사라진 파일로 다루면 안 된다.
#[derive(Debug)]
pub struct Unseen {
    pub path: PathBuf,
    pub reason: Error,
}

/// 훑은 결과. `files`에 없다고 해서 사라진 파일은 아니다. `unseen` 아래인지 먼저 봐야 한다.
#[derive(Debug, Default)]
pub struct Walk {
    /// 순서는 정해져 있지 않다.
    pub files: Vec<FileEntry>,
    pub unseen: Vec<Unseen>,
}

/// `root` 아래의 모든 파일을 모은다. 읽지 못한 곳은 `unseen`에 남기고 계속한다.
///
/// 안쪽의 링크(심볼릭 링크, Windows 정션)는 따라가지 않고 결과에도 넣지 않는다.
/// `root` 자체가 링크면 그 대상을 훑는다.
///
/// 폴더와 항목마다 `cancelled`를 부르고, 참이면 바로 `Err(Cancelled)`를 돌려준다.
/// `Err`는 결과가 없다는 뜻이다. 파일이 없다는 뜻으로 다루면 안 된다.
pub fn walk(root: &Path, mut cancelled: impl FnMut() -> bool) -> Result<Walk> {
    let mut walk = Walk::default();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) => {
                walk.skip(folder, e);
                continue;
            }
        };
        for entry in entries {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let entry = match entry {
                Ok(entry) => entry,
                // 나머지 항목을 알 수 없다. 이미 찾은 파일은 그대로 둔다.
                Err(e) => {
                    walk.skip(folder, e);
                    break;
                }
            };
            let path = entry.path();
            match inspect(&entry, &path) {
                Ok(Found::Link) => {}
                Ok(Found::Folder) => folders.push(path),
                Ok(Found::File(file)) => walk.files.push(file),
                Err(e) => walk.skip(path, e),
            }
        }
    }
    Ok(walk)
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
    let text = path.to_str().ok_or(Error::NonUnicodePath)?;
    if kind.is_dir() {
        return Ok(Found::Folder);
    }
    // 특수 파일도 말없이 빠지지 않도록 `is_file`로 거르지 않는다.
    let metadata = entry.metadata()?;
    let name = entry.file_name();
    Ok(Found::File(FileEntry {
        path: text.to_owned(),
        name: name.to_str().ok_or(Error::NonUnicodePath)?.to_owned(),
        size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
        modified_ms: unix_ms(metadata.modified()?),
    }))
}

/// 유닉스 시각(밀리초). 밀리초보다 작은 부분은 0 쪽으로 버린다.
fn unix_ms(time: SystemTime) -> i64 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}
