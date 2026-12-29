use std::{
    path::{Path, PathBuf},
    sync::Barrier,
    thread,
};

use file_tidy_core::{
    Error,
    db::{self, SCHEMA_VERSION},
};
use rusqlite::{Connection, ErrorCode, OpenFlags, ffi};
use tempfile::TempDir;

// 임시 폴더의 DB 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &[u8]) {
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn remove_empty_folder(path: &Path) {
    std::fs::remove_dir(path).unwrap();
}

fn temp_db() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    // URI에서 뜻이 있는 글자와 한글, 공백이 든 이름도 열려야 한다.
    let path = dir.path().join("메타 100%25#.db");
    (dir, path)
}

fn file_names(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn pragma(conn: &Connection, name: &str) -> String {
    conn.pragma_query_value(None, name, |r| r.get::<_, rusqlite::types::Value>(0))
        .map(|v| match v {
            rusqlite::types::Value::Integer(n) => n.to_string(),
            rusqlite::types::Value::Text(s) => s,
            other => panic!("{other:?}"),
        })
        .unwrap()
}

/// 거부한 뒤 파일 내용과 폴더 목록이 그대로인지 확인한다.
fn assert_refused_untouched(dir: &TempDir, path: &Path) -> Error {
    let (before, names) = (bytes(path), file_names(dir));
    let err = db::open(path).expect_err("열리면 안 된다");
    assert_eq!(bytes(path), before);
    assert_eq!(file_names(dir), names);
    err
}

#[test]
fn new_db_has_schema_and_settings() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
    assert_eq!(pragma(&conn, "foreign_keys"), "1");
    assert_eq!(pragma(&conn, "journal_mode"), "wal");
    assert_ne!(pragma(&conn, "busy_timeout"), "0");
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expected = [
        "file_labels",
        "file_tags",
        "files",
        "folder_files",
        "folder_notes",
        "folders",
        "not_same",
        "notes",
        "roots",
        "tags",
    ];
    assert_eq!(tables, expected);
}

/// 버전 1 프로그램이 만든 DB. 파일 `a`에 태그와 메모가 있다.
fn put_v1_db(path: &Path) {
    let conn = Connection::open(path).unwrap();
    // 만든 SQL의 글자를 비교하므로, 저장소를 받을 때 Windows의 줄바꿈으로 바뀐 것을 되돌린다.
    let sql = include_str!("schema_v1.sql").replace("\r\n", "\n");
    conn.execute_batch(&sql).unwrap();
    conn.close().unwrap();
}

