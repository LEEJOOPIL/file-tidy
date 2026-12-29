//! 옮기거나 이름을 바꾼 파일을 태그, 메모, 정리용 폴더의 자리와 다시 잇는다. 이름, 크기, 수정
//! 시각처럼 훑을 때 읽어 둔 것만 비교하고 디스크는 보지 않는다. 같은 파일인지는 확실하지
//! 않으므로 후보만 찾고, 사용자가 고른 것만 잇는다.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use rusqlite::{
    Connection, OptionalExtension, Row, TransactionBehavior, params, params_from_iter, types::Value,
};

use crate::{
    Error, Result,
    search::{COLUMNS, FileRow, file_row},
};

/// FAT은 수정 시각을 2초 단위로 저장한다.
const SAME_TIME_MS: u64 = 2_000;
/// 사라진 파일 하나에 보이는 후보의 수.
pub const MAX_CANDIDATES: usize = 20;

/// 무엇이 같은지. 앞에 있을수록 같은 파일일 가능성이 크다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    /// 이름, 크기, 수정 시각이 같다.
    Same,
    /// 크기, 수정 시각, 확장자는 같고 이름이 다르다.
    Renamed,
    /// 이름만 같다. 확실하지 않다.
    NameOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub file: FileRow,
    pub kind: Match,
    /// 태그나 메모, 앱에서 붙인 이름이 있거나 정리용 폴더에 들어 있어, 이으려면 합쳐야 한다.
    pub has_items: bool,
}

/// 사라진 파일과 그 후보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    pub file: FileRow,
    /// 같은 파일일 가능성이 큰 순서로 `MAX_CANDIDATES`개까지.
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// 후보가 있는 사라진 파일의 수.
    pub total: usize,
    pub lost: Vec<Lost>,
    /// `lost` 가운데 후보가 하나뿐이고 이름, 크기, 시각이 모두 같아 한꺼번에 이어도 되는 옛 번호와
    /// 새 번호.
    pub sure: Vec<(i64, i64)>,
    /// 등록하지 않은 폴더의 파일이라 정말 없는지 훑어서 알 수 없는 것의 번호와 경로.
    pub unchecked: Vec<(i64, String)>,
}

struct Entry {
    file: FileRow,
    name_key: String,
    has_items: bool,
    registered: bool,
}

/// `COLUMNS` 다음에 읽는 열. `f`는 파일이다.
const ENTRY: &str = "f.name_key,
        f.memo <> '' OR f.id IN (SELECT file_id FROM file_tags)
                     OR f.id IN (SELECT file_id FROM folder_files)
                     OR f.id IN (SELECT file_id FROM file_labels) AS has_items,
        f.root_id IN (SELECT id FROM roots WHERE active = 1) AS registered
    FROM files f";

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        file: file_row(row)?,
        name_key: row.get(7)?,
        has_items: row.get(8)?,
        registered: row.get(9)?,
    })
}

impl Entry {
    /// 이어 줄 것이 있는데 제자리에 없거나, 없는지 훑어서 알 수 없는 파일.
    fn is_lost(&self) -> bool {
        self.has_items && (self.file.missing || !self.registered)
    }

    /// 마지막으로 훑을 때 등록한 폴더에 있던 파일.
    fn is_found(&self) -> bool {
        self.registered && !self.file.missing
    }

    fn matches(&self, new: &Entry) -> Option<Match> {
        let (a, b) = (&self.file, &new.file);
        let same_content =
            a.size == b.size && a.modified_ms.abs_diff(b.modified_ms) <= SAME_TIME_MS;
        if self.name_key == new.name_key {
            return Some(if same_content {
                Match::Same
            } else {
                Match::NameOnly
            });
        }
        // 빈 파일끼리는 시각만 같은 셈이라 보지 않는다.
        let renamed = same_content && a.size > 0;
        (renamed && extension(&self.name_key) == extension(&new.name_key)).then_some(Match::Renamed)
    }
}

