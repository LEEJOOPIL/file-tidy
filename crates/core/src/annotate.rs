//! 파일에 다는 태그와 메모, 앱에서만 보이는 이름. 프로그램의 DB에만 저장하고 사용자 파일은 건드리지 않는다.
//! 사라진 파일과 뺀 폴더의 파일도 다시 나타날 수 있으므로 똑같이 다룬다.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::{Error, Result, search::VISIBLE, text::search_key};

/// 태그를 단다. 이미 달려 있으면 그대로 둔다. 대소문자나 정규화 형태만 다른 태그는
/// 하나로 보고, 쓰는 파일이 있는 동안에는 처음 적은 철자를 유지한다.
pub fn add_tag(conn: &mut Connection, file_id: i64, name: &str) -> Result<()> {
    let name = one_line(name).ok_or(Error::InvalidTagName)?;
    let key = search_key(name);
    let tx = begin(conn, file_id)?;
    tx.execute(
        "INSERT INTO tags (name, name_key) VALUES (?1, ?2) ON CONFLICT (name_key) DO NOTHING",
        [name, &key],
    )?;
    tx.execute(
        "INSERT INTO file_tags (file_id, tag_id) SELECT ?1, id FROM tags WHERE name_key = ?2
         ON CONFLICT DO NOTHING",
        (file_id, &key),
    )?;
    tx.commit()?;
    Ok(())
}

/// 앞뒤 공백을 뺀 이름. 비었거나 한 줄로 보일 수 없으면 `None`이다.
pub(crate) fn one_line(name: &str) -> Option<&str> {
    let name = name.trim();
    let breaks_line = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    (!name.is_empty() && !name.contains(breaks_line)).then_some(name)
}

/// 태그를 뗀다. 달려 있지 않으면 그대로 둔다.
pub fn remove_tag(conn: &mut Connection, file_id: i64, name: &str) -> Result<()> {
    let key = search_key(name.trim());
    let tx = begin(conn, file_id)?;
    tx.execute(
        "DELETE FROM file_tags
         WHERE file_id = ?1 AND tag_id = (SELECT id FROM tags WHERE name_key = ?2)",
        (file_id, &key),
    )?;
    // 쓰지 않는 태그를 남겨 두면 나중에 다시 달 때 새로 적은 철자 대신 옛 철자가 나온다.
    tx.execute(
        "DELETE FROM tags WHERE name_key = ?1 AND id NOT IN (SELECT tag_id FROM file_tags)",
        [&key],
    )?;
    tx.commit()?;
    Ok(())
}

/// 파일에 달린 태그. 저장된 철자를 검색 키 순서로 돌려준다.
pub fn tags(conn: &Connection, file_id: i64) -> Result<Vec<String>> {
    check_file(conn, file_id)?;
    let mut stmt = conn.prepare(
        "SELECT t.name FROM file_tags ft JOIN tags t ON t.id = ft.tag_id
         WHERE ft.file_id = ?1 ORDER BY t.name_key",
    )?;
    let names = stmt.query_map([file_id], |r| r.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

/// 태그와, 검색에 나오는 파일 중 그 태그가 달린 것의 수.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub name: String,
    pub files: u32,
}

/// 등록된 폴더나 정리용 폴더의 파일에 달린 모든 태그. 검색과 똑같이 사라진 파일도 센다.
/// 저장된 철자를 검색 키 순서로 돌려준다.
pub fn all_tags(conn: &Connection) -> Result<Vec<TagCount>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.name, count(*) FROM file_tags ft
         JOIN tags t ON t.id = ft.tag_id
         JOIN files f ON f.id = ft.file_id
         WHERE {VISIBLE} GROUP BY t.id ORDER BY t.name_key"
    ))?;
    let tags = stmt.query_map([], |r| {
        Ok(TagCount {
            name: r.get(0)?,
            files: r.get(1)?,
        })
    })?;
    Ok(tags.collect::<rusqlite::Result<_>>()?)
}

/// 파일의 메모. 없으면 빈 문자열이다.
pub fn memo(conn: &Connection, file_id: i64) -> Result<String> {
    let sql = "SELECT memo FROM files WHERE id = ?1";
    let memo = conn.query_row(sql, [file_id], |r| r.get(0)).optional()?;
    memo.ok_or(Error::FileNotFound(file_id))
}

/// 메모를 적은 그대로 저장한다. 빈 문자열이면 메모를 비운다.
/// `old`는 화면이 마지막으로 읽었거나 저장한 메모다. 두 창에서 함께 고칠 때 먼저 저장한
/// 메모를 잃지 않도록, 지금 메모가 `old`와 다르면 저장하지 않고 `MemoChanged`를 낸다.
pub fn set_memo(conn: &Connection, file_id: i64, old: &str, new: &str) -> Result<()> {
    let sql = "UPDATE files SET memo = ?3 WHERE id = ?1 AND memo = ?2";
    if conn.execute(sql, (file_id, old, new))? == 0 {
        check_file(conn, file_id)?;
        return Err(Error::MemoChanged);
    }
    Ok(())
}

/// 앱에서만 보이는 이름을 붙인다. 앞뒤 공백은 빼고, 비어 있으면 붙인 이름을 없앤다. 원본의 이름은
/// 바꾸지 않으므로 다른 파일과 같은 이름이어도 된다.
pub fn set_label(conn: &mut Connection, file_id: i64, name: &str) -> Result<()> {
    let tx = begin(conn, file_id)?;
    if name.trim().is_empty() {
        tx.execute("DELETE FROM file_labels WHERE file_id = ?1", [file_id])?;
    } else {
        let name = one_line(name).ok_or(Error::InvalidName)?;
        tx.execute(
            "INSERT INTO file_labels (file_id, name, name_key) VALUES (?1, ?2, ?3)
             ON CONFLICT (file_id) DO UPDATE SET name = excluded.name, name_key = excluded.name_key",
            (file_id, name, search_key(name)),
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// 파일을 확인한 뒤에 쓰기 잠금을 잡으면, 그사이 다른 연결이 쓰고 있을 때
/// 기다리지 않고 바로 실패한다. 그래서 잠금부터 잡는다.
fn begin(conn: &mut Connection, file_id: i64) -> Result<Transaction<'_>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_file(&tx, file_id)?;
    Ok(tx)
}

fn check_file(conn: &Connection, id: i64) -> Result<()> {
    let sql = "SELECT EXISTS (SELECT 1 FROM files WHERE id = ?1)";
    if conn.query_row(sql, [id], |r| r.get(0))? {
        Ok(())
    } else {
        Err(Error::FileNotFound(id))
    }
}