/// 모든 표와 인덱스를 만든 SQL.
fn schema(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// 파일 `a`의 메모와 태그.
fn annotated(conn: &Connection) -> (String, String) {
    let sql = "SELECT f.memo, t.name FROM files f
               JOIN file_tags ft ON ft.file_id = f.id JOIN tags t ON t.id = ft.tag_id
               WHERE f.path = 'a'";
    conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

#[test]
fn version_1_db_gets_new_tables_and_keeps_tags_and_memos() {
    let (_dir, path) = temp_db();
    put_v1_db(&path);
    // 두 번째는 이미 새 버전이 된 DB를 여는 경우다.
    for _ in 0..2 {
        let conn = db::open(&path).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
        assert_eq!(annotated(&conn), ("메모".into(), "계약".into()));
        let (_new_dir, new) = temp_db();
        assert_eq!(schema(&conn), schema(&db::open(&new).unwrap()));
        conn.close().unwrap();
    }
}

/// 버전 2 프로그램이 만든 DB. 파일 `a`에 태그와 메모가 있고, 폴더 둘에 노트 셋이 있다.
fn put_v2_db(path: &Path) {
    let conn = Connection::open(path).unwrap();
    let sql = include_str!("schema_v2.sql").replace("\r\n", "\n");
    conn.execute_batch(&sql).unwrap();
    conn.close().unwrap();
}

/// 한 열짜리 질의의 모든 줄.
fn lines(conn: &Connection, sql: &str) -> Vec<String> {
    conn.prepare(sql)
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

const FOLDERS: &str = "SELECT concat_ws('|', id, hex(uid), parent_id, name) FROM folders
                       UNION ALL SELECT concat_ws('|', folder_id, file_id) FROM folder_files";

#[test]
fn version_2_db_keeps_every_note_in_its_folder() {
    let (dir, path) = temp_db();
    put_v2_db(&path);
    let folders = lines(&Connection::open(&path).unwrap(), FOLDERS);
    assert_eq!(folders.len(), 3);
    // 두 번째는 이미 새 버전이 된 DB를 여는 경우다.
    for _ in 0..2 {
        let conn = db::open(&path).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
        assert_eq!(annotated(&conn), ("메모".into(), "계약".into()));
        assert_eq!(lines(&conn, FOLDERS), folders);
        let notes = "SELECT concat_ws('|', id, hex(uid), title, body) FROM notes ORDER BY id";
        assert_eq!(
            lines(&conn, notes),
            ["3|13|회의|첫 줄", "4|14|할 일|", "7|17|예산|표"]
        );
        let places = "SELECT concat_ws('|', folder_id, note_id) FROM folder_notes
                      ORDER BY folder_id, note_id";
        assert_eq!(lines(&conn, places), ["2|3", "2|7", "5|4"]);
        let (_new_dir, new) = temp_db();
        assert_eq!(schema(&conn), schema(&db::open(&new).unwrap()));
        conn.close().unwrap();
    }

    // 버전 2 프로그램이 열 수 있는 사본이 하나 남는다.
    assert_eq!(file_names(&dir).len(), 2);
    let copy = path.with_file_name("메타 100%25#-v2.db");
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "2");
    assert_eq!(pragma(&conn, "integrity_check"), "ok");
    assert_eq!(annotated(&conn), ("메모".into(), "계약".into()));
    assert_eq!(lines(&conn, FOLDERS), folders);
    let notes = "SELECT concat_ws('|', id, folder_id, title, body) FROM notes ORDER BY id";
    assert_eq!(
        lines(&conn, notes),
        ["3|2|회의|첫 줄", "4|5|할 일|", "7|2|예산|표"]
    );
}

#[test]
fn version_3_db_gets_only_the_new_table() {
    let (dir, path) = temp_db();
    let conn = Connection::open(&path).unwrap();
    let sql = include_str!("schema_v3.sql").replace("\r\n", "\n");
    conn.execute_batch(&sql).unwrap();
    const NOTES: &str = "SELECT concat_ws('|', id, hex(uid), title, body) FROM notes
        UNION ALL SELECT concat_ws('|', folder_id, note_id) FROM folder_notes";
    let before = (annotated(&conn), lines(&conn, FOLDERS), lines(&conn, NOTES));
    conn.close().unwrap();
    for _ in 0..2 {
        let conn = db::open(&path).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
        let after = (annotated(&conn), lines(&conn, FOLDERS), lines(&conn, NOTES));
        assert_eq!(after, before);
        assert!(lines(&conn, "SELECT old_id FROM not_same").is_empty());
        conn.close().unwrap();
    }
    // 버전 3 프로그램이 열 수 있는 사본이 하나 남는다.
    assert_eq!(file_names(&dir).len(), 2);
    let copy = path.with_file_name("메타 100%25#-v3.db");
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "3");
    assert_eq!(lines(&conn, NOTES), before.2);
}

#[test]
fn version_4_db_gets_only_the_new_table() {
    let (dir, path) = temp_db();
    let conn = Connection::open(&path).unwrap();
    let sql = include_str!("schema_v4.sql").replace("\r\n", "\n");
    conn.execute_batch(&sql).unwrap();
    const NOTES: &str = "SELECT concat_ws('|', id, hex(uid), title, body) FROM notes
        UNION ALL SELECT concat_ws('|', folder_id, note_id) FROM folder_notes";
    let before = (annotated(&conn), lines(&conn, FOLDERS), lines(&conn, NOTES));
    conn.close().unwrap();
    for _ in 0..2 {
        let conn = db::open(&path).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
        let after = (annotated(&conn), lines(&conn, FOLDERS), lines(&conn, NOTES));
        assert_eq!(after, before);
        assert!(lines(&conn, "SELECT name FROM file_labels").is_empty());
        conn.close().unwrap();
    }
    // 버전 4 프로그램이 열 수 있는 사본이 하나 남는다.
    assert_eq!(file_names(&dir).len(), 2);
    let copy = path.with_file_name("메타 100%25#-v4.db");
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "4");
    assert_eq!(lines(&conn, NOTES), before.2);
}

/// 노트의 자리를 옮기다 실패하면 이전 버전의 프로그램으로도 열 수 있게 그대로 남아야 한다.
#[test]
fn failed_migration_leaves_the_version_2_db_as_it_was() {
    let (_dir, path) = temp_db();
    put_v2_db(&path);
    let conn = Connection::open(&path).unwrap();
    // 자리를 모두 옮긴 다음 열을 지울 때 실패한다.
    conn.execute_batch("CREATE INDEX other ON notes (folder_id)")
        .unwrap();
    let before = (
        schema(&conn),
        lines(&conn, "SELECT concat_ws('|', id, folder_id) FROM notes"),
    );
    conn.close().unwrap();

    assert!(matches!(db::open(&path), Err(Error::Sqlite(_))));
    let conn = Connection::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "2");
    let after = (
        schema(&conn),
        lines(&conn, "SELECT concat_ws('|', id, folder_id) FROM notes"),
    );
    assert_eq!(after, before);
}

/// 버전 번호가 깨져 음수가 되면 어떤 표가 있는지 알 수 없어 구조를 바꾸지 않는다.
#[test]
fn negative_version_is_not_upgraded() {
    let (dir, path) = temp_db();
    put_v2_db(&path);
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", -1).unwrap();
    let before = schema(&conn);
    conn.close().unwrap();
    let conn = db::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "-1");
    assert_eq!(schema(&conn), before);
    conn.close().unwrap();
    assert_eq!(file_names(&dir).len(), 1);
}

/// 구조를 바꾸기 전에 남기는 사본. `n`번째로 만든 것이다.
fn upgrade_copy(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().unwrap().to_str().unwrap();
    path.with_file_name(match n {
        1 => format!("{stem}-v1.db"),
        n => format!("{stem}-v1-{n}.db"),
    })
}

fn set_memo(path: &Path, memo: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute("UPDATE files SET memo = ?1 WHERE path = 'a'", [memo])
        .unwrap();
    conn.close().unwrap();
}

