//! 앱 안에만 있는 정리용 폴더와 노트, 폴더에 넣은 파일. 모두 프로그램의 DB에만 저장한다.
//! 파일을 넣어도 원본은 제자리에 두고 연결만 하며, 빼거나 폴더를 지워도 원본과 그 태그,
//! 메모는 남는다. 파일을 여러 폴더에 두거나 다른 폴더로 옮길 때도 연결만 바꾸므로, 태그와
//! 메모는 어느 폴더에서 보아도 같다.
//!
//! 노트는 여러 폴더에 둘 수 있어도 하나뿐이라, 고치면 모든 폴더에서 바뀐다. 노트마다 있는 폴더가
//! 하나 이상이고, 마지막 폴더에서 지우면 노트도 지운다.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{
    Error, Result,
    annotate::one_line,
    platform::{find_entry, is_online_only},
    roots,
    search::{FileRow, file, file_row},
    text::search_key,
    walk::FileEntry,
};

/// 정리용 폴더. 맨 위 폴더는 `parent_id`가 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
}

/// 폴더를 지우면 함께 지워지는 것의 수. 모든 하위 폴더에 든 것까지 센다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderSize {
    /// 자신은 세지 않는다.
    pub folders: u32,
    /// 파일 연결의 수. 여러 폴더에 넣은 파일은 그만큼 센다.
    pub files: u32,
    /// 여러 하위 폴더에 있는 노트도 하나로 센다.
    pub notes: u32,
    /// 밖의 다른 폴더에도 있어 지워지지 않는 노트의 수. `notes`에는 들지 않는다.
    pub notes_elsewhere: u32,
}

/// 폴더에 바로 든 것. 하위 폴더는 `folders`로 안다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    pub files: Vec<FileRow>,
    pub notes: Vec<NoteTitle>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteTitle {
    pub id: i64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub body: String,
}

/// 복사하거나 옮길 항목 하나. 값은 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    Folder(i64),
    Note(i64),
    File(i64),
}

impl Item {
    fn not_found(self) -> Error {
        match self {
            Item::Folder(id) => Error::FolderNotFound(id),
            Item::Note(id) => Error::NoteNotFound(id),
            Item::File(id) => Error::FileNotFound(id),
        }
    }
}

/// 항목의 종류마다 센 수.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub folders: usize,
    pub notes: usize,
    pub files: usize,
}

/// 복사하거나 옮긴 결과. 같은 항목을 여러 번 받았어도 한 번만 센다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Placed {
    /// 새로 들어간 것.
    pub added: Counts,
    /// 이미 그곳에 있던 것.
    pub already: Counts,
}

impl Placed {
    fn count(&mut self, item: Item, added: bool) {
        let counts = if added {
            &mut self.added
        } else {
            &mut self.already
        };
        *match item {
            Item::Folder(_) => &mut counts.folders,
            Item::Note(_) => &mut counts.notes,
            Item::File(_) => &mut counts.files,
        } += 1;
    }
}

/// `?1` 폴더와 모든 하위 폴더의 번호를 `inside`로 쓰게 한다.
const INSIDE: &str = "WITH RECURSIVE inside (id) AS (
    SELECT ?1 UNION SELECT f.id FROM folders f JOIN inside i ON f.parent_id = i.id)";

/// 모든 폴더를 이름 순서로 돌려준다. 이름이 같으면 번호 순서다.
pub fn folders(conn: &Connection) -> Result<Vec<Folder>> {
    let mut stmt = conn.prepare("SELECT id, parent_id, name FROM folders")?;
    let rows = stmt.query_map([], |r| {
        Ok(Folder {
            id: r.get(0)?,
            parent_id: r.get(1)?,
            name: r.get(2)?,
        })
    })?;
    let mut folders = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    folders.sort_by_cached_key(|f| (search_key(&f.name), f.id));
    Ok(folders)
}

