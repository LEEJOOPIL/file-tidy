use std::path::{Path, PathBuf};

use file_tidy_core::{
    Error,
    db::{self, SCHEMA_VERSION},
};
use rusqlite::Connection;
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
    assert_eq!(tables, ["file_tags", "files", "roots", "tags"]);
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