/// 메모 `나중에 쓴 메모`가 아직 -wal에만 있는 버전 1 DB. 앱이 강제 종료되면 이렇게 남는다.
fn put_v1_db_with_wal(path: &Path) {
    let (_dir, running) = temp_db();
    put_v1_db(&running);
    let conn = Connection::open(&running).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    let main = bytes(&running);
    conn.execute(
        "UPDATE files SET memo = '나중에 쓴 메모' WHERE path = 'a'",
        [],
    )
    .unwrap();
    assert_eq!(bytes(&running), main);
    put(path, &main);
    put(&wal_of(path), &bytes(&wal_of(&running)));
}

/// 버전 1 프로그램이 열 수 있는 온전한 파일인지 보고 메모를 돌려준다.
fn memo_in_v1_copy(copy: &Path) -> String {
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "1");
    assert_eq!(pragma(&conn, "application_id"), 0x4654_4459.to_string());
    assert_eq!(pragma(&conn, "integrity_check"), "ok");
    // 파일 하나로 끝나야 옮겨도 잃는 것이 없다.
    assert_eq!(pragma(&conn, "journal_mode"), "delete");
    let new_tables = "SELECT count(*) FROM sqlite_master WHERE name IN ('folders', 'notes')";
    let count: i64 = conn.query_row(new_tables, [], |r| r.get(0)).unwrap();
    assert_eq!(count, 0);
    let (memo, tag) = annotated(&conn);
    assert_eq!(tag, "계약");
    memo
}

// SPEC-20261227-windows-installer: 구조를 바꾸는 새 버전은 바꾸기 전에 스스로 백업한다.
#[test]
fn upgrade_first_keeps_a_copy_with_what_is_only_in_the_wal() {
    let (dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    let conn = db::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
    assert_eq!(annotated(&conn).0, "나중에 쓴 메모");
    conn.close().unwrap();

    let copy = upgrade_copy(&path, 1);
    assert_eq!(memo_in_v1_copy(&copy), "나중에 쓴 메모");
    // 임시 파일은 남지 않고, 새 버전이 된 DB를 다시 열어도 사본을 건드리지 않는다.
    let (names, before) = (file_names(&dir), bytes(&copy));
    assert_eq!(names.len(), 2, "{names:?}");
    db::open(&path).unwrap().close().unwrap();
    assert_eq!(file_names(&dir), names);
    assert_eq!(bytes(&copy), before);
}

#[test]
fn no_copy_is_made_when_nothing_is_upgraded() {
    let (dir, path) = temp_db();
    for _ in 0..2 {
        db::open(&path).unwrap().close().unwrap();
        assert_eq!(file_names(&dir).len(), 1);
    }
}

/// 사본이 없으면 되돌릴 수 없으므로 버전 1 그대로 둔다.
#[test]
fn db_is_not_upgraded_without_a_copy() {
    let (_dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    let before = (bytes(&path), bytes(&wal_of(&path)));
    // 사본을 쓸 자리에 폴더가 있으면 어느 운영체제에서도 파일을 만들 수 없다.
    let blocker = path.with_file_name("메타 100%25#-v1.tmp");
    std::fs::create_dir(&blocker).unwrap();
    for _ in 0..2 {
        let err = db::open(&path).expect_err("열리면 안 된다");
        assert!(matches!(err, Error::NoCopyBeforeUpgrade(_)), "{err:?}");
        assert!(!err.is_damaged_db());
        assert_eq!((bytes(&path), bytes(&wal_of(&path))), before);
        assert!(!upgrade_copy(&path, 1).exists());
    }

    // 막던 것이 없어지면 이어서 바꾼다.
    remove_empty_folder(&blocker);
    db::open(&path).unwrap().close().unwrap();
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "나중에 쓴 메모");
}

/// 백신처럼 삭제를 막고 여는 프로그램이 임시 파일을 잡은 것처럼 한다.
#[cfg(windows)]
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn hold_temporary(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;

    let temporary = path.with_file_name("메타 100%25#-v1.tmp");
    put(&temporary, b"left");
    // 읽기(1)와 쓰기(2)만 함께 쓰게 하고 삭제(4)는 막는다.
    let mut options = std::fs::OpenOptions::new();
    options.read(true).share_mode(1 | 2);
    options.open(&temporary).unwrap()
}

#[cfg(windows)]
#[test]
fn file_released_soon_does_not_stop_the_upgrade() {
    let (_dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    let held = hold_temporary(&path);
    thread::scope(|scope| {
        scope.spawn(move || {
            thread::sleep(std::time::Duration::from_millis(300));
            drop(held);
        });
        db::open(&path).unwrap().close().unwrap();
    });
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "나중에 쓴 메모");
}

#[cfg(windows)]
#[test]
fn file_held_to_the_end_leaves_the_version_1_db() {
    let (_dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    let before = (bytes(&path), bytes(&wal_of(&path)));
    let held = hold_temporary(&path);
    let err = db::open(&path).expect_err("열리면 안 된다");
    let Error::NoCopyBeforeUpgrade(cause) = &err else {
        panic!("{err:?}");
    };
    assert!(cause.may_be_in_use(), "{err:?}");
    assert_eq!((bytes(&path), bytes(&wal_of(&path))), before);
    assert!(!upgrade_copy(&path, 1).exists());

    drop(held);
    db::open(&path).unwrap().close().unwrap();
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "나중에 쓴 메모");
}

/// 손상된 내용을 온전한 사본이라고 남기지 않고, 손상된 DB의 구조도 바꾸지 않는다.
#[test]
fn broken_version_1_db_is_neither_copied_nor_upgraded() {
    let (dir, path) = temp_db();
    put_v1_db(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("UPDATE files SET memo = CAST(X'FF' AS TEXT)")
        .unwrap();
    conn.close().unwrap();
    let err = db::open(&path).expect_err("열리면 안 된다");
    assert!(err.is_damaged_db(), "{err:?}");
    assert_eq!(
        pragma(&Connection::open(&path).unwrap(), "user_version"),
        "1"
    );
    assert!(file_names(&dir).iter().all(|name| !name.contains("-v1")));
}

/// 이미 있는 사본은 지금 DB에 없는 것을 담고 있을 수 있어 덮지 않는다.
#[test]
fn earlier_copy_is_kept_and_a_different_db_gets_another_one() {
    let (dir, path) = temp_db();
    let replace = |memo| {
        put(&path, b"");
        put_v1_db(&path);
        set_memo(&path, memo);
    };
    for (memo, files) in [("첫째", 2), ("둘째", 3), ("첫째", 3), ("둘째", 3)] {
        replace(memo);
        let conn = db::open(&path).unwrap();
        assert_eq!(annotated(&conn).0, memo);
        conn.close().unwrap();
        // 내용이 같은 사본이 있으면 또 만들지 않는다.
        assert_eq!(file_names(&dir).len(), files, "{memo}");
    }
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "첫째");
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 2)), "둘째");

    // 알 수 없는 파일이 그 이름을 쓰고 있어도 그대로 두고 다음 이름을 쓴다.
    put(&upgrade_copy(&path, 1), b"other");
    replace("첫째");
    db::open(&path).unwrap().close().unwrap();
    assert_eq!(bytes(&upgrade_copy(&path, 1)), b"other");
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 3)), "첫째");
}