/// `parent` 안에 폴더를 만들고 번호를 돌려준다. `None`이면 맨 위에 만든다.
/// 이름의 앞뒤 공백은 뺀다. 같은 이름이 있어도 된다.
pub fn add_folder(conn: &mut Connection, parent: Option<i64>, name: &str) -> Result<i64> {
    let name = one_line(name).ok_or(Error::InvalidName)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(parent) = parent {
        check_folder(&tx, parent)?;
    }
    let sql = "INSERT INTO folders (parent_id, name) VALUES (?1, ?2)";
    tx.execute(sql, (parent, name))?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

pub fn rename_folder(conn: &Connection, id: i64, name: &str) -> Result<()> {
    let name = one_line(name).ok_or(Error::InvalidName)?;
    match conn.execute("UPDATE folders SET name = ?2 WHERE id = ?1", (id, name))? {
        0 => Err(Error::FolderNotFound(id)),
        _ => Ok(()),
    }
}

pub fn folder_size(conn: &Connection, id: i64) -> Result<FolderSize> {
    // 확인한 폴더를 다른 연결이 지우기 전에 센다. 읽기만 하므로 커밋하지 않는다.
    let tx = conn.unchecked_transaction()?;
    check_folder(&tx, id)?;
    let sql = format!(
        "{INSIDE} SELECT (SELECT count(*) - 1 FROM inside),
         (SELECT count(*) FROM folder_files WHERE folder_id IN inside),
         count(*) FILTER (WHERE NOT elsewhere), count(*) FILTER (WHERE elsewhere)
         FROM (SELECT max(folder_id NOT IN inside) AS elsewhere FROM folder_notes
               GROUP BY note_id HAVING max(folder_id IN inside))"
    );
    Ok(tx.query_row(&sql, [id], |r| {
        Ok(FolderSize {
            folders: r.get(0)?,
            files: r.get(1)?,
            notes: r.get(2)?,
            notes_elsewhere: r.get(3)?,
        })
    })?)
}

/// 폴더를 모든 하위 폴더, 노트와 함께 지운다. 든 파일은 연결만 지우므로 파일 행과 태그,
/// 메모는 남는다. 밖의 다른 폴더에도 있는 노트는 거기에 남는다.
pub fn remove_folder(conn: &mut Connection, id: i64) -> Result<()> {
    let tx = begin(conn, id)?;
    let sql =
        format!("{INSIDE} DELETE FROM folder_notes WHERE folder_id IN inside RETURNING note_id");
    let taken_out = tx
        .prepare(&sql)?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for note in taken_out {
        remove_if_homeless(&tx, note)?;
    }
    // 폴더를 참조하는 표를 먼저 지운다. 폴더는 한 문장으로 지워야 상위와 하위의 순서를
    // 따지지 않는다.
    for target in ["folder_files WHERE folder_id", "folders WHERE id"] {
        tx.execute(&format!("{INSIDE} DELETE FROM {target} IN inside"), [id])?;
    }
    tx.commit()?;
    Ok(())
}

/// 폴더에 바로 든 파일과 노트. 각각 이름과 제목의 순서로 돌려준다.
pub fn contents(conn: &Connection, folder_id: i64) -> Result<Contents> {
    // 같은 시점의 DB에서 읽는다. 읽기만 하므로 커밋하지 않는다.
    let tx = conn.unchecked_transaction()?;
    check_folder(&tx, folder_id)?;
    let mut stmt = tx.prepare(
        "SELECT f.id, f.name, f.path, f.size, f.modified_ms, f.missing
         FROM folder_files l JOIN files f ON f.id = l.file_id
         WHERE l.folder_id = ?1 ORDER BY f.name_key, f.id",
    )?;
    let files = stmt.query_map([folder_id], file_row)?;
    let files = files.collect::<rusqlite::Result<_>>()?;
    let mut stmt = tx.prepare(
        "SELECT n.id, n.title FROM folder_notes l JOIN notes n ON n.id = l.note_id
         WHERE l.folder_id = ?1",
    )?;
    let notes = stmt.query_map([folder_id], |r| {
        Ok(NoteTitle {
            id: r.get(0)?,
            title: r.get(1)?,
        })
    })?;
    let mut notes = notes.collect::<rusqlite::Result<Vec<_>>>()?;
    notes.sort_by_cached_key(|n| (search_key(&n.title), n.id));
    Ok(Contents { files, notes })
}

/// 파일들을 폴더에 넣는다. 원본은 목록 정보만 읽고 그대로 둔다. 이미 든 파일은 그대로 두고,
/// 목록에 있는 파일이면 그 행을 써서 태그와 메모가 이어진다.
/// 폴더나 링크, 확인할 수 없는 것이 하나라도 있으면 아무것도 넣지 않는다.
pub fn add_files(conn: &mut Connection, folder_id: i64, paths: &[PathBuf]) -> Result<()> {
    // 느린 드라이브일 수 있으므로 파일을 보는 동안에는 DB를 잠그지 않는다.
    let files = paths
        .iter()
        .map(|p| look_up(p))
        .collect::<Result<Vec<_>>>()?;
    let tx = begin(conn, folder_id)?;
    link_files(&tx, folder_id, &files, cfg!(windows))?;
    tx.commit()?;
    Ok(())
}

/// 파일을 열지 않고 목록 정보만 읽는다.
fn look_up(path: &Path) -> Result<FileEntry> {
    if path.to_str().is_none() {
        return Err(Error::NonUnicodePath);
    }
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Error::NotAbsolute);
    }
    // 겹친 구분자나 `.`이 있어도 훑기가 만드는 경로와 글자까지 같게 한다.
    let path: PathBuf = path.components().collect();
    let text = |s: &OsStr| s.to_str().map(str::to_owned).ok_or(Error::NonUnicodePath);
    // 드라이브 자체에는 이름이 없다.
    let name = text(path.file_name().ok_or(Error::NotAFile)?)?;
    let entry = find_entry(&path)?;
    if entry.is_folder || entry.is_link {
        return Err(Error::NotAFile);
    }
    Ok(FileEntry {
        path: text(path.as_os_str())?,
        name,
        size: i64::try_from(entry.size).unwrap_or(i64::MAX),
        modified_ms: entry.modified_ms,
        online_only: is_online_only(entry.attributes),
        file_id: None,
    })
}