fn extension(name_key: &str) -> Option<&str> {
    name_key.rsplit_once('.').map(|(_, extension)| extension)
}

/// 사라진 파일 중 후보가 있는 것을 확실한 것부터 `limit`개까지 찾는다. `present`는 `unchecked`로 받은 것 중
/// 원본이 아직 제자리에 있는 파일이고, 찾지 않는다.
pub fn find(conn: &Connection, present: &HashSet<i64>, limit: usize) -> Result<Found> {
    // 같은 시점의 DB에서 읽는다. 읽기만 하므로 커밋하지 않는다.
    let tx = conn.unchecked_transaction()?;
    let sql = format!(
        "SELECT {COLUMNS}, {ENTRY} WHERE has_items AND (f.missing = 1 OR NOT registered) ORDER BY f.name_key, f.id"
    );
    let mut stmt = tx.prepare(&sql)?;
    let lost = stmt.query_map([], entry)?;
    let mut lost = lost.collect::<rusqlite::Result<Vec<_>>>()?;
    lost.retain(|old| !present.contains(&old.file.id));
    if lost.is_empty() {
        return Ok(Found::default());
    }
    let refused: HashSet<(i64, i64)> = tx
        .prepare("SELECT old_id, new_id FROM not_same")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;

    // 이름이나 크기가 맞는 새 파일만 남긴다. 파일이 많아도 한 번만 읽는다.
    let mut names: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut sizes: HashMap<i64, Vec<usize>> = HashMap::new();
    for old in &lost {
        names.entry(&old.name_key).or_default();
        sizes.entry(old.file.size).or_default();
    }
    let mut found = Vec::new();
    let mut stmt = tx.prepare(&format!(
        "SELECT {COLUMNS}, {ENTRY} WHERE f.missing = 0 AND registered"
    ))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let same_name = names.get_mut(row.get_ref(7)?.as_str().map_err(rusqlite::Error::from)?);
        let same_size = sizes.get_mut(&row.get(3)?);
        if same_name.is_none() && same_size.is_none() {
            continue;
        }
        for list in [same_name, same_size].into_iter().flatten() {
            list.push(found.len());
        }
        found.push(entry(row)?);
    }

    let candidates_of = |old: &Entry| -> Vec<(Match, &Entry)> {
        let same_name = names[old.name_key.as_str()].iter();
        let renamed = sizes[&old.file.size].iter();
        // 이름과 크기가 모두 같은 것은 이름 쪽에서 한 번만 센다.
        let renamed = renamed.filter(|&&i| found[i].name_key != old.name_key);
        same_name
            .chain(renamed)
            .map(|&i| &found[i])
            .filter(|new| !refused.contains(&(old.file.id, new.file.id)))
            .filter_map(|new| Some((old.matches(new)?, new)))
            .collect()
    };
    let mut result = Found::default();
    // 새 파일마다 그것을 후보로 둔 사라진 파일의 수.
    let mut wanted: HashMap<i64, usize> = HashMap::new();
    // 후보가 있는 사라진 파일과, 하나뿐인 확실한 후보의 번호.
    let mut asked: Vec<(&Entry, Option<i64>)> = Vec::new();
    for old in &lost {
        let candidates = candidates_of(old);
        if candidates.is_empty() {
            continue;
        }
        for (_, new) in &candidates {
            *wanted.entry(new.file.id).or_default() += 1;
        }
        let only = match candidates[..] {
            [(Match::Same, new)] if !new.has_items => Some(new.file.id),
            _ => None,
        };
        asked.push((old, only));
        if !old.registered && !old.file.missing {
            result.unchecked.push((old.file.id, old.file.path.clone()));
        }
    }
    result.total = asked.len();
    for (_, only) in &mut asked {
        *only = only.filter(|new| wanted[new] == 1);
    }
    // 확실한 것부터 보인다. 화면에 보이지 않는 짝은 한꺼번에 잇는 데 넣지 않는다.
    asked.sort_by_key(|(_, only)| only.is_none());
    for (old, only) in asked.into_iter().take(limit) {
        let mut candidates = candidates_of(old);
        candidates.sort_by_key(|(kind, new)| {
            let same_size = new.file.size == old.file.size;
            (*kind, Reverse(same_size), &new.file.path)
        });
        candidates.truncate(MAX_CANDIDATES);
        let candidates = candidates.into_iter().map(|(kind, new)| Candidate {
            file: new.file.clone(),
            kind,
            has_items: new.has_items,
        });
        result.lost.push(Lost {
            file: old.file.clone(),
            candidates: candidates.collect(),
        });
        result.sure.extend(only.map(|new| (old.file.id, new)));
    }
    Ok(result)
}