/// 사본을 쓰다 강제 종료되면 쓰다 만 임시 파일들이 남는다.
#[test]
fn leftover_temporary_files_do_not_stop_the_upgrade() {
    let (dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    for name in ["-v1.tmp", "-v1.tmp-journal", "-v1.tmp-wal", "-v1.tmp-shm"] {
        put(
            &path.with_file_name(format!("메타 100%25#{name}")),
            &[7; 5000],
        );
    }
    db::open(&path).unwrap().close().unwrap();
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "나중에 쓴 메모");
    assert_eq!(file_names(&dir).len(), 2);
}

#[test]
fn opening_together_upgrades_once_with_one_copy() {
    let (dir, path) = temp_db();
    put_v1_db_with_wal(&path);
    let barrier = Barrier::new(4);
    let open = || {
        barrier.wait();
        db::open(&path).unwrap()
    };
    // 먼저 연 쪽이 닫으면서 -wal을 합치지 않게 모두 열 때까지 닫지 않는다.
    let opened: Vec<Connection> = thread::scope(|scope| {
        let threads: Vec<_> = (0..4).map(|_| scope.spawn(open)).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    for conn in opened {
        assert_eq!(annotated(&conn).0, "나중에 쓴 메모");
    }
    assert_eq!(memo_in_v1_copy(&upgrade_copy(&path, 1)), "나중에 쓴 메모");
    assert!(!upgrade_copy(&path, 2).exists());
    assert_eq!(file_names(&dir).len(), 2);
}

/// 새 표를 만들다 실패하면 이전 버전의 프로그램으로도 열 수 있게 그대로 남아야 한다.
#[test]
fn failed_migration_leaves_the_version_1_db_as_it_was() {
    let (_dir, path) = temp_db();
    put_v1_db(&path);
    // 앞의 표를 만든 다음 마지막 표에서 실패한다.
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE notes (other)").unwrap();
    let before = schema(&conn);
    conn.close().unwrap();

    assert!(matches!(db::open(&path), Err(Error::Sqlite(_))));
    let conn = Connection::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), "1");
    assert_eq!(schema(&conn), before);
    assert_eq!(annotated(&conn), ("메모".into(), "계약".into()));

    conn.execute_batch("DROP TABLE notes").unwrap();
    conn.close().unwrap();
    let conn = db::open(&path).unwrap();
    assert_eq!(annotated(&conn), ("메모".into(), "계약".into()));
}

#[test]
fn folders_and_files_in_use_cannot_be_deleted() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO roots (id, path) VALUES (1, '/r');
         INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
         VALUES (1, 1, '/r/f', 'f', 'f', '/r/f', 0, 0);
         INSERT INTO folders (id, parent_id, name) VALUES (1, NULL, '위'), (2, 1, '안'), (3, 1, '안');
         INSERT INTO folder_files (folder_id, file_id) VALUES (2, 1);
         INSERT INTO notes (id, title) VALUES (1, '노트');
         INSERT INTO folder_notes (folder_id, note_id) VALUES (3, 1);",
    )
    .unwrap();
    for sql in [
        "DELETE FROM files",
        "DELETE FROM notes",
        "INSERT INTO folder_notes (folder_id, note_id) VALUES (3, 1)",
        "DELETE FROM folders WHERE id = 1",
        "DELETE FROM folders WHERE id = 2",
        "DELETE FROM folders WHERE id = 3",
        "INSERT INTO folder_files (folder_id, file_id) VALUES (2, 1)",
        "UPDATE folders SET uid = (SELECT uid FROM folders WHERE id = 1) WHERE id = 2",
    ] {
        assert!(conn.execute(sql, []).is_err(), "{sql}");
    }
}