/// `ignore_case`면 대소문자만 다른 경로도 같은 파일로 본다.
fn link_files(
    conn: &Connection,
    folder_id: i64,
    files: &[FileEntry],
    ignore_case: bool,
) -> Result<()> {
    let active = roots::list(conn)?;
    // 검색 키가 같은 경로들. 파일마다 표를 모두 읽지 않도록 한 번에 모은다.
    let mut similar: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    if ignore_case {
        for file in files {
            similar.entry(search_key(&file.path)).or_default();
        }
        let mut stmt = conn.prepare("SELECT path_key, id, path FROM files")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(group) = similar.get_mut(&row.get::<_, String>(0)?) {
                group.push((row.get(1)?, row.get(2)?));
            }
        }
    }
    let mut same_path = conn.prepare("SELECT id FROM files WHERE path = ?1")?;
    // 방금 그 자리에서 보았다.
    let mut found = conn.prepare("UPDATE files SET missing = 0 WHERE id = ?1 AND missing = 1")?;
    let mut insert = conn.prepare(
        "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut link = conn.prepare(
        "INSERT INTO folder_files (folder_id, file_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
    )?;
    for file in files {
        let path = Path::new(&file.path);
        let path_key = search_key(&file.path);
        let mut id = same_path.query_row([&file.path], |r| r.get(0)).optional()?;
        if id.is_none()
            && let Some(group) = similar.get(&path_key)
        {
            // 검색 키는 정규화 형태까지 무시하므로 경로로 다시 비교한다. 다시 훑기와 같이
            // 후보가 여럿이면 잇지 않는다.
            let mut same = group.iter().filter(|(_, other)| {
                let other = Path::new(other);
                roots::is_within(path, other, true) && roots::is_within(other, path, true)
            });
            if let (Some((only, _)), None) = (same.next(), same.next()) {
                id = Some(*only);
            }
        }
        let id = match id {
            Some(id) => {
                found.execute([id])?;
                id
            }
            None => {
                let root = active
                    .iter()
                    .find(|root| roots::within(path, Path::new(&root.path)));
                let root_id = match root {
                    Some(root) => root.id,
                    None => hidden_root(conn)?,
                };
                let name_key = search_key(&file.name);
                insert.execute(params![
                    root_id,
                    file.path,
                    file.name,
                    name_key,
                    path_key,
                    file.size,
                    file.modified_ms
                ])?;
                let id = conn.last_insert_rowid();
                if let Some(group) = similar.get_mut(&path_key) {
                    group.push((id, file.path.clone()));
                }
                id
            }
        };
        link.execute([folder_id, id])?;
    }
    Ok(())
}

