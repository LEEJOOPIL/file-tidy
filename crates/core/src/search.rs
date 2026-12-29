//! 이름, 경로, 태그, 메모로 파일 찾기. DB만 읽고 파일 내용은 검색하지 않는다.

use std::collections::{BinaryHeap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, Statement};

use crate::{Error, Result, text::search_key};

/// 찾은 파일 하나. 이름과 경로는 저장된 원래 철자다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub id: i64,
    pub name: String,
    /// 사용자가 붙인, 앱에서만 보이는 이름.
    pub label: Option<String>,
    pub path: String,
    pub size: i64,
    /// 유닉스 시각(밀리초).
    pub modified_ms: i64,
    /// 마지막으로 훑을 때 그 자리에 없던 파일.
    pub missing: bool,
}

/// 검색 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// `limit`과 관계없이 조건에 맞는 파일의 수.
    pub total: usize,
    pub files: Vec<FileRow>,
}

/// 파일 `f`에서 `file_row`가 읽는 열.
pub(crate) const COLUMNS: &str = "f.id, f.name, f.path, f.size, f.modified_ms, f.missing,
    (SELECT name FROM file_labels WHERE file_id = f.id)";

/// 파일 `f`를 화면에 보이는 이름으로 늘어놓을 때의 키.
pub(crate) const SHOWN_KEY: &str =
    "ifnull((SELECT name_key FROM file_labels WHERE file_id = f.id), f.name_key)";

/// 화면에 보이는 파일 `f`의 조건. 등록된 폴더의 파일이거나 정리용 폴더에 든 파일이다.
/// 파일마다 하위 쿼리를 돌리지 않도록 `IN`으로 쓴다.
pub(crate) const VISIBLE: &str = "(f.root_id IN (SELECT id FROM roots WHERE active = 1)
    OR f.id IN (SELECT file_id FROM folder_files))";

/// 등록된 폴더와 정리용 폴더에서 파일을 찾는다. 사라진 파일을 맨 뒤에 두고 이름 순서로
/// `limit`개까지 돌려준다.
///
/// `query`를 공백으로 나눈 단어가 모두 경로(이름 포함), 앱에서 붙인 이름, 태그, 메모 중 어딘가에 들어 있어야
/// 한다. 단어마다 다른 곳에 있어도 된다. 단어가 없으면 모든 파일이 맞는다.
/// `tags`는 이름 전체가 같은 태그가 모두 달린 파일만 남긴다. 없는 태그면 결과도 없다.
pub fn search(conn: &Connection, query: &str, tags: &[String], limit: usize) -> Result<Found> {
    // 태그, 파일, 상세 정보를 같은 시점의 DB에서 읽는다. 읽기만 하므로 커밋하지 않는다.
    let tx = conn.unchecked_transaction()?;

    let mut stmt = tx.prepare(
        "SELECT ft.file_id FROM file_tags ft JOIN tags t ON t.id = ft.tag_id
         WHERE instr(t.name_key, ?1) > 0",
    )?;
    // 단어와, 그 단어가 든 태그를 단 파일.
    let mut words = Vec::new();
    for word in query.split_whitespace() {
        let word = search_key(word);
        let tagged = file_ids(&mut stmt, &word)?;
        words.push((word, tagged));
    }
    let mut stmt = tx.prepare(
        "SELECT ft.file_id FROM file_tags ft JOIN tags t ON t.id = ft.tag_id
         WHERE t.name_key = ?1",
    )?;
    let mut filters = Vec::new();
    for tag in tags {
        filters.push(file_ids(&mut stmt, &search_key(tag.trim()))?);
    }

    let mut stmt = tx.prepare(&format!(
        "SELECT f.id, f.missing, f.name_key, f.path_key, f.memo, l.name_key
         FROM files f LEFT JOIN file_labels l ON l.file_id = f.id WHERE {VISIBLE}"
    ))?;
    let mut rows = stmt.query([])?;
    let mut total = 0;
    // 가장 뒤에 올 파일이 맨 위에 있어, `limit`을 넘으면 그 파일부터 버린다.
    let mut first: BinaryHeap<(bool, String, i64)> = BinaryHeap::new();
    'rows: while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        if !filters.iter().all(|tagged| tagged.contains(&id)) {
            continue;
        }
        let text = |i| -> rusqlite::Result<&str> { Ok(row.get_ref(i)?.as_str()?) };
        let path = text(3)?;
        let label = row
            .get_ref(5)?
            .as_str_or_null()
            .map_err(rusqlite::Error::from)?;
        // 메모의 검색 키는 DB에 없다. 만드는 데 오래 걸리므로 필요할 때 한 번만 만든다.
        let mut memo = None;
        for (word, tagged) in &words {
            if path.contains(word)
                || label.is_some_and(|label| label.contains(word))
                || tagged.contains(&id)
            {
                continue;
            }
            if memo.is_none() {
                memo = Some(memo_key(text(4)?));
            }
            if !memo.as_ref().is_some_and(|memo| memo.contains(word)) {
                continue 'rows;
            }
        }
        total += 1;
        first.push((
            row.get(1)?,
            label.map_or_else(|| text(2), Ok)?.to_owned(),
            id,
        ));
        if first.len() > limit {
            first.pop();
        }
    }

    let mut stmt = tx.prepare(&format!("SELECT {COLUMNS} FROM files f WHERE f.id = ?1"))?;
    let mut files = Vec::with_capacity(first.len());
    for (_, _, id) in first.into_sorted_vec() {
        files.push(stmt.query_row([id], file_row)?);
    }
    Ok(Found { total, files })
}