#[test]
fn reopen_keeps_data() {
    let (_dir, path) = temp_db();
    let original = "C:\\문서\\\u{1112}\u{1161}\u{11ab}.TXT";
    let conn = db::open(&path).unwrap();
    conn.execute_batch("INSERT INTO roots (id, path) VALUES (1, 'C:\\문서')")
        .unwrap();
    conn.execute(
        "INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
         VALUES (1, 1, ?1, 'n', 'n', 'p', 3, 4)",
        [original],
    )
    .unwrap();
    conn.execute_batch(
        "UPDATE files SET memo = '메모';
         INSERT INTO tags (id, name, name_key) VALUES (1, '계약', '계약');
         INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1);",
    )
    .unwrap();
    conn.close().unwrap();

    let conn = db::open(&path).unwrap();
    let row: (String, String, String) = conn
        .query_row(
            "SELECT f.path, f.memo, t.name FROM files f
             JOIN file_tags ft ON ft.file_id = f.id JOIN tags t ON t.id = ft.tag_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    // 원본 경로는 정규화하지 않고 그대로 남는다.
    assert_eq!(row, (original.into(), "메모".into(), "계약".into()));
}

#[test]
fn roots_and_tags_in_use_cannot_be_deleted() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO roots (id, path) VALUES (1, '/r');
         INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
         VALUES (1, 1, '/r/f', 'f', 'f', '/r/f', 0, 0);
         INSERT INTO tags (id, name, name_key) VALUES (1, 'T', 't');
         INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1);",
    )
    .unwrap();
    for sql in [
        "DELETE FROM roots",
        "DELETE FROM files",
        "DELETE FROM tags",
        "INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1)",
        "INSERT INTO tags (name, name_key) VALUES ('t', 't')",
    ] {
        assert!(conn.execute(sql, []).is_err(), "{sql}");
    }
}

#[test]
fn newer_version_is_refused() {
    let (dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    conn.close().unwrap();

    let err = assert_refused_untouched(&dir, &path);
    assert!(
        matches!(err, Error::NewerVersion { found, supported }
            if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION),
        "{err:?}"
    );
    assert_eq!(file_names(&dir).len(), 1);
}

/// 비정상 종료로 새 버전 번호가 아직 `-wal`에만 있는 경우.
#[test]
fn newer_version_only_in_wal_is_refused() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let crashed = tempfile::tempdir().unwrap();
    let (copy, copy_wal) = (crashed.path().join("m.db"), crashed.path().join("m.db-wal"));
    let mut wal = path.clone().into_os_string();
    wal.push("-wal");
    put(&copy, &bytes(&path));
    put(&copy_wal, &bytes(Path::new(&wal)));
    let before = (bytes(&copy), bytes(&copy_wal));

    let err = db::open(&copy).expect_err("열리면 안 된다");
    assert!(matches!(err, Error::NewerVersion { .. }), "{err:?}");
    assert_eq!((bytes(&copy), bytes(&copy_wal)), before);
}

fn wal_of(path: &Path) -> PathBuf {
    let mut wal = path.to_owned().into_os_string();
    wal.push("-wal");
    wal.into()
}

/// `-wal`에만 내용이 있는 DB를 닫고, 체크포인트가 절반만 끝난 상태로 바꾼다.
/// 체크포인트는 앞 페이지부터 복사하므로 새 DB의 앞 절반과 `-wal` 전체가 남는다.
fn stop_in_checkpoint(conn: Connection, path: &Path) {
    let page: usize = pragma(&conn, "page_size").parse().unwrap();
    let (old, wal) = (bytes(path), bytes(&wal_of(path)));
    conn.close().unwrap();
    let new = bytes(path);
    let half = new.len() / page / 2 * page;
    assert!(old.len() < half, "파일이 늘어나는 중이어야 한다");
    put(path, &new[..half]);
    put(&wal_of(path), &wal);

    // -wal 없이 읽으면 손상된 파일로 보이는 상태여야 한다.
    let hex: String = path
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| format!("%{b:02X}"))
        .collect();
    let err = Connection::open_with_flags(
        format!("file:{hex}?immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap()
    .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
    .expect_err("읽히면 안 된다");
    assert_eq!(err.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt));
}

const ANNOTATED: i64 = 500;

/// 모두 태그와 메모가 달린 파일 `ANNOTATED`개를 넣는다.
fn annotate_files(conn: &Connection) {
    conn.execute_batch(&format!(
        "BEGIN;
         INSERT INTO roots (id, path) VALUES (1, 'r');
         INSERT INTO tags (id, name, name_key) VALUES (1, '계약', '계약');
         WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {ANNOTATED})
         INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms, memo)
         SELECT i, 1, printf('%0200d', i), 'n', 'n', 'p', 1, 1, '메모 ' || i FROM n;
         INSERT INTO file_tags (file_id, tag_id) SELECT id, 1 FROM files;
         COMMIT;"
    ))
    .unwrap();
}