/// 등록한 폴더 밖의 파일이 속하는 행. 경로가 비어 있고 켜지 않으므로 등록된 폴더로 보이지
/// 않는다. 나중에 등록한 폴더 안의 파일은 `roots::add`가 넘겨받는다.
fn hidden_root(conn: &Connection) -> Result<i64> {
    conn.execute(
        "INSERT INTO roots (path, active) VALUES ('', 0) ON CONFLICT DO NOTHING",
        [],
    )?;
    Ok(conn.query_row("SELECT id FROM roots WHERE path = ''", [], |r| r.get(0))?)
}

/// 폴더에서 파일을 뺀다. 연결만 지운다. 들어 있지 않으면 그대로 둔다.
pub fn remove_file(conn: &mut Connection, folder_id: i64, file_id: i64) -> Result<()> {
    let tx = begin(conn, folder_id)?;
    take(&tx, Item::File(file_id), folder_id)?;
    tx.commit()?;
    Ok(())
}

/// 본문이 빈 노트를 만들고 번호를 돌려준다. 제목의 앞뒤 공백은 뺀다.
pub fn add_note(conn: &mut Connection, folder_id: i64, title: &str) -> Result<i64> {
    let title = one_line(title).ok_or(Error::InvalidName)?;
    let tx = begin(conn, folder_id)?;
    tx.execute("INSERT INTO notes (title) VALUES (?1)", [title])?;
    let id = tx.last_insert_rowid();
    put(&tx, Item::Note(id), folder_id)?;
    tx.commit()?;
    Ok(id)
}

/// 노트와 파일을 `to` 폴더에도 둔다. 지금 어느 폴더에 있는지는 묻지 않는다. 폴더는 복사할 수
/// 없다. 하나라도 할 수 없으면 아무것도 바꾸지 않는다.
pub fn copy_items(conn: &mut Connection, items: &[Item], to: i64) -> Result<Placed> {
    let tx = begin(conn, to)?;
    let mut placed = Placed::default();
    for item in distinct(items) {
        match item {
            Item::Folder(_) => return Err(Error::CannotCopyFolder),
            Item::Note(id) => check_note(&tx, id)?,
            Item::File(id) => drop(file(&tx, id)?),
        }
        placed.count(item, put(&tx, item, to)?);
    }
    tx.commit()?;
    Ok(placed)
}

/// 항목들을 `from`에서 `to`로 옮긴다. `None`은 맨 위이고 폴더만 둘 수 있다. `to`에 이미 있는
/// 노트와 파일은 `from`에서만 뺀다. 두 곳이 같으면 아무것도 바꾸지 않는다.
/// `from`에 없는 항목처럼 할 수 없는 것이 하나라도 있으면 아무것도 바꾸지 않는다.
pub fn move_items(
    conn: &mut Connection,
    items: &[Item],
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Placed> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for folder in [from, to].into_iter().flatten() {
        check_folder(&tx, folder)?;
    }
    let above = above(&tx, to)?;
    let mut placed = Placed::default();
    for item in distinct(items) {
        if !is_in(&tx, item, from)? {
            return Err(item.not_found());
        }
        let added = match (item, from, to) {
            (Item::Folder(id), ..) => {
                if above.contains(&id) {
                    return Err(Error::FolderIntoItself);
                }
                if from != to {
                    tx.prepare_cached("UPDATE folders SET parent_id = ?2 WHERE id = ?1")?
                        .execute((id, to))?;
                }
                from != to
            }
            (_, Some(from), Some(to)) => {
                let added = put(&tx, item, to)?;
                if from != to {
                    take(&tx, item, from)?;
                }
                added
            }
            _ => return Err(Error::OnlyFoldersAtTop),
        };
        placed.count(item, added);
    }
    tx.commit()?;
    Ok(placed)
}