/// 옛 번호와 새 번호의 짝마다 같은 파일로 잇는다. 태그와 메모, 정리용 폴더의 자리가 있는 옛 행이
/// 새 위치를 넘겨받고, 새 행은 옛 위치에 사라진 파일로 남는다. 그래서 옛 위치에 파일이 다시
/// 생기면 태그가 없는 파일로 보인다.
///
/// 새 파일에도 태그나 메모, 자리가 있으면 `merge`일 때만 합친다. 그사이 목록이 바뀌어 더는
/// 후보가 아닌 짝이 하나라도 있으면 아무것도 잇지 않고 `FileNotFound`를 낸다.
pub fn link(conn: &mut Connection, pairs: &[(i64, i64)], merge: bool) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for &(old_id, new_id) in pairs {
        let changed = || Error::FileNotFound(old_id);
        let find = |id| {
            let sql = format!("SELECT {COLUMNS}, {ENTRY} WHERE f.id = ?1");
            tx.query_row(&sql, [id], entry).optional()
        };
        let old = find(old_id)?.ok_or_else(changed)?;
        let new = find(new_id)?.ok_or_else(changed)?;
        let refused = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM not_same WHERE old_id = ?1 AND new_id = ?2)",
            [old_id, new_id],
            |r| r.get(0),
        )?;
        let is_candidate = old.is_lost() && new.is_found() && old.matches(&new).is_some();
        if !is_candidate || refused || (new.has_items && !merge) {
            return Err(changed());
        }
        if new.has_items {
            move_items(&tx, new_id, old_id)?;
        }
        swap_places(&tx, old_id, new_id)?;
        // 다른 사라진 파일이 새 파일과 다르다고 한 답은 넘겨받은 행의 것이 된다.
        tx.execute(
            "INSERT INTO not_same (old_id, new_id)
             SELECT old_id, ?1 FROM not_same WHERE new_id = ?2 AND old_id <> ?1
             ON CONFLICT DO NOTHING",
            [old_id, new_id],
        )?;
        tx.execute("DELETE FROM not_same WHERE new_id = ?1", [new_id])?;
    }
    tx.commit()?;
    Ok(())
}