/// 번호로 파일 하나를 찾는다. 등록을 뺀 폴더의 파일은 정리용 폴더에 들어 있지 않으면 없는
/// 번호와 같이 `FileNotFound`다. 마지막으로 훑을 때 사라진 파일은 `missing`을 켜서 돌려준다.
pub fn file(conn: &Connection, id: i64) -> Result<FileRow> {
    let sql = format!("SELECT {COLUMNS} FROM files f WHERE f.id = ?1 AND {VISIBLE}");
    let row = conn.query_row(&sql, [id], file_row).optional()?;
    row.ok_or(Error::FileNotFound(id))
}

/// 맨 앞의 열이 `COLUMNS`여야 한다.
pub(crate) fn file_row(row: &Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        size: row.get(3)?,
        modified_ms: row.get(4)?,
        missing: row.get(5)?,
        label: row.get(6)?,
    })
}

fn file_ids(stmt: &mut Statement<'_>, key: &str) -> Result<HashSet<i64>> {
    let ids = stmt.query_map([key], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// `search_key(memo)`와 같다. ASCII와 완성형 한글은 정규화해도 그대로이므로
/// 이런 글자만 있으면 소문자로만 바꿔 시간을 줄인다.
fn memo_key(memo: &str) -> String {
    let is_simple = |c: char| c.is_ascii() || ('가'..='힣').contains(&c);
    if memo.chars().all(is_simple) {
        memo.to_ascii_lowercase()
    } else {
        search_key(memo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memo_key_is_the_search_key() {
        let simple = || ('\0'..='\x7f').chain('가'..='힣');
        // 앞뒤 글자와 합쳐지지 않는지도 보려고 받침 있는 글자와 없는 글자 사이에 넣는다.
        for c in simple() {
            for text in [format!("{c}"), format!("가{c}각"), format!("Z{c}{c}a")] {
                assert_eq!(memo_key(&text), search_key(&text), "{text:?}");
            }
        }
        let all: String = simple().collect();
        assert_eq!(memo_key(&all), search_key(&all));
        // 범위 바로 바깥의 글자와, 앞의 글자에 합쳐지는 글자.
        for c in [
            '\u{80}', '\u{abff}', '\u{d7a4}', '\u{11a8}', '\u{1161}', '\u{301}', 'Σ', 'É',
            '\u{212a}',
        ] {
            for text in [format!("{c}"), format!("가{c}"), format!("e{c}Z")] {
                assert_eq!(memo_key(&text), search_key(&text), "{text:?}");
            }
        }
        assert_eq!(memo_key(""), "");
    }
}
