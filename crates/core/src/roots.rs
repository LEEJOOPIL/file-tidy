//! 정리 대상 폴더 등록. 폴더 자체의 메타데이터만 보고 안의 파일은 건드리지 않는다.

use std::{
    cell::OnceCell,
    ffi::OsStr,
    fs,
    path::{Component, Path, PathBuf},
};

use rusqlite::{Connection, TransactionBehavior};

use crate::{Error, Result};

/// 등록된(활성) 폴더.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub id: i64,
    pub path: String,
}

/// 폴더를 등록하고 id를 돌려준다. 뺐던 폴더면 같은 행을 다시 켠다.
/// 링크나 네트워크 드라이브처럼 표기가 달라도 같은 폴더로 보고, 저장된 경로는 바꾸지 않는다.
/// 다만 그때 접근할 수 없는 다른 표기, 이 PC의 폴더와 그 폴더의 네트워크 공유 경로,
/// 같은 서버를 다른 이름으로 적은 경로는 같은 폴더로 알아보지 못한다.
///
/// 뺀 폴더와 겹치는 것은 허용한다. 이때 뺀 폴더에 속한 파일 중 새 폴더 안에 있는
/// 것만 새 폴더 소속으로 바꾼다. 실제 위치만 겹치고 경로의 글자가 다르면 바꾸지 않는다.
/// 파일 행과 태그, 메모는 그대로다.
pub fn add(conn: &mut Connection, path: &Path) -> Result<i64> {
    let text = path.to_str().ok_or(Error::NonUnicodePath)?;
    // `..`가 있으면 구성 요소 비교로 겹침을 알 수 없다.
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Error::NotAbsolute);
    }
    if !fs::metadata(path)?.is_dir() {
        return Err(Error::NotADirectory);
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // 실제 경로를 구하려면 폴더에 접근해야 한다. 글자만으로 알 수 없을 때만 구한다.
    let real = OnceCell::new();
    let by_real_path = |stored: &Path| {
        let path = real.get_or_init(|| real_path(path));
        Overlap::of(path, &real_path(stored))
    };
    let mut active = Vec::new();
    let mut inactive = Vec::new();
    for (root, is_active) in all(&tx)? {
        if !is_active {
            inactive.push(root);
            continue;
        }
        let stored = Path::new(&root.path);
        if Overlap::of(path, stored).any() || by_real_path(stored).any() {
            return Err(Error::Overlaps(root.path));
        }
        active.push(root);
    }

    // 철자까지 같은 폴더를 먼저 고른다. 한쪽 방향은 글자로, 다른 쪽은 실제 경로로
    // 겹치는 것은 같은 폴더가 아니다. 안쪽 링크가 상위 폴더를 가리킬 때 그렇다.
    let same_text = |old: &&Root| Overlap::of(path, Path::new(&old.path)).same();
    // 다시 켜면 저장된 철자를 쓰므로 그 철자가 등록된 폴더와 겹치지 않아야 한다.
    let same_place = |old: &&Root| {
        let stored = Path::new(&old.path);
        let overlaps = |root: &Root| Overlap::of(stored, Path::new(&root.path)).any();
        !active.iter().any(overlaps) && by_real_path(stored).same()
    };
    let same = inactive.iter().find(same_text);
    let (id, folder) = match same.or_else(|| inactive.iter().find(same_place)) {
        Some(root) => {
            tx.execute("UPDATE roots SET active = 1 WHERE id = ?1", [root.id])?;
            (root.id, Path::new(&root.path))
        }
        None => {
            tx.execute("INSERT INTO roots (path) VALUES (?1)", [text])?;
            (tx.last_insert_rowid(), path)
        }
    };
    // 파일 행의 경로는 소속 폴더에 저장된 철자로 시작해야 하므로 글자로만 비교한다.
    for old in &inactive {
        if old.id != id && Overlap::of(folder, Path::new(&old.path)).any() {
            take_over_files(&tx, old.id, id, folder)?;
        }
    }
    tx.commit()?;
    Ok(id)
}

/// 링크, 드라이브 문자, `\\?\` 표기를 모두 푼 경로. 구하지 못하면 받은 경로 그대로다.
fn real_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 두 폴더가 겹치는 방향.
struct Overlap {
    inside: bool,
    contains: bool,
}

impl Overlap {
    fn of(path: &Path, other: &Path) -> Self {
        Self {
            inside: within(path, other),
            contains: within(other, path),
        }
    }

    fn any(&self) -> bool {
        self.inside || self.contains
    }

    fn same(&self) -> bool {
        self.inside && self.contains
    }
}

/// 폴더를 뺀다. 파일·태그·메모 행은 남긴다.
pub fn remove(conn: &Connection, id: i64) -> Result<()> {
    match conn.execute("UPDATE roots SET active = 0 WHERE id = ?1", [id])? {
        0 => Err(Error::RootNotFound(id)),
        _ => Ok(()),
    }
}

/// 등록된 폴더 목록. 뺀 폴더는 넣지 않는다.
pub fn list(conn: &Connection) -> Result<Vec<Root>> {
    Ok(all(conn)?
        .into_iter()
        .filter_map(|(root, active)| active.then_some(root))
        .collect())
}

/// `path`가 `folder`와 같거나 그 안에 있는지 경로 구성 요소로 비교한다.
pub fn is_within(path: &Path, folder: &Path, ignore_case: bool) -> bool {
    let same = |a: &OsStr, b: &OsStr| {
        let (x, y) = (a.to_string_lossy(), b.to_string_lossy());
        let lower = |c: char| c.to_lowercase();
        a == b || ignore_case && x.chars().flat_map(lower).eq(y.chars().flat_map(lower))
    };
    let mut parts = path.components();
    folder.components().all(|f| {
        parts
            .next()
            .is_some_and(|p| same(p.as_os_str(), f.as_os_str()))
    })
}

/// 현재 운영체제의 규칙으로 비교한다. Windows는 대소문자를 구별하지 않는다.
pub(crate) fn within(path: &Path, folder: &Path) -> bool {
    is_within(path, folder, cfg!(windows))
}

fn all(conn: &Connection) -> Result<Vec<(Root, bool)>> {
    let mut stmt = conn.prepare("SELECT id, path, active FROM roots ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        let root = Root {
            id: r.get(0)?,
            path: r.get(1)?,
        };
        Ok((root, r.get(2)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn take_over_files(conn: &Connection, from: i64, to: i64, folder: &Path) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id, path FROM files WHERE root_id = ?1")?;
    let files: Vec<(i64, String)> = stmt
        .query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut update = conn.prepare("UPDATE files SET root_id = ?1 WHERE id = ?2")?;
    for (id, path) in files {
        if within(Path::new(&path), folder) {
            update.execute([to, id])?;
        }
    }
    Ok(())
}