/// `from`의 태그, 메모, 앱에서 붙인 이름, 정리용 폴더의 자리를 `to`에 더하고 `from`에서 비운다.
/// 메모는 두 글을 모두 적은 그대로 남긴다. 이름은 하나만 쓸 수 있어 `to`의 것을 쓰고, `from`의
/// 이름은 메모에 적는다.
fn move_items(conn: &Connection, from: i64, to: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO file_tags (file_id, tag_id)
         SELECT ?2, tag_id FROM file_tags WHERE file_id = ?1 ON CONFLICT DO NOTHING",
        [from, to],
    )?;
    conn.execute(
        "INSERT INTO folder_files (folder_id, file_id)
         SELECT folder_id, ?2 FROM folder_files WHERE file_id = ?1 ON CONFLICT DO NOTHING",
        [from, to],
    )?;
    let memo = |id: i64| -> rusqlite::Result<String> {
        conn.query_row("SELECT memo FROM files WHERE id = ?1", [id], |r| r.get(0))
    };
    let label = |id: i64| -> rusqlite::Result<Option<String>> {
        let sql = "SELECT name FROM file_labels WHERE file_id = ?1";
        conn.query_row(sql, [id], |r| r.get(0)).optional()
    };
    let (added, kept) = (memo(from)?, memo(to)?);
    let mut memo = if added.is_empty() || added == kept {
        kept
    } else if kept.is_empty() {
        added
    } else {
        format!("{kept}\n\n[합친 파일의 메모]\n{added}")
    };
    match (label(from)?, label(to)?) {
        (Some(_), None) => {
            conn.execute(
                "UPDATE file_labels SET file_id = ?2 WHERE file_id = ?1",
                [from, to],
            )?;
        }
        (Some(added), Some(kept)) if added != kept => {
            if !memo.is_empty() {
                memo.push_str("\n\n");
            }
            memo.push_str(&format!("[합친 파일에 붙인 이름]\n{added}"));
        }
        _ => {}
    }
    conn.execute("DELETE FROM file_labels WHERE file_id = ?1", [from])?;
    conn.execute(
        "UPDATE files SET memo = ?2 WHERE id = ?1",
        params![to, memo],
    )?;
    conn.execute("UPDATE files SET memo = '' WHERE id = ?1", [from])?;
    conn.execute("DELETE FROM file_tags WHERE file_id = ?1", [from])?;
    conn.execute("DELETE FROM folder_files WHERE file_id = ?1", [from])?;
    Ok(())
}

/// 두 행의 위치와 목록 정보를 맞바꾸고, `new`는 사라진 것으로 표시한다.
fn swap_places(conn: &Connection, old: i64, new: i64) -> Result<()> {
    // SQLite는 줄마다 차례로 고치므로, 쓰기 전에 두 행의 값을 모두 읽어 둔다.
    let place = |id: i64| -> rusqlite::Result<Vec<Value>> {
        let sql = "SELECT path, root_id, name, name_key, path_key, size, modified_ms,
                          volume_serial, file_id FROM files WHERE id = ?1";
        conn.query_row(sql, [id], |r| (0..9).map(|i| r.get(i)).collect())
    };
    let (mut old_place, new_place) = (place(old)?, place(new)?);
    // 같은 파일의 ID가 떠난 자리에도 남으면, ID가 겹쳐 다음에 옮길 때 따라가지 못한다.
    if old_place[7..] == new_place[7..] {
        old_place[7..].fill(Value::Null);
    }
    // 경로는 겹칠 수 없으므로 하나를 먼저 비켜 둔다.
    conn.execute(
        "UPDATE files SET path = 'moving:' || id WHERE id = ?1",
        [new],
    )?;
    for (id, mut values, missing) in [(old, new_place, false), (new, old_place, true)] {
        values.extend([missing.into(), id.into()]);
        conn.execute(
            "UPDATE files SET path = ?1, root_id = ?2, name = ?3, name_key = ?4, path_key = ?5,
             size = ?6, modified_ms = ?7, volume_serial = ?8, file_id = ?9, missing = ?10
             WHERE id = ?11",
            params_from_iter(values),
        )?;
    }
    Ok(())
}

/// 사용자가 다른 파일이라고 답한 짝을 적어 다시 후보로 보이지 않게 한다.
pub fn refuse(conn: &mut Connection, old: i64, new: &[i64]) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for &id in new {
        for file in [old, id] {
            let sql = "SELECT EXISTS (SELECT 1 FROM files WHERE id = ?1)";
            if !tx.query_row(sql, [file], |r| r.get::<_, bool>(0))? {
                return Err(Error::FileNotFound(file));
            }
        }
        tx.execute(
            "INSERT INTO not_same (old_id, new_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            [old, id],
        )?;
    }
    tx.commit()?;
    Ok(())
}