/// 항목마다 지금 `folder`에 바로 있는지. `None`은 맨 위다.
pub fn items_in(conn: &Connection, items: &[Item], folder: Option<i64>) -> Result<Vec<bool>> {
    items
        .iter()
        .map(|item| is_in(conn, *item, folder))
        .collect()
}

/// 항목마다 아직 목록에 있는지. 어느 폴더에 있는지는 묻지 않는다.
pub fn items_anywhere(conn: &Connection, items: &[Item]) -> Result<Vec<bool>> {
    let exists = |item: &Item| {
        let found = match *item {
            Item::Folder(id) => check_folder(conn, id),
            Item::Note(id) => check_note(conn, id),
            Item::File(id) => file(conn, id).map(drop),
        };
        match found {
            Ok(()) => Ok(true),
            Err(Error::FolderNotFound(_) | Error::NoteNotFound(_) | Error::FileNotFound(_)) => {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    };
    items.iter().map(exists).collect()
}

/// 같은 항목은 한 번만, 받은 순서로 돌려준다.
fn distinct(items: &[Item]) -> impl Iterator<Item = Item> {
    let mut seen = HashSet::new();
    items.iter().copied().filter(move |item| seen.insert(*item))
}

/// 폴더 자신과 모든 상위 폴더. 이 가운데 하나를 `folder` 안으로 옮기면 폴더가 자기 안에 든다.
fn above(conn: &Connection, folder: Option<i64>) -> Result<HashSet<i64>> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE above (id) AS (
             SELECT ?1 UNION SELECT f.parent_id FROM folders f JOIN above a ON f.id = a.id)
         SELECT id FROM above WHERE id IS NOT NULL",
    )?;
    let ids = stmt.query_map([folder], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// 항목이 그 폴더에 바로 있는지. `None`은 맨 위다.
fn is_in(conn: &Connection, item: Item, folder: Option<i64>) -> Result<bool> {
    let (sql, id) = match item {
        Item::Folder(id) => (
            "SELECT 1 FROM folders WHERE parent_id IS ?1 AND id = ?2",
            id,
        ),
        Item::Note(id) => (
            "SELECT 1 FROM folder_notes WHERE folder_id = ?1 AND note_id = ?2",
            id,
        ),
        Item::File(id) => (
            "SELECT 1 FROM folder_files WHERE folder_id = ?1 AND file_id = ?2",
            id,
        ),
    };
    let mut stmt = conn.prepare_cached(sql)?;
    Ok(stmt.query((folder, id))?.next()?.is_some())
}

/// 노트나 파일을 폴더에 둔다. 이미 있으면 `false`를 돌려준다.
fn put(conn: &Connection, item: Item, folder_id: i64) -> Result<bool> {
    let (sql, id) = match item {
        Item::Folder(_) => return Err(Error::CannotCopyFolder),
        Item::Note(id) => (
            "INSERT INTO folder_notes (folder_id, note_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            id,
        ),
        Item::File(id) => (
            "INSERT INTO folder_files (folder_id, file_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            id,
        ),
    };
    Ok(conn.prepare_cached(sql)?.execute([folder_id, id])? > 0)
}

/// 노트나 파일의 자리만 없앤다. 그 폴더에 없었으면 `false`를 돌려준다.
fn take(conn: &Connection, item: Item, folder_id: i64) -> Result<bool> {
    let (sql, id) = match item {
        Item::Folder(_) => return Ok(false),
        Item::Note(id) => (
            "DELETE FROM folder_notes WHERE folder_id = ?1 AND note_id = ?2",
            id,
        ),
        Item::File(id) => (
            "DELETE FROM folder_files WHERE folder_id = ?1 AND file_id = ?2",
            id,
        ),
    };
    Ok(conn.prepare_cached(sql)?.execute([folder_id, id])? > 0)
}

/// 폴더에 있는 노트가 그 밖에 몇 개의 폴더에 더 있는지.
pub fn other_folders(conn: &Connection, id: i64, folder_id: i64) -> Result<u32> {
    let sql = "SELECT count(*) - 1 FROM folder_notes
               WHERE note_id = ?1 HAVING max(folder_id = ?2)";
    let others = conn.query_row(sql, [id, folder_id], |r| r.get(0));
    others.optional()?.ok_or(Error::NoteNotFound(id))
}

pub fn note(conn: &Connection, id: i64) -> Result<Note> {
    let sql = "SELECT id, title, body FROM notes WHERE id = ?1";
    let note = conn.query_row(sql, [id], |r| {
        Ok(Note {
            id: r.get(0)?,
            title: r.get(1)?,
            body: r.get(2)?,
        })
    });
    note.optional()?.ok_or(Error::NoteNotFound(id))
}

/// 노트의 제목과 본문을 저장한다. 제목의 앞뒤 공백은 빼고 본문은 적은 그대로 둔다.
/// `old`는 화면이 마지막으로 읽었거나 저장한 제목과 본문이다. `annotate::set_memo`처럼 지금
/// 내용이 `old`와 다르면 저장하지 않고 `NoteChanged`를 낸다.
pub fn set_note(conn: &Connection, id: i64, old: (&str, &str), new: (&str, &str)) -> Result<()> {
    let title = one_line(new.0).ok_or(Error::InvalidName)?;
    let sql = "UPDATE notes SET title = ?4, body = ?5 WHERE id = ?1 AND title = ?2 AND body = ?3";
    if conn.execute(sql, (id, old.0, old.1, title, new.1))? == 0 {
        note(conn, id)?;
        return Err(Error::NoteChanged);
    }
    Ok(())
}

/// 폴더에서 노트를 지운다. 다른 폴더에도 있으면 거기에는 남기고 `false`를 돌려준다. 없으면 노트의
/// 내용까지 지우고 `true`를 돌려준다.
pub fn remove_note(conn: &mut Connection, id: i64, folder_id: i64) -> Result<bool> {
    let tx = begin(conn, folder_id)?;
    if !take(&tx, Item::Note(id), folder_id)? {
        return Err(Error::NoteNotFound(id));
    }
    let deleted = remove_if_homeless(&tx, id)?;
    tx.commit()?;
    Ok(deleted)
}

fn check_note(conn: &Connection, id: i64) -> Result<()> {
    let mut stmt = conn.prepare_cached("SELECT 1 FROM notes WHERE id = ?1")?;
    match stmt.query([id])?.next()? {
        Some(_) => Ok(()),
        None => Err(Error::NoteNotFound(id)),
    }
}

/// 어느 폴더에도 없는 노트면 지우고 `true`를 돌려준다.
fn remove_if_homeless(conn: &Connection, id: i64) -> Result<bool> {
    let sql = "DELETE FROM notes WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM folder_notes WHERE note_id = ?1)";
    Ok(conn.execute(sql, [id])? > 0)
}

/// `annotate`와 같은 이유로 폴더를 확인하기 전에 쓰기 잠금부터 잡는다.
fn begin(conn: &mut Connection, folder_id: i64) -> Result<Transaction<'_>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_folder(&tx, folder_id)?;
    Ok(tx)
}

fn check_folder(conn: &Connection, id: i64) -> Result<()> {
    let sql = "SELECT EXISTS (SELECT 1 FROM folders WHERE id = ?1)";
    if conn.query_row(sql, [id], |r| r.get(0))? {
        Ok(())
    } else {
        Err(Error::FolderNotFound(id))
    }
}
