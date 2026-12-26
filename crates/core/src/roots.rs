//! 정리 대상 폴더 등록. 폴더 자체의 메타데이터만 보고 안의 파일은 건드리지 않는다.

use std::{
    ffi::OsStr,
    fs,
    path::{Component, Path},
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
///
/// 뺀 폴더와 겹치는 것은 허용한다. 이때 뺀 폴더에 속한 파일 중 새 폴더 안에 있는
/// 것만 새 폴더 소속으로 바꾼다. 파일 행과 태그, 메모는 그대로다.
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
    let mut same = None;
    let mut inactive = Vec::new();
    for (root, active) in all(&tx)? {
        let inside = within(path, Path::new(&root.path));
        let contains = within(Path::new(&root.path), path);
        if !inside && !contains {
            continue;
        }
        if active {
            return Err(Error::Overlaps(root.path));
        }
        if inside && contains {
            same = Some(root.id);
        } else {
            inactive.push(root.id);
        }
    }

    let id = match same {
        Some(id) => {
            tx.execute("UPDATE roots SET active = 1 WHERE id = ?1", [id])?;
            id
        }
        None => {
            tx.execute("INSERT INTO roots (path) VALUES (?1)", [text])?;
            tx.last_insert_rowid()
        }
    };
    for old in inactive {
        take_over_files(&tx, old, id, path)?;
    }
    tx.commit()?;
    Ok(id)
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
fn within(path: &Path, folder: &Path) -> bool {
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
