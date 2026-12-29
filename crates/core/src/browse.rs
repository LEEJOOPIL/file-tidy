//! 등록한 폴더를 마지막으로 훑은 목록으로 둘러본다. 디스크는 읽지 않는다.

use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use rusqlite::Connection;

use crate::{
    Error, Result, roots,
    search::{COLUMNS, FileRow, SHOWN_KEY, file_row},
    text::search_key,
};

/// 등록한 폴더 안의 하위 폴더. DB에는 폴더가 없어, 그 안의 파일 하나와 몇 단계 안쪽인지로
/// 가리킨다. 그래서 부르는 쪽이 경로를 넘기지 않아도 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inside {
    pub file: i64,
    /// 등록한 폴더의 바로 아래가 1이다.
    pub depth: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Subfolder {
    pub name: String,
    /// 이 폴더 안의 파일. 같은 목록이면 늘 같은 것을 준다.
    pub file: i64,
}

#[derive(Debug, Default)]
pub struct Listing {
    /// 파일이 하나라도 든 하위 폴더. 이름 순서다.
    pub folders: Vec<Subfolder>,
    /// 바로 든 파일. 이름 순서다.
    pub files: Vec<FileRow>,
}

/// 등록한 폴더나 그 하위 폴더에 바로 든 것. 마지막으로 훑을 때 없던 파일은 뺀다.
pub fn list(conn: &Connection, root_id: i64, inside: Option<Inside>) -> Result<Listing> {
    // 같은 시점의 DB에서 읽는다. 읽기만 하므로 커밋하지 않는다.
    let tx = conn.unchecked_transaction()?;
    let root = roots::list(&tx)?.into_iter().find(|r| r.id == root_id);
    let mut folder = PathBuf::from(root.ok_or(Error::RootNotFound(root_id))?.path);
    if let Some(Inside { file, depth }) = inside {
        folder = subfolder(&tx, root_id, &folder, file, depth)?;
    }
    let level = folder.components().count();

    let mut stmt = tx.prepare(&format!(
        "SELECT {COLUMNS} FROM files f
         WHERE f.root_id = ?1 AND f.missing = 0 ORDER BY {SHOWN_KEY}, f.id"
    ))?;
    let mut rows = stmt.query([root_id])?;
    let mut files = Vec::new();
    // 대소문자나 정규화 형태만 다른 이름은 한 폴더로 본다.
    let mut folders: HashMap<String, Subfolder> = HashMap::new();
    while let Some(row) = rows.next()? {
        let path = Path::new(row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?);
        if !roots::within(path, &folder) {
            continue;
        }
        let mut rest = path.components().skip(level);
        let Some(first) = rest.next() else { continue };
        if rest.next().is_none() {
            files.push(file_row(row)?);
            continue;
        }
        let id = row.get(0)?;
        let name = text(first.as_os_str());
        let entry = folders.entry(search_key(&name));
        let found = entry.or_insert(Subfolder { name, file: id });
        found.file = found.file.min(id);
    }
    let mut folders: Vec<_> = folders.into_iter().collect();
    folders.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(Listing {
        folders: folders.into_iter().map(|(_, folder)| folder).collect(),
        files,
    })
}

/// `file`이 등록한 폴더 안에 있고 그만큼 안쪽에 폴더가 있을 때만 그 경로를 준다.
fn subfolder(
    conn: &Connection,
    root_id: i64,
    root: &Path,
    file: i64,
    depth: usize,
) -> Result<PathBuf> {
    let path: Option<String> = rusqlite::OptionalExtension::optional(conn.query_row(
        "SELECT path FROM files WHERE id = ?1 AND root_id = ?2",
        [file, root_id],
        |r| r.get(0),
    ))?;
    let path = PathBuf::from(path.ok_or(Error::FileNotFound(file))?);
    let level = root.components().count().saturating_add(depth);
    if !roots::within(&path, root) || path.components().count() <= level {
        return Err(Error::FileNotFound(file));
    }
    Ok(path.components().take(level).collect())
}

/// DB의 경로는 유니코드라서 잃는 글자가 없다.
fn text(name: &OsStr) -> String {
    name.to_string_lossy().into_owned()
}