/// 체크포인트 도중 강제 종료되면 DB는 `-wal`과 함께 봐야만 온전하다.
#[test]
fn half_checkpointed_db_keeps_tags_and_memos() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    annotate_files(&conn);
    stop_in_checkpoint(conn, &path);

    // 두 번째는 닫을 때 체크포인트까지 마친 DB를 여는 경우다.
    for _ in 0..2 {
        let conn = db::open(&path).unwrap();
        let kept: i64 = conn
            .query_row(
                "SELECT count(*) FROM files f
                 JOIN file_tags ft ON ft.file_id = f.id JOIN tags t ON t.id = ft.tag_id
                 WHERE f.memo = '메모 ' || f.id AND t.name = '계약'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, ANNOTATED);
        assert_eq!(pragma(&conn, "integrity_check"), "ok");
        conn.close().unwrap();
    }
}

/// 체크포인트 도중 멈춘 DB도 이 프로그램이 다룰 수 없으면 바꾸지 않고 거부한다.
#[test]
fn half_checkpointed_db_of_others_is_refused() {
    let refused = |conn: Connection, path: &Path| {
        stop_in_checkpoint(conn, path);
        let before = (bytes(path), bytes(&wal_of(path)));
        let err = db::open(path).expect_err("열리면 안 된다");
        assert_eq!((bytes(path), bytes(&wal_of(path))), before);
        err
    };

    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    annotate_files(&conn);
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let err = refused(conn, &path);
    assert!(matches!(err, Error::NewerVersion { .. }), "{err:?}");

    for version in [0, SCHEMA_VERSION] {
        let (_dir, path) = temp_db();
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.execute_batch(
            "CREATE TABLE other (x);
             INSERT INTO other VALUES (zeroblob(100000));",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        let err = refused(conn, &path);
        assert!(matches!(err, Error::ForeignDatabase), "{version}: {err:?}");
    }
}

/// 연결하면 SQLite가 `-journal`의 내용을 DB에 되돌려 쓰므로 연결하기 전에 거부해야 한다.
#[test]
fn half_checkpointed_db_with_journal_is_refused_without_connecting() {
    let (dir, path) = temp_db();
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    conn.execute_batch(
        "CREATE TABLE other (x);
         INSERT INTO other VALUES (zeroblob(100000));",
    )
    .unwrap();
    let page: usize = pragma(&conn, "page_size").parse().unwrap();
    stop_in_checkpoint(conn, &path);

    // 2페이지를 0xAA로 되돌리는 저널. 머리말은 표식, 레코드 수, 검사합의 시작값,
    // 원래 쪽수, 섹터 크기, 페이지 크기이고 한 섹터를 채운다.
    let (nonce, sector) = (7, 512);
    let pages = bytes(&path).len() / page;
    let mut content = vec![0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    for n in [1, nonce, pages, sector, page] {
        content.extend((n as u32).to_be_bytes());
    }
    content.resize(sector, 0);
    // 검사합은 페이지 끝에서부터 200바이트마다 한 바이트씩 더한 값이다.
    let sum = nonce + (page - 1) / 200 * 0xAA;
    content.extend(2u32.to_be_bytes());
    content.extend(vec![0xAA; page]);
    content.extend((sum as u32).to_be_bytes());
    let mut journal = path.clone().into_os_string();
    journal.push("-journal");
    let journal = PathBuf::from(journal);

    let wal = bytes(&wal_of(&path));
    // 되돌릴 내용이 없는 빈 저널이 있어도 똑같이 거부한다.
    for content in [content, vec![]] {
        put(&journal, &content);
        let err = assert_refused_untouched(&dir, &path);
        assert!(
            matches!(&err, Error::Sqlite(e)
                if e.sqlite_error_code() == Some(ErrorCode::DatabaseCorrupt)),
            "{err:?}"
        );
        assert_eq!(bytes(&wal_of(&path)), wal);
        assert_eq!(bytes(&journal), content);
    }
}

/// 파일만 보고 거부할 수 있으면 `-wal`이 있어도 연결하지 않으므로 `-shm`이 생기지 않는다.
#[test]
fn readable_db_of_others_with_wal_is_refused_without_connecting() {
    for (table, version) in [("roots", SCHEMA_VERSION + 1), ("other", 0)] {
        let (dir, path) = temp_db();
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.execute_batch(&format!("CREATE TABLE {table} (x)"))
            .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        let wal = bytes(&wal_of(&path));
        conn.close().unwrap();
        put(&wal_of(&path), &wal);

        let err = assert_refused_untouched(&dir, &path);
        assert!(
            matches!(err, Error::NewerVersion { .. } | Error::ForeignDatabase),
            "{err:?}"
        );
        assert_eq!(bytes(&wal_of(&path)), wal);
    }
}

/// `-wal`이 있어도 되살릴 수 없는 DB는 바꾸지 않고 거부한다.
#[test]
fn damaged_db_with_useless_wal_is_refused() {
    let (dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    annotate_files(&conn);
    stop_in_checkpoint(conn, &path);
    let corrupt = |err: Error| {
        assert!(
            matches!(&err, Error::Sqlite(e)
                if e.sqlite_error_code() == Some(ErrorCode::DatabaseCorrupt)),
            "{err:?}"
        );
    };

    // -wal이 비어 있으면 연결하지 않으므로 -shm도 생기지 않는다.
    let wal = bytes(&wal_of(&path));
    put(&wal_of(&path), b"");
    corrupt(assert_refused_untouched(&dir, &path));

    // 머리말(32바이트)이나 첫 프레임이 깨진 -wal에서는 아무것도 읽을 수 없다.
    for broken in [0, 100] {
        let mut wal = wal.clone();
        wal[broken] ^= 0xff;
        put(&wal_of(&path), &wal);
        let before = bytes(&path);
        corrupt(db::open(&path).expect_err("열리면 안 된다"));
        assert_eq!((bytes(&path), bytes(&wal_of(&path))), (before, wal));
    }
}

/// 버전은 읽히지만 스키마가 깨진 DB는 연결한 뒤에야 거부한다. 이때도 닫으면서
/// `-wal`을 DB에 합치면 안 된다.
#[test]
fn db_with_broken_schema_and_wal_is_refused_untouched() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    // DB가 크면 SQLite가 잘린 파일에 체크포인트하지 않으므로 파일 하나만 넣는다.
    conn.execute_batch(
        "INSERT INTO roots (id, path) VALUES (1, 'r');
         INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
         VALUES (1, 1, 'f', 'f', 'f', 'f', 0, 0);",
    )
    .unwrap();
    conn.close().unwrap();
    let conn = db::open(&path).unwrap();
    let page: usize = pragma(&conn, "page_size").parse().unwrap();
    conn.execute("UPDATE files SET memo = '고친 메모' WHERE id = 1", [])
        .unwrap();
    let (main, wal) = (bytes(&path), bytes(&wal_of(&path)));
    conn.close().unwrap();
    // -wal은 머리말 32바이트 뒤에 프레임이 이어지고, 프레임은 쪽 번호로 시작하는
    // 24바이트 머리말과 페이지다. 1페이지가 없어야 깨진 스키마가 그대로 보인다.
    let mut frames = wal[32..].chunks(24 + page).peekable();
    assert!(frames.peek().is_some());
    assert!(frames.all(|f| f[..4] != 1u32.to_be_bytes()));

    let mut broken = main.clone();
    broken[100..page].fill(0xff);
    let mut changed = vec![];
    for (state, content) in [
        ("1페이지 안에서 잘림(512)", &main[..512]),
        ("1페이지 안에서 잘림(3000)", &main[..3000]),
        ("1페이지 손상, 끝 없음", &broken[..main.len() - page]),
        ("1페이지 손상", &broken[..]),
    ] {
        let (_dir, path) = temp_db();
        put(&path, content);
        put(&wal_of(&path), &wal);

        // 연결해서 버전과 표시를 보는 확인은 통과하고 스키마에서 실패하는 상태여야 한다.
        let (_copy_dir, copy) = temp_db();
        put(&copy, content);
        put(&wal_of(&copy), &wal);
        let conn = Connection::open(&copy).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
        assert_eq!(pragma(&conn, "application_id"), 0x4654_4459.to_string());
        conn.prepare("SELECT * FROM files").expect_err(state);
        drop(conn);

        let err = db::open(&path).expect_err(state);
        assert!(
            matches!(&err, Error::Sqlite(e)
                if e.sqlite_error_code() == Some(ErrorCode::DatabaseCorrupt)),
            "{state}: {err:?}"
        );
        // 체크포인트가 돌면 -wal이 지워진다.
        let wal_kept = wal_of(&path).exists() && bytes(&wal_of(&path)) == wal;
        if bytes(&path) != content || !wal_kept {
            changed.push(state);
        }
    }
    assert!(changed.is_empty(), "거부했는데 바뀌었다: {changed:?}");
}

/// 열린 DB를 닫으면 `-wal`이 합쳐져 파일 하나만 남는다.
#[test]
fn closing_an_opened_db_merges_wal() {
    let (dir, path) = temp_db();
    // 새로 만든 DB와 이미 있는 DB.
    for name in ["a", "b"] {
        let conn = db::open(&path).unwrap();
        conn.execute("INSERT INTO tags (name, name_key) VALUES (?1, ?1)", [name])
            .unwrap();
        assert!(!bytes(&wal_of(&path)).is_empty());
        conn.close().unwrap();
        assert_eq!(file_names(&dir).len(), 1);
    }
    let conn = db::open(&path).unwrap();
    let tags: i64 = conn
        .query_row("SELECT count(*) FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tags, 2);
}

#[test]
fn foreign_sqlite_db_is_refused() {
    // 버전 0인 DB와, 우연히 같은 버전 번호를 쓰는 다른 프로그램의 DB.
    for version in [0, SCHEMA_VERSION] {
        let (dir, path) = temp_db();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE other (x)").unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        conn.close().unwrap();
        let err = assert_refused_untouched(&dir, &path);
        assert!(matches!(err, Error::ForeignDatabase), "{version}: {err:?}");
    }
}

#[test]
fn non_db_file_is_refused() {
    // 1은 SQLite가 빈 DB로 보는 크기, 512는 가장 작은 DB 크기다.
    for len in [1, 511, 512, 9000] {
        let content = vec![b'x'; len];
        let (dir, path) = temp_db();
        put(&path, &content);
        let err = assert_refused_untouched(&dir, &path);
        assert!(matches!(err, Error::NotADatabase), "{err:?}");
    }
}

/// 만들다 중단된 0바이트 파일은 잃을 내용이 없으므로 새 DB로 쓴다.
#[test]
fn empty_file_becomes_a_new_db() {
    let (_dir, path) = temp_db();
    put(&path, b"");
    let conn = db::open(&path).unwrap();
    assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
}

/// 본 파일이 비었거나 없는데 연결하면 SQLite가 `-wal`을 지우므로 그 전에 거부한다.
#[test]
fn wal_with_content_but_no_db_content_is_refused_untouched() {
    let (_dir, path) = temp_db();
    let conn = db::open(&path).unwrap();
    annotate_files(&conn);
    let wal = bytes(&wal_of(&path));
    conn.close().unwrap();
    let memo = format!("메모 {ANNOTATED}");
    assert!(wal.windows(memo.len()).any(|w| w == memo.as_bytes()));

    for main in [Some(b""), None] {
        for shm in [Some([7; 32768]), None] {
            // 한 바이트만 있어도 무엇이 남았는지 알 수 없으므로 지우지 않는다.
            for wal in [&wal[..], b"x"] {
                let (dir, path) = temp_db();
                if let Some(main) = main {
                    put(&path, main);
                }
                put(&wal_of(&path), wal);
                let mut shm_path = path.clone().into_os_string();
                shm_path.push("-shm");
                if let Some(shm) = &shm {
                    put(Path::new(&shm_path), shm);
                }
                let state = format!(
                    "본 파일 있음 {}, -shm 있음 {}, -wal {}바이트",
                    main.is_some(),
                    shm.is_some(),
                    wal.len()
                );
                let names = file_names(&dir);

                let err = db::open(&path).expect_err(&state);
                assert!(matches!(err, Error::DamagedDatabase), "{state}: {err:?}");
                assert_eq!(file_names(&dir), names, "{state}");
                assert!(bytes(&wal_of(&path)) == wal, "{state}");
                if main.is_some() {
                    assert!(bytes(&path).is_empty(), "{state}");
                }
                if let Some(shm) = &shm {
                    assert!(bytes(Path::new(&shm_path)) == shm, "{state}");
                }
            }
        }
    }
}

/// 빈 `-wal`에는 잃을 내용이 없으므로 새 DB로 쓴다.
#[test]
fn empty_wal_without_db_content_becomes_a_new_db() {
    for main in [Some(b""), None] {
        let (_dir, path) = temp_db();
        if let Some(main) = main {
            put(&path, main);
        }
        put(&wal_of(&path), b"");
        let conn = db::open(&path).unwrap();
        assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION.to_string());
    }
}

/// 본 파일의 크기를 읽지 못한 것은 손상이 아니다. 손상이라고 알리면 사용자가 안내에 따라
/// 멀쩡한 DB를 옮기게 된다.
#[cfg(unix)]
#[test]
fn unreadable_db_size_is_an_io_error() {
    for wal in [Some(b"x"), None] {
        let (dir, path) = temp_db();
        // 자기 자신을 가리키는 링크는 크기를 읽을 수 없다.
        std::os::unix::fs::symlink(&path, &path).unwrap();
        if let Some(wal) = wal {
            put(&wal_of(&path), wal);
        }
        let names = file_names(&dir);
        let err = db::open(&path).expect_err("열리면 안 된다");
        assert!(matches!(err, Error::Io(_)), "{wal:?}: {err:?}");
        assert!(!err.is_damaged_db());
        assert_eq!(file_names(&dir), names);
        if let Some(wal) = wal {
            assert_eq!(bytes(&wal_of(&path)), wal);
        }
    }
}

#[test]
fn only_db_damage_counts_as_a_damaged_db() {
    let sqlite = |code| Error::Sqlite(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None));
    for (err, damaged) in [
        (Error::DamagedDatabase, true),
        (Error::NotADatabase, true),
        (sqlite(ffi::SQLITE_CORRUPT), true),
        (sqlite(ffi::SQLITE_CORRUPT_INDEX), true),
        (sqlite(ffi::SQLITE_NOTADB), true),
        (sqlite(ffi::SQLITE_BUSY), false),
        (sqlite(ffi::SQLITE_IOERR), false),
        (Error::DamagedBackup, false),
        (Error::ForeignDatabase, false),
        (Error::NoBackup, false),
    ] {
        assert_eq!(err.is_damaged_db(), damaged, "{err:?}");
    }
}

/// `-wal`에 내용이 있는지 알 수 없으면 없다고 보지 않고 거부한다.
#[cfg(unix)]
#[test]
fn unreadable_wal_size_without_db_content_is_refused() {
    let (dir, path) = temp_db();
    // 자기 자신을 가리키는 링크는 크기를 읽을 수 없다.
    std::os::unix::fs::symlink(wal_of(&path), wal_of(&path)).unwrap();
    let names = file_names(&dir);
    let err = db::open(&path).expect_err("열리면 안 된다");
    assert!(matches!(err, Error::Io(_)), "{err:?}");
    assert_eq!(file_names(&dir), names);
}

/// 다른 쪽이 만드는 중인 새 DB를 손상된 DB로 보지 않는다.
/// 동시에 만들면 `ForeignDatabase`나 `DatabaseBusy`로 실패하는 문제는 따로 있어 여기서
/// 확인하지 않는다.
#[test]
fn db_being_created_is_not_taken_for_damaged() {
    const THREADS: usize = 8;
    for round in 0..30 {
        let (_dir, path) = temp_db();
        let start = Barrier::new(THREADS);
        thread::scope(|s| {
            for _ in 0..THREADS {
                s.spawn(|| {
                    start.wait();
                    let result = db::open(&path);
                    assert!(!matches!(result, Err(Error::DamagedDatabase)), "{round}");
                });
            }
        });
    }
}
