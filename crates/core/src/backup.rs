//! 태그와 메모의 백업. 둘은 DB 하나에만 있으므로 하루에 한 번 사본을 남긴다.

use std::{collections::HashSet, fs, path::Path};

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior,
    backup::{Backup, StepResult},
    ffi,
};

use crate::{Error, Result, db};

/// 백업한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Made,
    /// 오늘 만든 사본이 이미 있다.
    AlreadyMade,
    /// 사본의 태그와 메모 `total`개 중 절반이 넘는 `lost`개가 지금 DB에 없어서
    /// 사본을 그대로 두었다.
    Kept {
        lost: usize,
        total: usize,
    },
}

/// 오늘 만든 사본이 없으면 지금 DB의 내용으로 사본을 만들거나 바꾼다.
/// 실패하면 이전 사본이 그대로 남는다.
pub fn daily(conn: &Connection, copy: &Path) -> Result<Outcome> {
    let (mut to, has_data) = open_copy(conn, copy)?;
    let today = today(conn)?;
    // 비교하고 검사한 내용이 그대로 복사되도록 한 시점의 DB를 읽는다.
    let from = conn.unchecked_transaction()?;
    if has_data {
        let (saved, now) = (annotations(&to)?, annotations(&from)?);
        let (lost, total) = (saved.difference(&now).count(), saved.len());
        // 잃은 것은 되도록 빨리 알려야 하므로 오늘 만든 사본이어도 먼저 비교한다.
        if lost * 2 > total {
            return Ok(Outcome::Kept { lost, total });
        }
        if day(&to)?.as_ref() == Some(&today) {
            return Ok(Outcome::AlreadyMade);
        }
    }
    write(&from, &mut to, &today)?;
    Ok(Outcome::Made)
}

/// 사본을 비교하지 않고 지금 DB의 내용으로 바꾼다. `Kept`를 본 사용자가 고른 경우에만 쓴다.
/// 손상되어 비교할 수 없는 사본도 바꾼다.
pub fn replace(conn: &Connection, copy: &Path) -> Result<()> {
    let (mut to, _) = open_copy(conn, copy)?;
    let today = today(conn)?;
    let from = conn.unchecked_transaction()?;
    write(&from, &mut to, &today)
}

/// 태그와 메모가 없는 DB를 사본의 내용으로 되돌린다. 하나라도 있으면 거부한다.
/// 폴더와 파일 목록도 사본의 것으로 바뀌므로, 사본을 만든 뒤에 등록한 폴더는 다시
/// 등록해야 한다. 실패하면 지금 DB는 그대로다.
pub fn restore(conn: &mut Connection, copy: &Path) -> Result<()> {
    refuse_same_file(conn, copy)?;
    let path = copy.to_str().ok_or(Error::NonUnicodePath)?;
    if !db::has_content(copy)? {
        return Err(Error::NoBackup);
    }
    // ATTACH는 다른 프로그램의 파일도 받아들이므로 따로 열어 먼저 확인한다.
    let (from, version) = db::connect(copy, OpenFlags::empty())?;
    if version == 0 {
        return Err(Error::NoBackup);
    }
    check_content(&from)?;
    drop(from);

    conn.execute("ATTACH ?1 AS copy", [path])?;
    let moved = move_rows(conn);
    // 붙은 채로 두면 이 연결로는 다시 복구할 수 없다.
    let detached = conn.execute_batch("DETACH copy");
    moved?;
    Ok(detached?)
}

fn move_rows(conn: &mut Connection) -> Result<()> {
    // 확인한 뒤에 다른 연결이 태그를 달지 못하게 쓰기 잠금부터 잡는다.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !annotations(&tx)?.is_empty() {
        return Err(Error::HasAnnotations);
    }
    // 참조하는 표를 먼저 비우고 나중에 채운다.
    tx.execute_batch(
        "DELETE FROM main.file_tags;
         DELETE FROM main.tags;
         DELETE FROM main.files;
         DELETE FROM main.roots;
         INSERT INTO main.roots SELECT * FROM copy.roots;
         INSERT INTO main.files SELECT * FROM copy.files;
         INSERT INTO main.tags SELECT * FROM copy.tags;
         INSERT INTO main.file_tags SELECT * FROM copy.file_tags;",
    )?;
    tx.commit()?;
    Ok(())
}

/// 백업할 사본을 열고 내용이 있는지 함께 돌려준다. 없으면 만든다.
fn open_copy(conn: &Connection, copy: &Path) -> Result<(Connection, bool)> {
    refuse_same_file(conn, copy)?;
    db::has_content(copy)?;
    let (to, version) = db::connect(copy, OpenFlags::SQLITE_OPEN_CREATE)?;
    // 첫 백업이 중단된 사본은 여는 동안 0바이트로 돌아가므로 연 다음에 크기를 본다.
    let pages: i64 = to.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    if version == 0 && pages > 0 {
        return Err(Error::ForeignDatabase);
    }
    Ok((to, version > 0))
}

fn refuse_same_file(conn: &Connection, copy: &Path) -> Result<()> {
    // 아직 없는 사본은 DB와 같은 파일일 수 없다.
    if let (Some(db), Ok(copy)) = (conn.path(), fs::canonicalize(copy))
        && fs::canonicalize(db)? == copy
    {
        return Err(Error::BackupIsDatabase);
    }
    Ok(())
}

fn today(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?)
}

/// 파일마다 달린 태그의 키와, 메모가 있으면 `None`. 철자나 메모를 고친 것은 잃은 것이 아니다.
fn annotations(conn: &Connection) -> Result<HashSet<(i64, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT ft.file_id, t.name_key FROM file_tags ft JOIN tags t ON t.id = ft.tag_id
         UNION ALL SELECT id, NULL FROM files WHERE memo <> ''",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 사본을 만든 날. 날짜를 쓰기 전에 중단되었으면 없다.
fn day(copy: &Connection) -> Result<Option<String>> {
    let sql = "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'backup')";
    if !copy.query_row(sql, [], |r| r.get(0))? {
        return Ok(None);
    }
    let day = copy.query_row("SELECT day FROM backup", [], |r| r.get(0));
    Ok(day.optional()?)
}

fn write(from: &Connection, to: &mut Connection, today: &str) -> Result<()> {
    check_content(from)?;
    // 사본에 바로 쓰지만 한 트랜잭션이라, 실패하거나 강제 종료되면 이전 내용으로 돌아간다.
    if Backup::new(from, to)?.step(-1)? != StepResult::Done {
        let busy = ffi::Error::new(ffi::SQLITE_BUSY);
        return Err(rusqlite::Error::SqliteFailure(busy, None).into());
    }
    let tx = to.transaction()?;
    // 사용자가 사본을 DB 자리에 옮겨 쓰면 DB에도 이 표가 있다.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS backup (day TEXT NOT NULL) STRICT;
         DELETE FROM backup;",
    )?;
    tx.execute("INSERT INTO backup (day) VALUES (?1)", [today])?;
    tx.commit()?;
    // DB의 WAL 설정까지 복사된다. 사본은 파일 하나로 끝나야 하므로 되돌린다.
    to.pragma_update(None, "journal_mode", "delete")?;
    Ok(())
}

fn check_content(conn: &Connection) -> Result<()> {
    match conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)) {
        Ok(result) if result == "ok" => Ok(()),
        Err(e) if e.sqlite_error_code() != Some(ErrorCode::DatabaseCorrupt) => Err(e.into()),
        _ => Err(Error::DamagedDatabase),
    }
}
