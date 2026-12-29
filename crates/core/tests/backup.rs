use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use file_tidy_core::{
    Error,
    annotate::{add_tag, remove_tag, set_label, set_memo},
    backup::{Outcome, compare, daily, export, import, inspect, replace, restorable, restore},
    db::{self, SCHEMA_VERSION},
    organize::{Item, copy_items, move_items, remove_file},
    reconnect::{link, refuse},
    text::search_key,
};
use rusqlite::{
    Connection, ErrorCode, OpenFlags,
    backup::{Backup, StepResult},
};
use tempfile::TempDir;

// 아래 도우미는 임시 폴더의 DB 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &[u8]) {
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn set_permissions(path: &Path, permissions: std::fs::Permissions) {
    std::fs::set_permissions(path, permissions).unwrap();
}

/// DB와 사본이 든 임시 폴더.
struct Fixture {
    // 먼저 선언한 필드가 먼저 닫힌다. Windows에서는 DB가 열려 있으면 임시 폴더를 지울 수 없다.
    conn: Connection,
    dir: TempDir,
}

impl Fixture {
    fn import(&mut self, file: &Path, seen: &str) -> file_tidy_core::Result<bool> {
        let copy = self.copy();
        import(&mut self.conn, file, seen, &copy)
    }

    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("meta.db")).unwrap();
        conn.execute("INSERT INTO roots (id, path) VALUES (1, 'r')", [])
            .unwrap();
        Self { conn, dir }
    }

    /// 파일 `a`에 태그와 메모가 있고 사본도 만든 상태. 사본의 날짜는 지난날이다.
    fn with_old_copy() -> Self {
        let mut f = Self::new();
        let a = f.file("a");
        f.tag(a, "계약");
        set_memo(&f.conn, a, "", "메모").unwrap();
        assert_eq!(f.daily(), Outcome::Made);
        f.set_day("2000-01-01");
        f
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("meta.db")
    }

    fn copy(&self) -> PathBuf {
        // URI에서 뜻이 있는 글자와 한글, 공백이 든 이름도 써야 한다.
        self.dir.path().join("사본 100%25#.db")
    }

    fn file(&self, name: &str) -> i64 {
        self.conn
            .execute(
                "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
                 VALUES (1, ?1, ?1, ?2, ?2, 1, 1)",
                [name, &search_key(name)],
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    /// 드라이브 번호와 파일 ID를 저장한다.
    fn set_id(&self, file: i64, (volume, id): (i64, u8)) {
        let sql = "UPDATE files SET volume_serial = ?2, file_id = ?3 WHERE id = ?1";
        self.conn.execute(sql, (file, volume, [id; 16])).unwrap();
    }

    fn tag(&mut self, file_id: i64, name: &str) {
        add_tag(&mut self.conn, file_id, name).unwrap();
    }

    fn daily(&self) -> Outcome {
        daily(&self.conn, &self.copy()).unwrap()
    }

    fn content(&self) -> Vec<String> {
        content(&self.conn)
    }

    fn copy_content(&self) -> Vec<String> {
        content(&open_copy(&self.copy()))
    }

    fn set_day(&self, day: &str) {
        open_copy(&self.copy())
            .execute("UPDATE backup SET day = ?1", [day])
            .unwrap();
    }

    fn day(&self) -> String {
        text(&open_copy(&self.copy()), "SELECT day FROM backup")
    }

    /// 사본에 저장된 모든 값과 날짜. 답을 기다린다는 표시는 넣지 않는다.
    fn copy_state(&self) -> (Vec<String>, String) {
        (dump(&open_copy(&self.copy())), self.day())
    }

    /// 사본과 그 옆에 생긴 파일의 이름.
    fn copy_files(&self) -> Vec<String> {
        let copy = self.copy();
        let name = copy.file_name().unwrap().to_str().unwrap();
        std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with(name))
            .collect()
    }
}

/// 이미 있는 사본을 프로그램을 거치지 않고 연다.
fn open_copy(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap()
}

/// 닫혀 있는 DB나 사본에서 표 하나의 첫 페이지를 망가뜨린다.
fn damage(path: &Path, table: &str) {
    let conn = open_copy(path);
    let sql = "SELECT (rootpage - 1) * page_size, rootpage * page_size
               FROM sqlite_master, pragma_page_size WHERE name = ?1";
    let (start, end): (u32, u32) = conn
        .query_row(sql, [table], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    conn.close().unwrap();
    let mut content = bytes(path);
    content[start as usize..end as usize].fill(0xff);
    put(path, &content);
}

fn text(conn: &Connection, sql: &str) -> String {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// 저장된 태그와 메모를 모두 모은다.
fn content(conn: &Connection) -> Vec<String> {
    conn.prepare(
        "SELECT f.path || '#' || t.name FROM file_tags ft
         JOIN files f ON f.id = ft.file_id JOIN tags t ON t.id = ft.tag_id
         UNION ALL SELECT path || '=' || memo FROM files WHERE memo <> '' ORDER BY 1",
    )
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

#[test]
fn first_run_of_the_day_makes_a_copy() {
    let mut f = Fixture::new();
    let a = f.file("a");
    f.tag(a, "계약");
    set_memo(&f.conn, a, "", "메모").unwrap();
    let today = || text(&f.conn, "SELECT date('now', 'localtime')");

    let before = today();
    assert_eq!(f.daily(), Outcome::Made);
    let made = f.day();
    assert!([before, today()].contains(&made), "{made}");
    assert_eq!(f.copy_content(), ["a#계약", "a=메모"]);

    // 그사이 자정을 넘기면 한 번 더 만드는 것이 맞다.
    let again = f.daily();
    assert_eq!(again == Outcome::AlreadyMade, f.day() == made, "{again:?}");
}

/// 시계를 되돌리면 사본의 날짜가 앞날일 수 있다. 그때도 백업이 멈추면 안 된다.
#[test]
fn another_day_updates_the_copy() {
    let mut f = Fixture::with_old_copy();
    for (day, name) in [("2000-01-01", "b"), ("9999-12-31", "c")] {
        f.set_day(day);
        let id = f.file(name);
        f.tag(id, "새 태그");
        assert_eq!(f.daily(), Outcome::Made, "{day}");
        assert_eq!(f.copy_content(), f.content());
        assert_ne!(f.day(), day);
    }
}

#[test]
fn copy_includes_data_still_in_the_wal() {
    let mut f = Fixture::new();
    f.conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    let a = f.file("a");
    f.tag(a, "계약");
    let main_file_only = f.dir.path().join("main-only.db");
    put(&main_file_only, &bytes(&f.db()));
    let has_tables = "SELECT count(*) > 0 FROM sqlite_master";
    let in_main: bool = open_copy(&main_file_only)
        .query_row(has_tables, [], |r| r.get(0))
        .unwrap();
    assert!(!in_main, "모두 -wal에만 있어야 한다");

    f.daily();
    assert_eq!(f.copy_content(), ["a#계약"]);
}

/// 사본만 다른 곳에 옮겨 두어도 내용이 다 있어야 한다.
#[test]
fn copy_is_one_file() {
    let f = Fixture::with_old_copy();
    for _ in 0..2 {
        assert_eq!(f.copy_files(), ["사본 100%25#.db"]);
        let mode = text(&open_copy(&f.copy()), "PRAGMA journal_mode");
        assert_eq!(mode, "delete");
        f.set_day("2000-01-01");
        assert_eq!(f.daily(), Outcome::Made);
    }
}

/// 사용자가 사본을 DB 자리에 직접 옮겨 놓으면 DB에도 날짜 표가 있다.
#[test]
fn copy_used_as_the_db_is_backed_up() {
    let f = Fixture::with_old_copy();
    let moved = f.dir.path().join("moved.db");
    put(&moved, &bytes(&f.copy()));
    let conn = db::open(&moved).unwrap();
    assert_eq!(daily(&conn, &f.copy()).unwrap(), Outcome::Made);
    assert_ne!(f.day(), "2000-01-01");
}

#[test]
fn backup_works_while_another_connection_writes() {
    let f = Fixture::with_old_copy();
    let saved = f.content();
    let other = db::open(&f.db()).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE files SET memo = '저장 전';")
        .unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.copy_content(), saved);
}

/// 비교한 뒤에 다른 연결이 태그를 지워도, 비교한 시점의 내용이 복사되어야 한다.
#[test]
fn copy_is_the_state_that_was_compared() {
    let mut f = Fixture::with_old_copy();
    let saved = f.content();
    // 비교는 `roots`를 읽지 않으므로 아래 처리기는 그다음 검사에서 처음 불린다.
    f.conn
        .execute_batch(
            "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
             INSERT INTO roots (path) SELECT 'root ' || i FROM n;",
        )
        .unwrap();
    let other = db::open(&f.db()).unwrap();
    let deleted = Arc::new(AtomicBool::new(false));
    let done = deleted.clone();
    f.conn
        .progress_handler(
            1000,
            Some(move || {
                if !done.swap(true, Ordering::Relaxed) {
                    other
                        .execute_batch("DELETE FROM file_tags; UPDATE files SET memo = '';")
                        .unwrap();
                }
                false
            }),
        )
        .unwrap();

    assert_eq!(f.daily(), Outcome::Made);
    assert!(deleted.load(Ordering::Relaxed));
    assert!(f.content().is_empty());
    assert_eq!(f.copy_content(), saved);
}

#[test]
fn damaged_db_does_not_replace_the_copy() {
    let f = Fixture::with_old_copy();
    let (db, copy) = (f.db(), f.copy());
    let before = bytes(&copy);
    let Fixture { conn, dir: _dir } = f;
    conn.close().unwrap();
    damage(&db, "roots");

    let conn = db::open(&db).unwrap();
    for result in [daily(&conn, &copy).map(|_| ()), replace(&conn, &copy)] {
        assert!(matches!(result, Err(Error::DamagedDatabase)), "{result:?}");
    }
    assert_eq!(bytes(&copy), before);
}

#[test]
fn foreign_file_is_not_overwritten() {
    let f = Fixture::with_old_copy();
    let sqlite = |sql: &str| {
        let path = f.dir.path().join("other.db");
        put(&path, b"");
        let conn = open_copy(&path);
        conn.execute_batch(sql).unwrap();
        conn.close().unwrap();
        bytes(&path)
    };
    let newer = {
        let conn = open_copy(&f.copy());
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        conn.close().unwrap();
        bytes(&f.copy())
    };
    let same_version = format!("CREATE TABLE other (x); PRAGMA user_version = {SCHEMA_VERSION};");
    let no_table = "CREATE TABLE other (x); DROP TABLE other;";
    let cases = [
        ("1바이트", vec![b'x'; 1], "NotADatabase"),
        ("511바이트", vec![b'x'; 511], "NotADatabase"),
        ("9000바이트", vec![b'x'; 9000], "NotADatabase"),
        (
            "다른 DB",
            sqlite("CREATE TABLE other (x);"),
            "ForeignDatabase",
        ),
        ("버전이 같은 DB", sqlite(&same_version), "ForeignDatabase"),
        ("표가 없는 DB", sqlite(no_table), "ForeignDatabase"),
        ("더 새 버전", newer, "NewerVersion"),
    ];
    for (name, content, expected) in cases {
        put(&f.copy(), &content);
        // 사본이 DB 파일로 보이지 않아도 지금 쓰는 DB의 손상과 헷갈리면 안 된다.
        let from_daily = match expected {
            "NotADatabase" => "DamagedBackup",
            other => other,
        };
        for (result, expected) in [
            (daily(&f.conn, &f.copy()).map(|_| ()), from_daily),
            (replace(&f.conn, &f.copy()), expected),
        ] {
            let err = format!("{:?}", result.expect_err(name));
            assert!(err.starts_with(expected), "{name}: {err}");
            assert!(bytes(&f.copy()) == content, "{name}: 내용이 바뀌었다");
        }
    }
}

#[test]
fn database_itself_is_refused_as_the_copy() {
    let f = Fixture::with_old_copy();
    let saved = f.content();
    std::fs::create_dir(f.dir.path().join("sub")).unwrap();
    let detour = f.dir.path().join("sub").join("..").join("meta.db");
    for copy in [f.db(), detour] {
        for result in [daily(&f.conn, &copy).map(|_| ()), replace(&f.conn, &copy)] {
            assert!(matches!(result, Err(Error::BackupIsDatabase)), "{result:?}");
        }
    }
    assert_eq!(f.content(), saved);
}

#[test]
fn unusable_target_is_an_error() {
    let mut f = Fixture::with_old_copy();
    let saved = f.content();
    let missing = f.dir.path().join("missing");
    for copy in [f.dir.path(), &missing.join("copy.db")] {
        assert!(daily(&f.conn, copy).is_err(), "{copy:?}");
    }
    // 실제 경로를 확인하지 못한 사본을 없는 사본으로 보면 안 된다.
    let unreadable = f.dir.path().join("a\0b");
    for result in [
        daily(&f.conn, &unreadable).map(|_| ()),
        replace(&f.conn, &unreadable),
        restore(&mut f.conn, &unreadable),
    ] {
        assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
    }
    assert!(!missing.exists());
    assert_eq!(f.content(), saved);
    // 실패한 뒤에도 같은 연결로 다시 백업할 수 있어야 한다.
    assert_eq!(f.daily(), Outcome::Made);
}

/// 권한이 없어 크기조차 읽지 못하는 사본을 없는 사본으로 보고 새로 만들면 안 된다.
#[cfg(unix)]
#[test]
fn copy_with_unreadable_metadata_is_left_alone() {
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};
    let f = Fixture::with_old_copy();
    let folder = f.dir.path().join("sub");
    std::fs::create_dir(&folder).unwrap();
    let copy = folder.join("copy.db");
    let before = bytes(&f.copy());
    put(&copy, &before);
    // 복구가 거부되지 않도록 태그와 메모가 없는 DB를 쓴다.
    let mut empty = Fixture::new();

    set_permissions(&folder, Permissions::from_mode(0o000));
    let results = [
        daily(&f.conn, &copy).map(|_| ()),
        replace(&f.conn, &copy),
        restore(&mut empty.conn, &copy),
    ];
    // 되돌리지 않으면 임시 폴더를 지울 수 없다.
    set_permissions(&folder, Permissions::from_mode(0o700));
    for result in results {
        assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
    }
    assert_eq!(bytes(&copy), before);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn locked_copy_is_left_alone() {
    let f = Fixture::with_old_copy();
    let before = bytes(&f.copy());
    let other = open_copy(&f.copy());
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let result = daily(&f.conn, &f.copy());
    assert!(
        matches!(&result, Err(Error::Sqlite(e))
            if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)),
        "{result:?}"
    );
    other.close().unwrap();
    assert_eq!(bytes(&f.copy()), before);
    assert_eq!(f.daily(), Outcome::Made);
}

/// DB 파일을 잃고 새로 시작한 경우. 훑은 파일의 번호는 이전과 같을 수 있다.
#[test]
fn empty_db_does_not_replace_the_copy() {
    let past = "2000-01-01";
    for (past_day, tagged) in [(true, false), (false, false), (true, true)] {
        let f = Fixture::with_old_copy();
        let mut new = Fixture::new();
        let a = new.file("a");
        if tagged {
            new.tag(a, "새 태그");
        }
        let today = text(&f.conn, "SELECT date('now', 'localtime')");
        f.set_day(if past_day { past } else { &today });
        let before = f.copy_state();
        let outcome = daily(&new.conn, &f.copy()).unwrap();
        assert_eq!(outcome, Outcome::Kept { lost: 2, total: 2 });
        assert_eq!(f.copy_state(), before);
        assert_eq!(f.copy_content(), f.content());
    }
}

/// 답하기 전에 새로 쓴 메모가 많아져도 사본의 원래 메모를 덮어쓰면 안 된다.
#[test]
fn kept_copy_waits_for_an_answer() {
    let (old, new) = (Fixture::new(), Fixture::new());
    let mut files = Vec::new();
    for name in ["a", "b", "c", "d"] {
        set_memo(&old.conn, old.file(name), "", "원래 메모").unwrap();
        files.push(new.file(name));
    }
    assert_eq!(old.daily(), Outcome::Made);
    let kept = Outcome::Kept { lost: 4, total: 4 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    assert_eq!(old.copy_files().len(), 1);
    let mode = text(&open_copy(&old.copy()), "PRAGMA journal_mode");
    assert_eq!(mode, "delete");

    let today = text(&old.conn, "SELECT date('now', 'localtime')");
    let days = ["2000-01-01", "2000-01-05", &today, "9999-12-31"];
    for (file, day) in files.into_iter().zip(days) {
        set_memo(&new.conn, file, "", "새 메모").unwrap();
        old.set_day(day);
        let before = old.copy_state();
        assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept, "{day}");
        assert_eq!(old.copy_state(), before);
        assert_eq!(old.copy_content(), old.content());
    }

    replace(&new.conn, &old.copy()).unwrap();
    assert_eq!(old.copy_content(), new.content());
    let next = daily(&new.conn, &old.copy()).unwrap();
    assert!(
        matches!(next, Outcome::Made | Outcome::AlreadyMade),
        "{next:?}"
    );
}

/// 처음 센 수를 그대로 내야 한다. 다시 세면 잃은 것이 하나로 줄어 사본을 덮어쓴다.
#[test]
fn stored_counts_survive_when_some_remain() {
    let (old, new) = (Fixture::new(), Fixture::new());
    let mut files = Vec::new();
    for name in ["a", "b", "c", "d"] {
        set_memo(&old.conn, old.file(name), "", "원래 메모").unwrap();
        files.push(new.file(name));
    }
    assert_eq!(old.daily(), Outcome::Made);
    old.set_day("2000-01-01");
    set_memo(&new.conn, files[0], "", "원래 메모").unwrap();
    let kept = Outcome::Kept { lost: 3, total: 4 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);

    let before = old.copy_state();
    for file in &files[1..3] {
        set_memo(&new.conn, *file, "", "새 메모").unwrap();
        assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
        assert_eq!(old.copy_state(), before);
    }
}

/// 거부된 복구는 물음에 답한 것이 아니므로 표시가 남아야 한다.
#[test]
fn refused_restore_still_reports_kept() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    let a = new.file("a");
    new.tag(a, "새 태그");
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    let before = bytes(&old.copy());

    let result = restore(&mut new.conn, &old.copy());
    assert!(matches!(result, Err(Error::HasAnnotations)), "{result:?}");
    // 표시가 지워졌다면 다시 비교해서 잃은 것이 절반이라고 보고 사본을 덮어쓴다.
    set_memo(&new.conn, a, "", "새 메모").unwrap();
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    assert_eq!(bytes(&old.copy()), before);
}

#[test]
fn restore_answers_a_kept_copy() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    restore(&mut new.conn, &old.copy()).unwrap();
    set_memo(&new.conn, 1, "메모", "고친 메모").unwrap();
    assert_eq!(old.day(), "2000-01-01");
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), Outcome::Made);
    assert_eq!(old.copy_content(), new.content());
}

/// 사용자가 물음에 답하는 대신 사본을 DB 자리에 직접 옮겨 놓은 경우.
#[test]
fn kept_copy_used_as_the_db_can_be_replaced() {
    let old = Fixture::with_old_copy();
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&Fixture::new().conn, &old.copy()).unwrap(), kept);
    let moved = old.dir.path().join("moved.db");
    put(&moved, &bytes(&old.copy()));
    let conn = db::open(&moved).unwrap();
    assert_eq!(daily(&conn, &old.copy()).unwrap(), kept);
    replace(&conn, &old.copy()).unwrap();
    let next = daily(&conn, &old.copy()).unwrap();
    assert!(
        matches!(next, Outcome::Made | Outcome::AlreadyMade),
        "{next:?}"
    );
}

/// 사본에 쓸 수 없어도 잃었다고 알리고, 복구도 할 수 있어야 한다.
#[test]
fn read_only_copy_is_still_reported_and_restored() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    let kept = Outcome::Kept { lost: 2, total: 2 };
    let writable = std::fs::metadata(old.copy()).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);

    set_permissions(&old.copy(), read_only.clone());
    let before = bytes(&old.copy());
    let outcome = daily(&new.conn, &old.copy());
    assert_eq!(bytes(&old.copy()), before);
    set_permissions(&old.copy(), writable.clone());
    let unmarked = Outcome::KeptUnmarked { lost: 2, total: 2 };
    assert_eq!(outcome.unwrap(), unmarked);

    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    set_permissions(&old.copy(), read_only);
    let restored = restore(&mut new.conn, &old.copy());
    // Windows에서는 읽기 전용 파일이 있으면 임시 폴더를 지울 수 없다.
    set_permissions(&old.copy(), writable);
    restored.unwrap();
    assert_eq!(new.content(), old.content());
}

/// DB를 잃고 다시 훑으면 같은 번호가 다른 파일에 붙을 수 있다.
#[test]
fn memo_on_another_file_with_the_same_number_does_not_count() {
    let old = Fixture::new();
    for name in ["계약서.pdf", "세금.xlsx"] {
        set_memo(&old.conn, old.file(name), "", "메모").unwrap();
    }
    assert_eq!(old.daily(), Outcome::Made);
    old.set_day("2000-01-01");
    let before = old.copy_state();

    let new = Fixture::new();
    let photo = new.file("가족사진.jpg");
    new.file("계약서.pdf");
    new.file("세금.xlsx");
    set_memo(&new.conn, photo, "", "메모").unwrap();
    let outcome = daily(&new.conn, &old.copy()).unwrap();
    assert_eq!(outcome, Outcome::Kept { lost: 2, total: 2 });
    assert_eq!(old.copy_state(), before);
}

#[test]
fn tag_on_another_file_with_the_same_number_does_not_count() {
    let mut old = Fixture::new();
    old.file("f1");
    for name in ["f2", "f3", "f4"] {
        let id = old.file(name);
        old.tag(id, "중요");
    }
    assert_eq!(old.daily(), Outcome::Made);
    old.set_day("2000-01-01");
    let before = old.copy_state();

    let mut new = Fixture::new();
    new.file("a1");
    let a2 = new.file("a2");
    let f4 = new.file("f4");
    new.tag(a2, "중요");
    new.tag(f4, "중요");
    let outcome = daily(&new.conn, &old.copy()).unwrap();
    assert_eq!(outcome, Outcome::Kept { lost: 2, total: 3 });
    assert_eq!(old.copy_state(), before);
}

#[test]
fn another_tag_on_the_same_file_id_does_not_count() {
    let (mut old, mut new) = (Fixture::new(), Fixture::new());
    for (f, path, tag) in [(&mut old, "a", "중요"), (&mut new, "b", "다른 태그")] {
        let file = f.file(path);
        f.set_id(file, (1, 7));
        f.tag(file, tag);
    }
    assert_eq!(old.daily(), Outcome::Made);
    let outcome = daily(&new.conn, &old.copy()).unwrap();
    assert_eq!(outcome, Outcome::Kept { lost: 1, total: 1 });
}

#[test]
fn memo_on_a_path_that_changed_case_is_not_lost() {
    let (old, new) = (Fixture::new(), Fixture::new());
    set_memo(&old.conn, old.file("폴더/A.pdf"), "", "메모").unwrap();
    set_memo(&new.conn, new.file("폴더/a.PDF"), "", "메모").unwrap();
    assert_eq!(old.daily(), Outcome::Made);
    old.set_day("2000-01-01");
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), Outcome::Made);
}

/// 새 DB에서 같은 파일을 경로나 파일 ID로 알아보는지. 행 번호는 모두 다르다.
#[test]
fn same_file_is_found_by_path_or_file_id() {
    let (saved, lost) = (Outcome::Made, Outcome::Kept { lost: 1, total: 1 });
    let id = Some((1, 7));
    for (old_id, path, new_id, expected) in [
        (None, "폴더/A.pdf", None, saved),
        (id, "폴더/A.pdf", None, saved),
        (id, "폴더/a.PDF", None, saved),
        (id, "옮긴 곳/b.pdf", id, saved),
        (id, "옮긴 곳/b.pdf", Some((2, 7)), lost),
        (id, "옮긴 곳/b.pdf", Some((1, 8)), lost),
        (id, "옮긴 곳/b.pdf", None, lost),
        (None, "옮긴 곳/b.pdf", None, lost),
    ] {
        let mut old = Fixture::new();
        let file = old.file("폴더/A.pdf");
        old.tag(file, "중요");
        if let Some(id) = old_id {
            old.set_id(file, id);
        }
        assert_eq!(old.daily(), Outcome::Made);
        old.set_day("2000-01-01");

        let mut new = Fixture::new();
        new.file("다른 파일");
        let file = new.file(path);
        new.tag(file, "중요");
        if let Some(id) = new_id {
            new.set_id(file, id);
        }
        let outcome = daily(&new.conn, &old.copy()).unwrap();
        assert_eq!(outcome, expected, "{old_id:?} {path} {new_id:?}");
    }
}

#[test]
fn exactly_half_lost_still_updates_the_copy() {
    for (lost, expected) in [(2, Outcome::Made), (3, Outcome::Kept { lost: 3, total: 4 })] {
        let mut f = Fixture::with_old_copy();
        let a = f.file("b");
        f.tag(a, "x");
        f.tag(a, "y");
        assert_eq!(f.daily(), Outcome::Made);
        f.set_day("2000-01-01");
        let saved = f.content();

        let sql = "DELETE FROM file_tags WHERE (file_id, tag_id) IN
                   (SELECT file_id, tag_id FROM file_tags LIMIT ?1)";
        f.conn.execute(sql, [lost]).unwrap();
        assert_eq!(f.content().len(), 4 - lost as usize);
        assert_eq!(f.daily(), expected);
        let now = if lost == 2 { f.content() } else { saved };
        assert_eq!(f.copy_content(), now);
    }
}

/// 파일 이름, 태그 철자, 메모 내용을 바꾼 것은 잃은 것이 아니다.
#[test]
fn removing_a_few_tags_still_updates_the_copy() {
    let mut f = Fixture::new();
    let a = f.file("a");
    // 다시 훑기는 파일 ID가 같을 때만 행의 경로를 바꾼다.
    f.set_id(a, (1, 7));
    f.tag(a, "Tax");
    f.tag(a, "x");
    set_memo(&f.conn, a, "", "메모").unwrap();
    f.daily();
    f.set_day("2000-01-01");

    remove_tag(&mut f.conn, a, "x").unwrap();
    remove_tag(&mut f.conn, a, "Tax").unwrap();
    f.tag(a, "TAX");
    set_memo(&f.conn, a, "메모", "고친 메모").unwrap();
    f.conn
        .execute("UPDATE files SET path = 'z', path_key = 'z'", [])
        .unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.copy_content(), ["z#TAX", "z=고친 메모"]);
}

#[test]
fn replace_overwrites_a_kept_copy() {
    let f = Fixture::with_old_copy();
    f.conn
        .execute_batch("DELETE FROM file_tags; UPDATE files SET memo = '';")
        .unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 2, total: 2 });
    replace(&f.conn, &f.copy()).unwrap();
    assert!(f.copy_content().is_empty());
    assert_ne!(f.day(), "2000-01-01");
}

/// 비교할 수 없는 사본을 말없이 덮어쓰지는 않지만, 사용자가 고르면 바꿀 수 있어야 한다.
#[test]
fn damaged_copy_is_only_overwritten_by_replace() {
    // 태그와 메모를 읽다가, 또는 만든 날을 읽다가 손상을 만난다.
    for table in ["files", "backup"] {
        let f = Fixture::with_old_copy();
        damage(&f.copy(), table);
        let before = bytes(&f.copy());
        let result = daily(&f.conn, &f.copy());
        assert!(
            matches!(result, Err(Error::DamagedBackup)),
            "{table}: {result:?}"
        );
        assert_eq!(bytes(&f.copy()), before);
        replace(&f.conn, &f.copy()).unwrap();
        assert_eq!(f.copy_content(), f.content());
    }
}

/// 비교하다 만난 손상이라도 지금 쓰는 DB의 것이면 사본의 손상으로 알리면 안 된다.
#[test]
fn damage_in_the_db_is_not_blamed_on_the_copy() {
    let f = Fixture::with_old_copy();
    let (db, copy) = (f.db(), f.copy());
    let before = bytes(&copy);
    let Fixture { conn, dir: _dir } = f;
    conn.close().unwrap();
    damage(&db, "files");

    let conn = db::open(&db).unwrap();
    let err = daily(&conn, &copy).unwrap_err();
    assert!(err.is_damaged_db(), "{err:?}");
    assert_eq!(bytes(&copy), before);
}

/// 손상되었지만 SQLite가 손상이라고 알려 주지 않는 내용.
const BROKEN: [&str; 5] = [
    "UPDATE files SET path_key = CAST(x'ff' AS TEXT)",
    "UPDATE tags SET name_key = CAST(x'ff' AS TEXT)",
    "DROP TABLE file_tags",
    "ALTER TABLE files DROP COLUMN volume_serial",
    "ALTER TABLE files DROP COLUMN memo",
];

#[test]
fn unreadable_copy_is_reported_as_damaged_and_kept() {
    let only_in_a_copy = [
        "DROP TABLE backup; CREATE TABLE backup (other)",
        "DROP TABLE backup; CREATE TABLE backup (day); INSERT INTO backup VALUES (x'00')",
        "CREATE TABLE kept (other)",
        "CREATE TABLE kept (lost, total); INSERT INTO kept VALUES ('a', 'b')",
        "CREATE TABLE kept (lost, total); INSERT INTO kept VALUES (-1, 2)",
    ];
    for sql in BROKEN.into_iter().chain(only_in_a_copy) {
        let f = Fixture::with_old_copy();
        open_copy(&f.copy()).execute_batch(sql).unwrap();
        let before = bytes(&f.copy());
        let result = daily(&f.conn, &f.copy());
        assert!(
            matches!(result, Err(Error::DamagedBackup)),
            "{sql}: {result:?}"
        );
        assert_eq!(bytes(&f.copy()), before, "{sql}");
    }

    let (old, new) = (Fixture::with_old_copy(), Fixture::new());
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    damage(&old.copy(), "kept");
    let before = bytes(&old.copy());
    let result = daily(&new.conn, &old.copy());
    assert!(matches!(result, Err(Error::DamagedBackup)), "{result:?}");
    assert_eq!(bytes(&old.copy()), before);
}

#[test]
fn unreadable_db_is_not_blamed_on_the_copy() {
    for sql in BROKEN {
        let f = Fixture::with_old_copy();
        f.conn.execute_batch(sql).unwrap();
        let before = bytes(&f.copy());
        let result = daily(&f.conn, &f.copy());
        assert!(
            matches!(result, Err(Error::Sqlite(_) | Error::DamagedDatabase)),
            "{sql}: {result:?}"
        );
        assert_eq!(bytes(&f.copy()), before, "{sql}");
    }
}

/// 지금 DB의 검사를 마친 뒤 사본에 쓰다 난 오류는 지금 DB의 손상으로 보이면 안 된다.
#[test]
fn error_after_copying_is_not_blamed_on_the_db() {
    let f = Fixture::with_old_copy();
    // 복사된 표에 날짜를 쓸 열이 없다.
    f.conn.execute_batch("CREATE TABLE backup (other)").unwrap();
    let result = daily(&f.conn, &f.copy());
    assert!(matches!(result, Err(Error::DamagedBackup)), "{result:?}");
    assert_eq!(f.copy_content(), f.content());
}

/// 잠긴 사본은 읽을 수 있지만 답을 기다린다고 표시할 수 없다.
#[test]
fn locked_copy_is_still_reported() {
    let (old, new) = (Fixture::with_old_copy(), Fixture::new());
    let before = bytes(&old.copy());
    let other = open_copy(&old.copy());
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let outcome = daily(&new.conn, &old.copy()).unwrap();
    assert_eq!(outcome, Outcome::KeptUnmarked { lost: 2, total: 2 });
    other.close().unwrap();
    assert_eq!(bytes(&old.copy()), before);
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
}

/// 버전 번호가 깨져 음수가 된 사본도 비교하지 않고 덮어쓰면 안 된다.
#[test]
fn copy_with_a_negative_version_is_still_compared() {
    let (old, new) = (Fixture::with_old_copy(), Fixture::new());
    open_copy(&old.copy())
        .pragma_update(None, "user_version", -1)
        .unwrap();
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
}

/// 모든 표의 모든 값.
fn dump(conn: &Connection) -> Vec<String> {
    let mut rows = Vec::new();
    let tables = [
        "roots",
        "files",
        "tags",
        "file_tags",
        "folders",
        "folder_files",
        "notes",
        "folder_notes",
        "not_same",
        "file_labels",
    ];
    for table in tables {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut found = stmt.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values: Vec<_> = (0..columns).map(|i| row.get_ref_unwrap(i)).collect();
            rows.push(format!("{table} {values:?}"));
        }
    }
    rows
}

#[test]
fn lost_db_is_restored_from_the_copy() {
    let mut old = Fixture::with_old_copy();
    old.conn
        .execute("INSERT INTO roots VALUES (7, '뺀 폴더', 0)", [])
        .unwrap();
    let id = old.file("한글.txt");
    old.conn
        .execute(
            "UPDATE files SET root_id = 7, file_id = x'01ff', missing = 1 WHERE id = ?1",
            [id],
        )
        .unwrap();
    old.tag(id, "계약");
    old.tag(id, "세금");
    let other = old.file("다른 파일");
    refuse(&mut old.conn, id, &[other]).unwrap();
    assert_eq!(old.daily(), Outcome::Made);
    let before = bytes(&old.copy());

    // 새로 만든 DB에 폴더를 등록하고 훑기까지 한 뒤여도 된다.
    let mut new = Fixture::new();
    new.file("b");
    restore(&mut new.conn, &old.copy()).unwrap();
    assert_eq!(dump(&new.conn), dump(&old.conn));
    assert_eq!(bytes(&old.copy()), before);
    let tables = "SELECT group_concat(name) FROM
                  (SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name)";
    assert_eq!(
        text(&new.conn, tables),
        "file_labels,file_tags,files,folder_files,folder_notes,folders,not_same,notes,roots,tags"
    );

    new.tag(id, "복구 뒤");
    let next = daily(&new.conn, &old.copy()).unwrap();
    assert!(
        matches!(next, Outcome::Made | Outcome::AlreadyMade),
        "{next:?}"
    );
}

#[test]
fn restore_refuses_a_db_with_tags_or_memos() {
    let old = Fixture::with_old_copy();
    for only_memo in [true, false] {
        let mut new = Fixture::new();
        let b = new.file("b");
        if only_memo {
            set_memo(&new.conn, b, "", "새 메모").unwrap();
        } else {
            new.tag(b, "새 태그");
        }
        let before = dump(&new.conn);
        let result = restore(&mut new.conn, &old.copy());
        assert!(matches!(result, Err(Error::HasAnnotations)), "{result:?}");
        assert_eq!(dump(&new.conn), before);
    }
}

impl Fixture {
    /// 폴더 '위'와 그 안의 '안', '안'에 든 파일 `b`와 노트가 있고 사본도 만든 상태. 태그와
    /// 메모는 없다. 사본의 날짜는 지난날이다.
    fn with_folders() -> Self {
        let f = Self::new();
        let b = f.file("b");
        // 안쪽 폴더의 번호가 더 작아도 되살아나야 한다.
        f.conn
            .execute_batch(&format!(
                "INSERT INTO folders (id, name) VALUES (5, '위');
                 INSERT INTO folders (id, parent_id, name) VALUES (2, 5, '안');
                 INSERT INTO folder_files VALUES (2, {b});
                 INSERT INTO notes (id, title, body) VALUES (3, '제목', '본문');
                 INSERT INTO folder_notes VALUES (2, 3);"
            ))
            .unwrap();
        assert_eq!(f.daily(), Outcome::Made);
        f.set_day("2000-01-01");
        f
    }

    /// 견준 결과의 사본의 수, 잃은 수, 지금 수.
    fn compared(&self) -> (usize, usize, usize) {
        let c = compare(&self.conn, &self.copy()).unwrap();
        (c.saved, c.lost, c.now)
    }
}

/// 태그 `tags`개와 메모 둘, 폴더 둘과 노트 둘, 연결 `links`개가 있고 사본도 만든 상태.
fn with_groups(tags: u32, links: u32) -> Fixture {
    let f = Fixture::new();
    for i in 0..tags.max(links) {
        f.file(&format!("f{i}"));
    }
    f.conn
        .execute_batch(&format!(
            "UPDATE files SET memo = '메모' WHERE id <= 2;
             INSERT INTO tags VALUES (1, 'x', 'x');
             INSERT INTO file_tags SELECT id, 1 FROM files WHERE id <= {tags};
             INSERT INTO folders (id, name) VALUES (1, '가'), (2, '나');
             INSERT INTO notes (id, title) VALUES (1, '다'), (2, '라');
             INSERT INTO folder_notes VALUES (1, 1), (2, 2);
             INSERT INTO folder_files SELECT 1, id FROM files WHERE id <= {links};"
        ))
        .unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    f.set_day("2000-01-01");
    f
}

const LOSE_FOLDERS: &str = "DELETE FROM folder_notes; DELETE FROM notes;
                            DELETE FROM folder_files; DELETE FROM folders;";

/// 한 묶음을 모두 잃었는데 다른 묶음이 많다고 해서 사본을 덮어쓰면 안 된다.
#[test]
fn losing_one_group_is_not_hidden_by_the_others() {
    let lose_tags = "DELETE FROM file_tags; UPDATE files SET memo = '';";
    let mut overwritten = vec![];
    for (state, tags, links, sql) in [
        ("태그와 메모", 2, 40, lose_tags),
        ("폴더와 노트", 38, 0, LOSE_FOLDERS),
        ("연결", 34, 4, "DELETE FROM folder_files;"),
    ] {
        let f = with_groups(tags, links);
        let total = (tags + 2 + 4 + links) as usize;
        let before = f.copy_state();
        f.conn.execute_batch(sql).unwrap();
        assert_eq!(f.compared().1, 4, "{state}");
        // 수는 묶음이 아니라 모든 항목의 합계다.
        let kept = f.daily() == Outcome::Kept { lost: 4, total };
        if !kept || f.copy_state() != before {
            overwritten.push(state);
        }
    }
    assert!(overwritten.is_empty(), "{overwritten:?}");
}

#[test]
fn exactly_half_of_every_group_still_updates_the_copy() {
    let half = "DELETE FROM file_tags; DELETE FROM folder_notes; DELETE FROM notes;
                DELETE FROM folder_files WHERE file_id <= 2;";
    for (one_more, lost) in [
        ("", 6),
        ("UPDATE files SET memo = '' WHERE id = 1", 7),
        ("DELETE FROM folders WHERE id = 2", 7),
        ("DELETE FROM folder_files WHERE file_id = 3", 7),
    ] {
        let f = with_groups(2, 4);
        f.conn.execute_batch(half).unwrap();
        f.conn.execute_batch(one_more).unwrap();
        assert_eq!(f.compared().1, lost, "{one_more}");
        let expected = match lost {
            6 => Outcome::Made,
            _ => Outcome::Kept { lost, total: 12 },
        };
        assert_eq!(f.daily(), expected, "{one_more}");
    }
}

#[test]
fn folders_links_and_notes_are_restored() {
    let old = Fixture::with_folders();
    // 폴더 둘, 연결 하나, 노트 하나.
    assert_eq!(restorable(&old.copy()).unwrap(), 4);
    let mut new = Fixture::new();
    new.file("c");
    let kept = Outcome::Kept { lost: 4, total: 4 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
    restore(&mut new.conn, &old.copy()).unwrap();
    assert_eq!(dump(&new.conn), dump(&old.conn));
    assert_eq!(compare(&new.conn, &old.copy()).unwrap().lost, 0);
}

#[test]
fn editing_folders_and_notes_loses_nothing_but_removing_does() {
    let f = Fixture::with_folders();
    assert_eq!(f.compared(), (4, 0, 4));
    f.conn
        .execute_batch(
            "UPDATE folders SET name = name || ' 고침', parent_id = NULL;
             UPDATE notes SET title = '고침', body = '';
             UPDATE files SET path = 'B', path_key = 'b';",
        )
        .unwrap();
    assert_eq!(f.compared(), (4, 0, 4));

    // 노트를 옮기거나 다른 폴더에도 두는 것은 잃거나 얻는 것이 아니다.
    for sql in [
        "INSERT INTO folder_notes VALUES (5, 3)",
        "DELETE FROM folder_notes WHERE folder_id = 2",
    ] {
        f.conn.execute(sql, []).unwrap();
        assert_eq!(f.compared(), (4, 0, 4), "{sql}");
    }

    // 같은 번호와 이름으로 다시 만들어도 다른 노트다.
    f.conn
        .execute_batch(
            "DELETE FROM folder_notes; DELETE FROM notes;
             INSERT INTO notes (id, title) VALUES (3, '고침');
             INSERT INTO folder_notes VALUES (2, 3);",
        )
        .unwrap();
    assert_eq!(f.compared(), (4, 1, 4));
    // 파일도 어느 폴더에 있든 한 번만 센다.
    for sql in [
        "UPDATE folder_files SET folder_id = 5",
        "INSERT INTO folder_files VALUES (2, 1)",
    ] {
        f.conn.execute(sql, []).unwrap();
        assert_eq!(f.compared(), (4, 1, 4), "{sql}");
    }
    // 다른 파일이면 잃은 것이다.
    f.conn
        .execute("UPDATE files SET path_key = '다른 곳'", [])
        .unwrap();
    assert_eq!(f.compared(), (4, 2, 4));
    f.conn.execute_batch(LOSE_FOLDERS).unwrap();
    assert_eq!(f.compared(), (4, 4, 0));
    assert_eq!(f.daily(), Outcome::Kept { lost: 4, total: 4 });
}

/// 파일을 다른 폴더로 옮긴 것은 잃은 것이 아니다. 어느 폴더에도 없게 된 파일만 잃은 것이다.
#[test]
fn moving_files_is_not_losing_them_but_taking_them_out_is() {
    let of = |ids: std::ops::RangeInclusive<i64>| ids.map(Item::File).collect::<Vec<_>>();
    let mut f = with_groups(0, 8);
    move_items(&mut f.conn, &of(1..=7), Some(1), Some(2)).unwrap();
    copy_items(&mut f.conn, &of(8..=8), 2).unwrap();
    // 메모 둘, 폴더 둘, 노트 둘, 파일 여덟.
    assert_eq!(f.compared(), (14, 0, 14));
    assert_eq!(f.daily(), Outcome::Made);
    f.set_day("2000-01-01");

    // 두 폴더에 있는 파일은 한 곳에서 빼도 남아 있다.
    remove_file(&mut f.conn, 1, 8).unwrap();
    for id in 1..=4 {
        remove_file(&mut f.conn, 2, id).unwrap();
    }
    assert_eq!(f.compared(), (14, 4, 10));
    remove_file(&mut f.conn, 2, 5).unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 5, total: 14 });
}

/// 이전 버전의 사본도 같은 방법으로 센다.
#[test]
fn moving_a_file_loses_nothing_from_a_version_2_copy() {
    let f = Fixture::new();
    let upgraded = f.dir.path().join("upgraded.db");
    put_v2_copy(&upgraded);
    let mut conn = db::open(&upgraded).unwrap();
    put_v2_copy(&f.copy());
    let lost = |conn: &Connection| compare(conn, &f.copy()).unwrap().lost;
    move_items(&mut conn, &[Item::File(1)], Some(2), Some(5)).unwrap();
    assert_eq!(lost(&conn), 0);
    move_items(&mut conn, &[Item::Folder(2)], Some(5), None).unwrap();
    assert_eq!(lost(&conn), 0);
    remove_file(&mut conn, 5, 1).unwrap();
    assert_eq!(lost(&conn), 1);
    let kept = daily(&conn, &f.copy()).unwrap();
    assert_eq!(kept, Outcome::Kept { lost: 1, total: 8 });
}

/// 옮긴 파일은 경로가 달라도 파일 ID로 알아본다.
#[test]
fn link_to_a_moved_file_is_not_lost() {
    let f = Fixture::with_folders();
    f.set_id(1, (1, 7));
    assert_eq!(f.daily(), Outcome::Made);
    f.conn
        .execute("UPDATE files SET path_key = '옮긴 곳'", [])
        .unwrap();
    assert_eq!(f.compared(), (4, 0, 4));
    f.set_id(1, (1, 8));
    assert_eq!(f.compared(), (4, 1, 4));
}

#[test]
fn restore_refuses_a_db_with_only_a_folder() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    new.conn
        .execute("INSERT INTO folders (name) VALUES ('폴더')", [])
        .unwrap();
    let before = dump(&new.conn);
    let result = restore(&mut new.conn, &old.copy());
    assert!(matches!(result, Err(Error::HasAnnotations)), "{result:?}");
    assert_eq!(dump(&new.conn), before);
}

/// 버전 1 프로그램이 만든 사본을 둔다. 파일 `a`에 태그와 메모가 있고 날짜는 지난날이다.
fn put_v1_copy(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(include_str!("schema_v1.sql")).unwrap();
    conn.execute_batch(
        "CREATE TABLE backup (day TEXT NOT NULL) STRICT;
         INSERT INTO backup VALUES ('2000-01-01');",
    )
    .unwrap();
    conn.close().unwrap();
}

#[test]
fn version_1_copy_is_compared_and_updated() {
    let f = Fixture::with_folders();
    put(&f.copy(), b"");
    put_v1_copy(&f.copy());
    // 지금 DB에는 파일 `a`가 없다.
    assert_eq!(f.compared(), (2, 2, 4));
    let mut f = f;
    let a = f.file("a");
    f.tag(a, "계약");
    set_memo(&f.conn, a, "", "메모").unwrap();
    assert_eq!(f.compared(), (2, 0, 6));
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(dump(&open_copy(&f.copy())), dump(&f.conn));
    assert_eq!(f.compared(), (6, 0, 6));
}

#[test]
fn version_1_copy_is_restored() {
    let mut f = Fixture::new();
    f.file("b");
    put_v1_copy(&f.copy());
    let before = bytes(&f.copy());
    assert_eq!(restorable(&f.copy()).unwrap(), 2);
    assert_eq!(f.daily(), Outcome::Kept { lost: 2, total: 2 });
    let copy = f.copy();
    put(&copy, &before);
    restore(&mut f.conn, &copy).unwrap();
    assert_eq!(f.content(), ["a#계약", "a=메모"]);
    // 사본은 버전 1 그대로이고, 되살린 DB는 새 표를 쓸 수 있다.
    assert_eq!(bytes(&copy), before);
    let folder = file_tidy_core::organize::add_folder(&mut f.conn, None, "폴더").unwrap();
    f.conn
        .execute("INSERT INTO folder_files VALUES (?1, 1)", [folder])
        .unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.compared(), (4, 0, 4));
}

/// 버전 2 프로그램이 만든 사본을 둔다. 버전 1의 것에 폴더 둘과 연결 하나, 노트 셋이 더 있다.
fn put_v2_copy(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(include_str!("schema_v2.sql")).unwrap();
    conn.execute_batch(
        "CREATE TABLE backup (day TEXT NOT NULL) STRICT;
         INSERT INTO backup VALUES ('2000-01-01');",
    )
    .unwrap();
    conn.close().unwrap();
}

#[test]
fn version_2_copy_is_compared_and_updated() {
    let f = Fixture::new();
    // 지금 DB는 같은 버전 2의 DB를 새 버전으로 바꾼 것이다.
    let upgraded = f.dir.path().join("upgraded.db");
    put_v2_copy(&upgraded);
    let conn = db::open(&upgraded).unwrap();
    put_v2_copy(&f.copy());
    let compared = |conn: &Connection| {
        let c = compare(conn, &f.copy()).unwrap();
        (c.saved, c.lost, c.now)
    };
    assert_eq!(compared(&conn), (8, 0, 8));
    conn.execute_batch("UPDATE folder_notes SET folder_id = 5")
        .unwrap();
    assert_eq!(compared(&conn), (8, 0, 8));
    conn.execute_batch(
        "DELETE FROM folder_notes WHERE note_id = 7; DELETE FROM notes WHERE id = 7",
    )
    .unwrap();
    assert_eq!(compared(&conn), (8, 1, 7));
    assert_eq!(daily(&conn, &f.copy()).unwrap(), Outcome::Made);
    assert_eq!(dump(&open_copy(&f.copy())), dump(&conn));
    assert_eq!(compared(&conn), (7, 0, 7));
}

#[test]
fn version_2_copy_is_restored() {
    let mut f = Fixture::new();
    f.file("b");
    put_v2_copy(&f.copy());
    let before = bytes(&f.copy());
    assert_eq!(restorable(&f.copy()).unwrap(), 8);
    let copy = f.copy();
    restore(&mut f.conn, &copy).unwrap();
    // 사본은 버전 2 그대로이고, 노트는 모두 제자리에 있다.
    assert_eq!(bytes(&copy), before);
    assert_eq!(f.content(), ["a#계약", "a=메모"]);
    let notes = "SELECT group_concat(folder_id || hex(uid) || title || '=' || body) FROM
                 (SELECT * FROM folder_notes l JOIN notes n ON n.id = l.note_id
                  ORDER BY folder_id, note_id)";
    assert_eq!(text(&f.conn, notes), "213회의=첫 줄,217예산=표,514할 일=");
    let folders = "SELECT group_concat(id || hex(uid) || name) FROM
                   (SELECT * FROM folders ORDER BY id)";
    assert_eq!(text(&f.conn, folders), "202안,505위");
    assert_eq!(f.compared(), (8, 0, 8));
    assert_eq!(f.daily(), Outcome::Made);
}

/// 버전 3의 사본에는 다른 파일이라고 답한 짝이 없고, 나머지는 모두 되살아난다.
#[test]
fn version_3_copy_is_compared_and_restored() {
    let mut f = Fixture::new();
    f.file("b");
    let conn = Connection::open(f.copy()).unwrap();
    conn.execute_batch(include_str!("schema_v3.sql")).unwrap();
    conn.close().unwrap();
    assert_eq!(restorable(&f.copy()).unwrap(), 8);
    let copy = f.copy();
    restore(&mut f.conn, &copy).unwrap();
    assert_eq!(f.content(), ["a#계약", "a=메모"]);
    let places = "SELECT group_concat(folder_id || note_id) FROM
                  (SELECT * FROM folder_notes ORDER BY folder_id, note_id)";
    assert_eq!(text(&f.conn, places), "23,27,54,57");
    assert_eq!(f.compared(), (8, 0, 8));
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.copy_state().0, dump(&f.conn));
}

/// 사라진 파일을 `to`로 옮겨 이은 상태로 만든다.
fn relink(f: &mut Fixture, id: i64, to: &str) -> i64 {
    f.conn
        .execute("UPDATE files SET missing = 1 WHERE id = ?1", [id])
        .unwrap();
    let new = f.file(to);
    link(&mut f.conn, &[(id, new)], false).unwrap();
    new
}

/// 모두 새 위치로 이어도 잃은 것으로 보지 않는다. 두 번 이어도 같다.
#[test]
fn linking_everything_is_not_a_loss() {
    let mut f = Fixture::with_folders();
    let b: i64 = f
        .conn
        .query_row("SELECT max(id) FROM files", [], |r| r.get(0))
        .unwrap();
    f.tag(b, "계약");
    set_memo(&f.conn, b, "", "메모").unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    let all = f.compared().0;
    relink(&mut f, b, "새 폴더");
    assert_eq!(f.compared(), (all, 0, all));
    relink(&mut f, b, "또 다른");
    assert_eq!(f.compared(), (all, 0, all));
    f.set_day("2000-01-01");
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.compared(), (all, 0, all));

    // 이은 뒤에 정말 잃은 것은 그대로 알아본다.
    f.conn
        .execute_batch("DELETE FROM file_tags; UPDATE files SET memo = ''")
        .unwrap();
    assert_eq!(
        f.daily(),
        Outcome::Kept {
            lost: 2,
            total: all
        }
    );
}

/// 파일 ID를 읽기 전에 만든 사본에는 ID가 없다. 그 뒤 ID를 따라 새 자리로 옮긴 파일은 잃은 것이
/// 아니다. 행의 번호, 항목, 크기, 시각이 모두 같고 이제 ID가 있을 때만 그렇다.
#[test]
fn file_followed_after_ids_were_turned_on_is_not_lost() {
    let (kept, lost) = (Outcome::AlreadyMade, Outcome::Kept { lost: 2, total: 2 });
    for (change, expected) in [
        ("", kept),
        (", file_id = NULL, volume_serial = NULL", lost),
        (", size = 2", lost),
        (", modified_ms = 2", lost),
    ] {
        let mut f = Fixture::new();
        let id = f.file("a");
        f.tag(id, "계약");
        set_memo(&f.conn, id, "", "메모").unwrap();
        assert_eq!(f.daily(), Outcome::Made);
        f.set_id(id, (1, 7));
        let sql = format!("UPDATE files SET path = 'b', path_key = 'b'{change}");
        f.conn.execute_batch(&sql).unwrap();
        assert_eq!(f.daily(), expected, "{change}");
    }
}

/// 앱에서 붙인 이름도 항목이다. 되살리면 돌아오고, 잃으면 사본을 덮지 않는다.
#[test]
fn labels_are_backed_up_like_memos() {
    let mut f = Fixture::new();
    let (a, b) = (f.file("a"), f.file("b"));
    set_label(&mut f.conn, a, "계약 원본").unwrap();
    set_label(&mut f.conn, b, "계약 사본").unwrap();
    assert_eq!(f.daily(), Outcome::Made);
    let saved = dump(&f.conn);
    set_label(&mut f.conn, a, "고친 이름").unwrap();
    assert_eq!(f.compared(), (2, 0, 2));
    relink(&mut f, a, "c");
    assert_eq!(f.compared(), (2, 0, 2));
    f.conn.execute_batch("DELETE FROM file_labels").unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 2, total: 2 });
    let copy = f.copy();
    restore(&mut f.conn, &copy).unwrap();
    assert_eq!(dump(&f.conn), saved);
    let refused = restore(&mut f.conn, &copy);
    assert!(matches!(refused, Err(Error::HasAnnotations)));
}

/// 이름을 많이 붙여 두어도 태그가 모두 사라진 것을 알아챈다.
#[test]
fn many_labels_do_not_hide_lost_tags() {
    let mut f = Fixture::new();
    for name in ["a", "b", "c", "d", "e"] {
        let id = f.file(name);
        set_label(&mut f.conn, id, "이름").unwrap();
        if name == "a" {
            add_tag(&mut f.conn, id, "태그").unwrap();
        }
    }
    assert_eq!(f.daily(), Outcome::Made);
    f.conn.execute_batch("DELETE FROM file_tags").unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 1, total: 6 });
}

/// 폴더에 든 파일의 이름들.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// 저장한 파일은 이미 있는 파일을 덮지 않고, 내용이 같으면 하나 더 만들지 않는다.
#[test]
fn exported_file_never_replaces_another() {
    let mut f = Fixture::new();
    let a = f.file("a");
    f.tag(a, "태그");
    let usb = tempfile::tempdir().unwrap();
    let today = file_tidy_core::backup::today(&f.conn).unwrap();
    let name = |end: &str| format!("file-tidy-백업-{today}{end}.db");
    put(&usb.path().join(name("")), b"other");
    let saved = export(&f.conn, usb.path()).unwrap();
    assert_eq!(saved, usb.path().join(name("-2")));
    assert_eq!(export(&f.conn, usb.path()).unwrap(), saved);
    assert_eq!(bytes(&usb.path().join(name(""))), b"other");
    set_memo(&f.conn, a, "", "메모").unwrap();
    let next = export(&f.conn, usb.path()).unwrap();
    assert_eq!(names(usb.path()), [name("-2"), name("-3"), name("")]);
    assert_eq!(inspect(&f.conn, &saved).unwrap().saved, 1);
    let found = inspect(&f.conn, &next).unwrap();
    assert_eq!((found.saved, found.now, found.day), (2, 2, Some(today)));
    // 저장할 곳이 없으면 지금 DB의 손상으로 보지 않는다.
    let failed = export(&f.conn, &usb.path().join("없는 폴더")).unwrap_err();
    assert!(!failed.is_damaged_db(), "{failed:?}");
}

/// 불러오면 파일의 내용으로 모두 바뀌고, 바뀌기 전의 것은 따로 남아 다시 불러올 수 있다.
#[test]
fn imported_file_replaces_everything_and_keeps_what_was_there() {
    let mut old = Fixture::new();
    let a = old.file("a");
    old.tag(a, "옛 PC");
    set_label(&mut old.conn, a, "이름").unwrap();
    let usb = tempfile::tempdir().unwrap();
    let file = export(&old.conn, usb.path()).unwrap();
    let (content, listed) = (bytes(&file), names(usb.path()));

    let mut new = Fixture::new();
    let stamp = inspect(&new.conn, &file).unwrap().stamp;
    assert!(new.import(&file, &stamp).unwrap());
    assert_eq!(dump(&new.conn), dump(&old.conn));
    let before = new.dir.path().join("meta-before-import.db");
    // 정리한 것이 없었으면 남길 것도 없다.
    assert!(!before.exists());

    let b = new.file("b");
    set_memo(&new.conn, b, "", "새 메모").unwrap();
    let changed = dump(&new.conn);
    assert!(new.import(&file, &stamp).unwrap());
    assert_eq!(dump(&new.conn), dump(&old.conn));
    assert!(before.exists());
    assert!(!new.dir.path().join("meta-import.tmp").exists());
    // 고른 파일은 읽기만 한다.
    assert_eq!((bytes(&file), names(usb.path())), (content, listed));

    let stamp = inspect(&new.conn, &before).unwrap().stamp;
    assert!(new.import(&before, &stamp).unwrap());
    assert_eq!(dump(&new.conn), changed);
    // 남겨 둔 것은 덮지 않고 하나 더 남긴다.
    assert!(new.dir.path().join("meta-before-import-2.db").exists());
}

/// 확인한 뒤에 바뀐 파일, 손상된 파일, 다른 파일로는 아무것도 바꾸지 않는다.
#[test]
fn unusable_files_are_not_imported() {
    let mut f = Fixture::new();
    let a = f.file("a");
    f.tag(a, "태그");
    let usb = tempfile::tempdir().unwrap();
    let file = export(&f.conn, usb.path()).unwrap();
    let stamp = inspect(&f.conn, &file).unwrap().stamp;
    set_memo(&f.conn, a, "", "메모").unwrap();
    let before = dump(&f.conn);
    assert!(!f.import(&file, "0").unwrap());

    let broken = usb.path().join("broken.db");
    let mut content = bytes(&file);
    let half = content.len() / 2;
    content[half..].fill(0xff);
    put(&broken, &content);
    let foreign = usb.path().join("foreign.db");
    let conn = Connection::open(&foreign).unwrap();
    conn.execute_batch("CREATE TABLE t (x); PRAGMA user_version = 1")
        .unwrap();
    conn.close().unwrap();
    let newer = usb.path().join("newer.db");
    put(&newer, &bytes(&file));
    let conn = Connection::open(&newer).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    conn.close().unwrap();
    let text = usb.path().join("text.db");
    put(&text, &[b'x'; 4096]);
    let gone = usb.path().join("gone.db");
    let live = f.dir.path().join("meta.db");
    for path in [&broken, &foreign, &newer, &text, &gone, &live] {
        for e in [
            inspect(&f.conn, path).unwrap_err(),
            f.import(path, &stamp).unwrap_err(),
        ] {
            assert!(!e.is_damaged_db(), "{path:?} {e:?}");
        }
    }
    assert!(matches!(
        inspect(&f.conn, &newer),
        Err(Error::NewerVersion { .. })
    ));
    assert_eq!(dump(&f.conn), before);
    assert_eq!(
        names(f.dir.path())
            .iter()
            .filter(|n| n.contains("import"))
            .count(),
        0
    );
    // 이전 버전이 만든 사본은 불러온다.
    let old = usb.path().join("old.db");
    let conn = Connection::open(&old).unwrap();
    conn.execute_batch(include_str!("schema_v4.sql")).unwrap();
    conn.close().unwrap();
    let found = inspect(&f.conn, &old).unwrap();
    assert!(f.import(&old, &found.stamp).unwrap());
    assert_eq!(inspect(&f.conn, &old).unwrap().now, 8);
}

/// 하루 백업에만 남은 것도 불러오기 전에 따로 남긴다. 지금 것이 하나도 없어도 그렇다.
#[test]
fn import_keeps_what_only_the_daily_copy_has() {
    for all in [true, false] {
        let mut f = Fixture::new();
        let (a, b) = (f.file("a"), f.file("b"));
        let usb = tempfile::tempdir().unwrap();
        set_memo(&f.conn, b, "", "옛 메모").unwrap();
        let file = export(&f.conn, usb.path()).unwrap();
        f.tag(a, "태그");
        assert_eq!(f.daily(), Outcome::Made);
        let kept = dump(&f.conn);
        remove_tag(&mut f.conn, a, "태그").unwrap();
        if all {
            set_memo(&f.conn, b, "옛 메모", "").unwrap();
        }
        let stamp = inspect(&f.conn, &file).unwrap().stamp;
        assert!(f.import(&file, &stamp).unwrap());
        replace(&f.conn, &f.copy()).unwrap();
        // 다시 불러오면 지우기 전의 것이 모두 돌아온다.
        let backup = f.dir.path().join("meta-before-import-backup.db");
        let stamp = inspect(&f.conn, &backup).unwrap().stamp;
        assert!(f.import(&backup, &stamp).unwrap());
        assert_eq!(dump(&f.conn), kept);
    }
}

/// 지금 것을 남기지 못하면 바꾸지 않는다.
#[test]
fn nothing_is_replaced_when_the_current_content_cannot_be_kept() {
    let mut f = Fixture::new();
    let a = f.file("a");
    f.tag(a, "태그");
    let usb = tempfile::tempdir().unwrap();
    let file = export(&f.conn, usb.path()).unwrap();
    let stamp = inspect(&f.conn, &file).unwrap().stamp;
    set_memo(&f.conn, a, "", "메모").unwrap();
    let before = dump(&f.conn);
    // 임시 파일의 자리에 폴더가 있으면 쓸 수 없다.
    let blocked = f.dir.path().join("meta-before-import.tmp");
    std::fs::create_dir(&blocked).unwrap();
    f.import(&file, &stamp).unwrap_err();
    assert_eq!(dump(&f.conn), before);
}

/// 버전 4의 사본에는 붙인 이름이 없고, 나머지는 모두 되살아난다.
#[test]
fn version_4_copy_is_restored() {
    let mut f = Fixture::new();
    let conn = Connection::open(f.copy()).unwrap();
    conn.execute_batch(include_str!("schema_v4.sql")).unwrap();
    conn.close().unwrap();
    assert_eq!(restorable(&f.copy()).unwrap(), 8);
    let copy = f.copy();
    restore(&mut f.conn, &copy).unwrap();
    assert_eq!(f.compared(), (8, 0, 8));
    assert_eq!(f.daily(), Outcome::Made);
    assert_eq!(f.copy_state().0, dump(&f.conn));
}

/// 새로 만든 DB에서 번호와 태그가 우연히 같은 것은 이은 파일이 아니다.
#[test]
fn same_number_without_the_old_place_is_a_loss() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    let id = new.file("b");
    new.tag(id, "계약");
    set_memo(&new.conn, id, "", "다른 메모").unwrap();
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&new.conn, &old.copy()).unwrap(), kept);
}

/// 여러 폴더에 있는 노트는 되살려도 여러 폴더에 있는 한 노트다.
#[test]
fn note_in_two_folders_is_restored_as_one() {
    let old = Fixture::with_folders();
    old.conn
        .execute("INSERT INTO folder_notes VALUES (5, 3)", [])
        .unwrap();
    assert_eq!(old.daily(), Outcome::Made);
    assert_eq!(restorable(&old.copy()).unwrap(), 4);
    let mut new = Fixture::new();
    restore(&mut new.conn, &old.copy()).unwrap();
    assert_eq!(dump(&new.conn), dump(&old.conn));
    let places = "SELECT count(*) || '/' || count(DISTINCT note_id) FROM folder_notes";
    assert_eq!(text(&new.conn, places), "2/1");
}

/// 버전 2 사본도 버전에 맞는 표가 없거나 없는 폴더를 가리키면 손상된 것이다.
#[test]
fn broken_version_2_copy_is_not_restored() {
    for sql in [
        "DROP TABLE notes",
        "DROP TABLE folder_files",
        "UPDATE notes SET folder_id = 99",
        "UPDATE notes SET title = CAST(x'2fff41' AS TEXT)",
    ] {
        let mut f = Fixture::new();
        put_v2_copy(&f.copy());
        open_copy(&f.copy())
            .execute_batch(&format!("PRAGMA foreign_keys = OFF; {sql};"))
            .unwrap();
        let (before, copy) = (dump(&f.conn), f.copy());
        for result in [
            restorable(&copy).map(drop),
            restore(&mut f.conn, &copy).map(drop),
        ] {
            assert!(
                matches!(result, Err(Error::DamagedDatabase)),
                "{sql}: {result:?}"
            );
        }
        assert_eq!(dump(&f.conn), before, "{sql}");
    }
}

/// 자리가 없는 노트는 화면 어디에도 보이지 않는다. 말없이 백업하거나 되살리지 않는다.
#[test]
fn note_without_a_place_is_damage() {
    let f = Fixture::with_folders();
    let before = f.copy_state();
    f.conn.execute("DELETE FROM folder_notes", []).unwrap();
    for result in [
        daily(&f.conn, &f.copy()).map(drop),
        compare(&f.conn, &f.copy()).map(drop),
        replace(&f.conn, &f.copy()),
    ] {
        assert!(matches!(result, Err(Error::DamagedDatabase)), "{result:?}");
    }
    assert_eq!(f.copy_state(), before);

    let mut new = Fixture::new();
    open_copy(&f.copy())
        .execute("DELETE FROM folder_notes", [])
        .unwrap();
    for result in [
        restorable(&f.copy()).map(drop),
        restore(&mut new.conn, &f.copy()),
    ] {
        assert!(matches!(result, Err(Error::DamagedDatabase)), "{result:?}");
    }
}

/// 버전 1과 달리, 새 버전인데 새 표가 없으면 폴더와 노트를 잃은 것이다.
#[test]
fn missing_new_table_is_damage() {
    for table in [
        "folder_files",
        "folder_notes",
        "notes",
        "folders",
        "not_same",
        "file_labels",
    ] {
        let sql = format!("PRAGMA foreign_keys = OFF; DROP TABLE {table};");
        let f = Fixture::with_folders();
        open_copy(&f.copy()).execute_batch(&sql).unwrap();
        let before = bytes(&f.copy());
        for result in [
            daily(&f.conn, &f.copy()).map(drop),
            compare(&f.conn, &f.copy()).map(drop),
        ] {
            assert!(
                matches!(result, Err(Error::DamagedBackup)),
                "{table}: {result:?}"
            );
        }
        let mut new = Fixture::new();
        for result in [
            restorable(&f.copy()).map(drop),
            restore(&mut new.conn, &f.copy()),
        ] {
            assert!(
                matches!(result, Err(Error::DamagedDatabase)),
                "{table}: {result:?}"
            );
        }
        assert_eq!(bytes(&f.copy()), before, "{table}");

        let f = Fixture::with_folders();
        f.conn.execute_batch(&sql).unwrap();
        for result in [
            daily(&f.conn, &f.copy()).map(drop),
            compare(&f.conn, &f.copy()).map(drop),
            replace(&f.conn, &f.copy()),
        ] {
            assert!(
                matches!(result, Err(Error::DamagedDatabase)),
                "{table}: {result:?}"
            );
        }
        assert_eq!(restorable(&f.copy()).unwrap(), 4, "{table}");
    }
}

#[test]
fn unreadable_folders_and_notes_are_not_restorable() {
    for sql in [
        "UPDATE folders SET name = CAST(x'2fff41' AS TEXT)",
        "UPDATE notes SET title = CAST(x'2fff41' AS TEXT)",
        "UPDATE notes SET body = CAST(x'2fff41' AS TEXT)",
        "PRAGMA foreign_keys = OFF; INSERT INTO folder_files VALUES (2, 99)",
        "PRAGMA foreign_keys = OFF; UPDATE folder_notes SET folder_id = 99",
        "PRAGMA foreign_keys = OFF; INSERT INTO folder_notes VALUES (2, 99)",
        "PRAGMA foreign_keys = OFF; UPDATE folders SET parent_id = 99",
    ] {
        let f = Fixture::with_folders();
        open_copy(&f.copy()).execute_batch(sql).unwrap();
        let result = restorable(&f.copy());
        assert!(
            matches!(result, Err(Error::DamagedDatabase)),
            "{sql}: {result:?}"
        );
    }
}

#[test]
fn stamp_covers_folders_links_and_notes() {
    let f = Fixture::with_folders();
    let stamp = || compare(&f.conn, &f.copy()).unwrap().stamp;
    let mut seen = vec![stamp()];
    assert_eq!(stamp(), seen[0]);
    for sql in [
        "UPDATE folders SET name = '바꾼 이름' WHERE id = 2",
        "UPDATE folders SET parent_id = NULL WHERE id = 2",
        "UPDATE folders SET uid = randomblob(16) WHERE id = 2",
        "UPDATE folder_files SET folder_id = 5",
        "UPDATE folder_notes SET folder_id = 5",
        "UPDATE notes SET title = '바꾼 제목'",
        "UPDATE notes SET body = '바꾼 본문'",
        "UPDATE notes SET uid = randomblob(16)",
    ] {
        f.conn.execute(sql, []).unwrap();
        seen.push(stamp());
    }
    let different: std::collections::HashSet<_> = seen.iter().collect();
    assert_eq!(different.len(), seen.len(), "{seen:?}");
}

/// 다른 연결이 저장하는 중이면 기다렸다가, 새로 생긴 태그를 보고 멈춰야 한다.
#[test]
fn restore_sees_a_tag_being_saved() {
    let old = Fixture::with_old_copy();
    let mut new = Fixture::new();
    new.file("b");
    let mut other = Some(db::open(&new.db()).unwrap());
    let sql = "BEGIN IMMEDIATE; INSERT INTO tags VALUES (1, 'x', 'x');
               INSERT INTO file_tags VALUES (1, 1);";
    other.as_ref().unwrap().execute_batch(sql).unwrap();
    // 잠금에 부딪힌 순간에 다른 연결의 저장을 끝낸다.
    new.conn
        .busy_handler(Some(move |_| {
            other
                .take()
                .is_some_and(|c| c.execute_batch("COMMIT").is_ok())
        }))
        .unwrap();
    let result = restore(&mut new.conn, &old.copy());
    assert!(matches!(result, Err(Error::HasAnnotations)), "{result:?}");
    assert_eq!(new.content(), ["b#x"]);
}

#[test]
fn restore_without_a_copy_is_an_error() {
    let mut f = Fixture::new();
    add_many_files(&f);
    let before = dump(&f.conn);
    let copy = f.copy();
    let result = restore(&mut f.conn, &copy);
    assert!(matches!(result, Err(Error::NoBackup)), "{result:?}");
    assert!(!copy.exists());

    let (_dir, killed) = kill_halfway(&f);
    let empty = f.dir.path().join("empty.db");
    put(&empty, b"");
    for copy in [killed, empty] {
        let result = restore(&mut f.conn, &copy);
        assert!(matches!(result, Err(Error::NoBackup)), "{result:?}");
    }
    assert_eq!(dump(&f.conn), before);
}

#[test]
fn restore_refuses_unusable_copies() {
    let old = Fixture::with_old_copy();
    // 폴더 표만 망가지면 태그와 메모를 읽는 데는 문제가 없어 보인다.
    damage(&old.copy(), "roots");
    let mut new = Fixture::new();
    new.file("b");
    let before = dump(&new.conn);
    let result = restore(&mut new.conn, &old.copy());
    assert!(matches!(result, Err(Error::DamagedDatabase)), "{result:?}");

    put(&old.copy(), &[b'x'; 9000]);
    let result = restore(&mut new.conn, &old.copy());
    assert!(matches!(result, Err(Error::NotADatabase)), "{result:?}");

    let itself = new.db();
    let result = restore(&mut new.conn, &itself);
    assert!(matches!(result, Err(Error::BackupIsDatabase)), "{result:?}");
    assert_eq!(dump(&new.conn), before);
}

#[test]
fn failed_restore_changes_nothing() {
    let old = Fixture::with_old_copy();
    // 없는 태그를 가리키는 행은 맨 마지막에 넣을 때 거부된다.
    let break_link = "PRAGMA foreign_keys = OFF; INSERT INTO file_tags VALUES (1, 99);";
    open_copy(&old.copy()).execute_batch(break_link).unwrap();
    let mut new = Fixture::new();
    new.file("b");
    let before = dump(&new.conn);
    assert!(restore(&mut new.conn, &old.copy()).is_err());
    assert_eq!(dump(&new.conn), before);

    // 실패한 뒤에도 같은 연결로 다시 복구할 수 있어야 한다.
    open_copy(&old.copy())
        .execute("DELETE FROM file_tags WHERE tag_id = 99", [])
        .unwrap();
    restore(&mut new.conn, &old.copy()).unwrap();
    assert_eq!(new.content(), old.content());
}

/// 폴더 안 모든 파일의 이름과 내용. 지금 DB의 -shm은 읽기만 해도 바뀌어서 뺀다.
fn folder_content(dir: &TempDir) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_name() != "meta.db-shm")
        .map(|e| (e.file_name().into_string().unwrap(), bytes(&e.path())))
        .collect();
    files.sort();
    files
}

#[test]
fn comparison_counts_both_sides_and_changes_nothing() {
    let mut f = Fixture::with_old_copy();
    let same = compare(&f.conn, &f.copy()).unwrap();
    assert_eq!((same.saved, same.lost, same.now), (2, 0, 2));
    assert_eq!(same.day.as_deref(), Some("2000-01-01"));

    set_memo(&f.conn, 1, "메모", "").unwrap();
    let b = f.file("b");
    f.tag(b, "하나");
    f.tag(b, "둘");
    let before = folder_content(&f.dir);
    let changed = compare(&f.conn, &f.copy()).unwrap();
    assert_eq!((changed.saved, changed.lost, changed.now), (2, 1, 3));
    assert_eq!(restorable(&f.copy()).unwrap(), 2);
    assert!(folder_content(&f.dir) == before);
}

/// 표시를 남긴 때의 수가 아니라 지금의 수를 낸다. DB를 옮긴 뒤에는 더 많이 잃었을 수 있다.
#[test]
fn comparison_does_not_repeat_the_stored_counts() {
    let f = Fixture::with_old_copy();
    f.conn
        .execute_batch("DELETE FROM file_tags; UPDATE files SET memo = '';")
        .unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 2, total: 2 });
    set_memo(&f.conn, 1, "", "다시 쓴 메모").unwrap();
    let now = compare(&f.conn, &f.copy()).unwrap();
    assert_eq!((now.saved, now.lost, now.now), (2, 1, 1));
}

#[test]
fn comparison_tells_whose_damage_it_is() {
    for table in ["files", "roots"] {
        let f = Fixture::with_old_copy();
        damage(&f.copy(), table);
        let result = compare(&f.conn, &f.copy());
        assert!(matches!(result, Err(Error::DamagedBackup)), "{result:?}");
        assert!(restorable(&f.copy()).is_err());

        let f = Fixture::with_old_copy();
        let (db, copy) = (f.db(), f.copy());
        let Fixture { conn, dir: _dir } = f;
        conn.close().unwrap();
        damage(&db, table);
        let err = compare(&db::open(&db).unwrap(), &copy).unwrap_err();
        assert!(err.is_damaged_db(), "{table}: {err:?}");
    }
    let f = Fixture::with_old_copy();
    let result = compare(&f.conn, &f.db());
    assert!(matches!(result, Err(Error::BackupIsDatabase)), "{result:?}");
}

/// 되살릴 수 있다고 한 사본은 실제로 되살아나야 하고, 확인하는 동안 아무 파일도 바뀌거나
/// 생기지 않아야 한다.
#[test]
fn only_an_intact_copy_is_restorable() {
    let intact = Fixture::with_old_copy();
    let good = bytes(&intact.copy());
    let with = |sql: &str| {
        put(&intact.copy(), &good);
        let conn = open_copy(&intact.copy());
        conn.execute_batch(sql).unwrap();
        conn.close().unwrap();
        bytes(&intact.copy())
    };
    let newer = format!("PRAGMA user_version = {}", SCHEMA_VERSION + 1);
    let mut damaged = good.clone();
    damaged[4096..].fill(0xaa);
    // 태그와 메모를 읽을 때는 쓰지 않아 검사해야만 드러나는 손상.
    damage(&intact.copy(), "sqlite_autoindex_roots_1");
    let hidden = bytes(&intact.copy());
    let mut cases = vec![
        ("온전함", good.clone(), Some(2)),
        ("WAL 설정", with("PRAGMA journal_mode = wal"), Some(2)),
        (
            "비었음",
            with("DELETE FROM file_tags; UPDATE files SET memo = ''"),
            Some(0),
        ),
        ("0바이트", vec![], None),
        ("1바이트", vec![b'x'], None),
        ("DB가 아님", vec![b'x'; 9000], None),
        ("손상", damaged, None),
        ("숨은 손상", hidden, None),
        ("더 새 버전", with(&newer), None),
        ("다른 프로그램", with("PRAGMA application_id = 1"), None),
        (
            "없는 태그",
            with("PRAGMA foreign_keys = OFF; INSERT INTO file_tags VALUES (1, 99)"),
            None,
        ),
    ];
    cases.extend(BROKEN.map(|sql| (sql, with(sql), None)));
    // 되살리면 앱이 목록을 읽지 못한다. 음수가 된 표시는 `daily`가 읽지 못한다.
    let unreadable = [
        "UPDATE roots SET path = CAST(x'2fff41' AS TEXT)",
        "UPDATE files SET path = CAST(x'2fff41' AS TEXT)",
        "UPDATE files SET name = CAST(x'2fff41' AS TEXT)",
        "UPDATE files SET name_key = CAST(x'2fff41' AS TEXT)",
        "UPDATE files SET memo = CAST(x'2fff41' AS TEXT)",
        "UPDATE tags SET name = CAST(x'2fff41' AS TEXT)",
        "CREATE TABLE kept (lost INTEGER NOT NULL, total INTEGER NOT NULL) STRICT;
         INSERT INTO kept VALUES (-2, 2)",
    ];
    cases.extend(unreadable.map(|sql| (sql, with(sql), None)));
    for (name, content, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("사본 100%25#.db");
        put(&copy, &content);
        assert_eq!(restorable(&copy).ok(), expected, "{name}");
        let only_copy = [("사본 100%25#.db".to_string(), content)];
        assert!(folder_content(&dir) == only_copy, "{name}");
        if let Some(count) = expected {
            let mut new = Fixture::new();
            restore(&mut new.conn, &copy).unwrap();
            assert_eq!(new.content().len(), count, "{name}");
        }
    }
    let missing = intact.dir.path().join("없음.db");
    let result = restorable(&missing);
    assert!(matches!(result, Err(Error::NoBackup)), "{result:?}");
    assert!(!missing.exists());
}

/// 백업하다 강제 종료된 사본은 옆의 파일까지 봐야 온전하다. 확인하면서 되돌리지 않는다.
#[test]
fn half_written_copy_is_not_restorable_and_is_left_alone() {
    let f = Fixture::with_old_copy();
    add_many_files(&f);
    f.daily();
    f.conn.execute("UPDATE files SET size = 2", []).unwrap();
    let (dir, copy) = kill_halfway(&f);
    let before = folder_content(&dir);
    assert_eq!(before.len(), 2);
    assert!(restorable(&copy).is_err());
    assert!(folder_content(&dir) == before);

    // -wal에만 있는 내용을 두고 강제 종료된 사본.
    let open = open_copy(&f.copy());
    open.execute_batch("PRAGMA journal_mode = wal; UPDATE backup SET day = '2000-01-02';")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("copy.db");
    let mut wal = f.copy().into_os_string();
    wal.push("-wal");
    put(&copy, &bytes(&f.copy()));
    put(&dir.path().join("copy.db-wal"), &bytes(Path::new(&wal)));
    let before = folder_content(&dir);
    assert!(!before[1].1.is_empty());
    assert!(restorable(&copy).is_err());
    assert!(folder_content(&dir) == before);
}

/// 답을 기다리는 사본. 원래 있던 태그와 메모의 수와 함께 돌려준다.
fn kept_with_many_files() -> (Fixture, usize) {
    let f = Fixture::with_old_copy();
    add_many_files(&f);
    assert_eq!(f.daily(), Outcome::Made);
    f.conn
        .execute_batch("DELETE FROM file_tags; UPDATE files SET memo = '', size = 2;")
        .unwrap();
    assert_eq!(f.daily(), Outcome::Kept { lost: 2, total: 2 });
    (f, 2)
}

/// 바꾸기 시작한 뒤, 사본에 쓰기 전에 강제 종료되면 첫 바이트가 0인 저널이 남는다. SQLite는
/// 이것을 지우지 않으므로 거부하면 다시 켜도 고를 수 없다.
#[test]
fn journal_that_needs_no_rollback_does_not_block_the_choice() {
    let (f, saved) = kept_with_many_files();
    let original = bytes(&f.copy());
    let mut to = open_copy(&f.copy());
    let backup = Backup::new(&f.conn, &mut to).unwrap();
    assert_eq!(backup.step(30).unwrap(), StepResult::More);
    let mut journal = f.copy().into_os_string();
    journal.push("-journal");
    let journal = bytes(Path::new(&journal));
    assert!(bytes(&f.copy()) == original, "아직 쓰기 전이어야 한다");
    assert_eq!(journal.first(), Some(&0));
    drop(backup);
    drop(to);

    // 마지막에 저널 설정을 되돌리다 강제 종료되면 사본이 WAL로 설정된 채다.
    let mut wal = original.clone();
    wal[18..20].fill(2);
    for content in [original, wal] {
        let killed = |journal: &[u8]| {
            let dir = tempfile::tempdir().unwrap();
            let copy = dir.path().join("copy.db");
            put(&copy, &content);
            put(&dir.path().join("copy.db-journal"), journal);
            (dir, copy)
        };
        let (dir, copy) = killed(&journal);
        let before = folder_content(&dir);
        assert_eq!(restorable(&copy).unwrap(), saved);
        assert_eq!(compare(&f.conn, &copy).unwrap().saved, saved);
        assert!(folder_content(&dir) == before);
        assert!(matches!(daily(&f.conn, &copy), Ok(Outcome::Kept { .. })));
        assert_eq!(compare(&f.conn, &copy).unwrap().lost, saved);
        let mut new = Fixture::new();
        restore(&mut new.conn, &copy).unwrap();
        assert_eq!(new.content().len(), saved);

        let (_dir, copy) = killed(&journal);
        replace(&f.conn, &copy).unwrap();
        assert_eq!(restorable(&copy).unwrap(), 0);
        assert_eq!(daily(&f.conn, &copy).unwrap(), Outcome::AlreadyMade);

        // 되돌려야 하는 저널이면 지금처럼 거부하고, 아무것도 바꾸지 않는다.
        let mut hot = journal.clone();
        hot[0] = 0xd9;
        let (dir, copy) = killed(&hot);
        let before = folder_content(&dir);
        assert!(restorable(&copy).is_err());
        assert!(folder_content(&dir) == before);
    }
}

/// WAL로 설정된 사본 옆에 저널이 남았어도, 확인하면서 -wal과 -shm을 만들지 않는다.
#[test]
fn checking_a_journal_creates_no_files() {
    let f = Fixture::with_old_copy();
    let mut wal = bytes(&f.copy());
    wal[18..20].fill(2);
    // 첫 바이트가 0인 저널만 무시한다.
    for (first, usable) in [(0, true), (0xd9, false)] {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy.db");
        put(&copy, &wal);
        let mut journal = vec![0; 512];
        journal[0] = first;
        put(&dir.path().join("copy.db-journal"), &journal);
        for _ in 0..2 {
            assert_eq!(restorable(&copy).is_ok(), usable);
            let files = folder_content(&dir);
            let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["copy.db", "copy.db-journal"]);
            assert!(files[0].1 == wal && files[1].1 == journal);
        }
    }
}

/// 사본에 쓰다가 강제 종료되었으면 다음에 켤 때 `daily`가 열면서 되돌린다.
#[test]
fn half_written_kept_copy_is_rolled_back_by_the_next_start() {
    let (f, saved) = kept_with_many_files();
    let (_dir, copy) = kill_halfway(&f);
    assert!(restorable(&copy).is_err());
    let kept = Outcome::Kept { lost: 2, total: 2 };
    assert_eq!(daily(&f.conn, &copy).unwrap(), kept);
    assert_eq!(compare(&f.conn, &copy).unwrap().lost, saved);
    let mut new = Fixture::new();
    restore(&mut new.conn, &copy).unwrap();
    assert_eq!(new.content().len(), saved);
}

/// 수가 같아도 내용이 바뀌었으면 지문이 달라진다.
#[test]
fn stamp_tells_whether_either_side_changed() {
    let f = Fixture::with_old_copy();
    let stamp = || compare(&f.conn, &f.copy()).unwrap().stamp;
    let mut seen = vec![stamp()];
    assert_eq!(stamp(), seen[0]);
    for sql in [
        "UPDATE files SET memo = '고친 메모'",
        "UPDATE tags SET name = '바꾼 이름'",
        "UPDATE roots SET active = 0",
        "UPDATE backup SET day = '2000-01-03'",
    ] {
        if !sql.contains("backup") {
            f.conn.execute(sql, []).unwrap();
            seen.push(stamp());
        }
        open_copy(&f.copy()).execute(sql, []).unwrap();
        seen.push(stamp());
    }
    let different: std::collections::HashSet<_> = seen.iter().collect();
    assert_eq!(different.len(), seen.len(), "{seen:?}");
}

/// 되살리면 앱이 읽지 못할 사본으로 지금 DB를 바꾸지 않는다.
#[test]
fn unreadable_text_is_not_restored() {
    let f = Fixture::with_old_copy();
    open_copy(&f.copy())
        .execute("UPDATE roots SET path = CAST(x'2fff41' AS TEXT)", [])
        .unwrap();
    let mut new = Fixture::new();
    new.file("b");
    let count = |f: &Fixture| {
        f.conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
    };
    let before: i64 = count(&new).unwrap();
    assert!(restore(&mut new.conn, &f.copy()).is_err());
    assert_eq!(count(&new).unwrap(), before);
}

/// 되살릴 수 없는 DB로 온전한 사본을 덮어쓰지 않는다.
#[test]
fn unusable_db_does_not_replace_an_intact_copy() {
    let broken_link = "PRAGMA foreign_keys = OFF; INSERT INTO file_tags VALUES (1, 99);";
    let broken_text = "UPDATE files SET path = CAST(x'2fff41' AS TEXT);";
    for sql in [broken_link, broken_text] {
        let f = Fixture::with_old_copy();
        f.conn.execute_batch(sql).unwrap();
        let before = bytes(&f.copy());
        for result in [
            daily(&f.conn, &f.copy()).map(drop),
            replace(&f.conn, &f.copy()),
            compare(&f.conn, &f.copy()).map(drop),
        ] {
            let error = result.unwrap_err();
            // 사본의 오류로 보이면 사용자가 멀쩡한 사본을 옮기게 된다.
            assert!(matches!(error, Error::DamagedDatabase), "{sql}: {error:?}");
        }
        assert!(bytes(&f.copy()) == before, "{sql}");
        assert_eq!(restorable(&f.copy()).unwrap(), 2);

        // 같은 내용이 사본에 있으면 사본의 손상이다.
        let f = Fixture::with_old_copy();
        open_copy(&f.copy()).execute_batch(sql).unwrap();
        let error = compare(&f.conn, &f.copy()).unwrap_err();
        assert!(matches!(error, Error::DamagedBackup), "{sql}: {error:?}");
    }
}

/// 다른 프로그램이 잠근 사본도 읽어서 확인할 수 있다.
#[test]
fn locked_copy_is_still_compared() {
    let f = Fixture::with_old_copy();
    let other = open_copy(&f.copy());
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(compare(&f.conn, &f.copy()).unwrap().saved, 2);
}

/// 빈 DB 옆의 -wal 자리에 폴더가 있으면 SQLite가 지우지 못해 디스크 오류를 낸다.
/// Windows는 그 폴더를 없는 것으로 보아 이 방법으로 오류를 낼 수 없다.
#[cfg(unix)]
fn put_unremovable_wal(db: &Path) {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    std::fs::create_dir(wal).unwrap();
}

#[cfg(unix)]
#[test]
fn disk_error_of_the_copy_is_told_apart_from_the_db() {
    let f = Fixture::with_old_copy();
    let empty = f.dir.path().join("empty.db");
    put_unremovable_wal(&empty);
    let result = daily(&f.conn, &empty);
    assert!(matches!(result, Err(Error::BackupIo(_))), "{result:?}");

    let broken = Connection::open(f.dir.path().join("broken.db")).unwrap();
    put_unremovable_wal(&f.dir.path().join("broken.db"));
    let result = daily(&broken, &f.dir.path().join("new.db"));
    assert!(
        matches!(&result, Err(Error::Sqlite(e))
            if e.sqlite_error_code() == Some(ErrorCode::SystemIoFailure)),
        "{result:?}"
    );
}

/// 복사하다 난 디스크 오류는 지금 DB를 다시 읽어 보고 구별한다.
#[cfg(unix)]
#[test]
fn disk_error_while_copying_is_told_apart_by_reading_the_db_again() {
    use std::sync::atomic::AtomicUsize;
    let mut f = Fixture::with_old_copy();
    f.conn
        .execute_batch(
            "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
             INSERT INTO roots (path) SELECT 'root ' || i FROM n;",
        )
        .unwrap();
    // 아래 처리기는 복사하기 전의 검사에서 처음 불린다. `limit`번 넘게 불리면 읽기를 멈춘다.
    let mut run = |name: &str, copy_fails: bool, limit: usize| {
        let copy = f.dir.path().join(name);
        let calls = Arc::new(AtomicUsize::new(0));
        let (count, target) = (calls.clone(), copy.clone());
        let handler = move || {
            let before = count.fetch_add(1, Ordering::Relaxed);
            if before == 0 && copy_fails {
                put_unremovable_wal(&target);
            }
            before >= limit
        };
        f.conn.progress_handler(1000, Some(handler)).unwrap();
        (daily(&f.conn, &copy), calls.load(Ordering::Relaxed))
    };
    let (made, calls) = run("a.db", false, usize::MAX);
    assert_eq!(made.unwrap(), Outcome::Made);
    let (result, more) = run("b.db", true, usize::MAX);
    assert!(matches!(result, Err(Error::BackupIo(_))), "{result:?}");
    assert!(more > calls, "지금 DB를 다시 읽지 않았다");
    // 다시 읽다 실패하면 지금 DB의 오류다.
    let (result, _) = run("c.db", true, calls);
    assert!(
        matches!(&result, Err(Error::Sqlite(e))
            if e.sqlite_error_code() == Some(ErrorCode::OperationInterrupted)),
        "{result:?}"
    );
}

/// 백업 도중에 강제 종료된 순간의 파일을 새 폴더에 만들고 사본의 경로를 돌려준다.
fn kill_halfway(f: &Fixture) -> (TempDir, PathBuf) {
    let before = std::fs::metadata(f.copy()).map_or(Vec::new(), |_| bytes(&f.copy()));
    let mut to = Connection::open(f.copy()).unwrap();
    // 캐시가 넘쳐야 끝나기 전에 파일에 쓰기 시작한다.
    to.pragma_update(None, "cache_size", 5).unwrap();
    let backup = Backup::new(&f.conn, &mut to).unwrap();
    assert_eq!(backup.step(30).unwrap(), StepResult::More);

    let mut journal = f.copy().into_os_string();
    journal.push("-journal");
    let (half, journal) = (bytes(&f.copy()), bytes(Path::new(&journal)));
    assert!(half != before, "사본이 이미 바뀌었어야 한다");
    // 첫 바이트가 0이면 SQLite가 쓸모없는 저널로 본다.
    assert!(journal.first().is_some_and(|b| *b != 0));

    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("copy.db");
    put(&copy, &half);
    put(&dir.path().join("copy.db-journal"), &journal);
    (dir, copy)
}

fn add_many_files(f: &Fixture) {
    for i in 0..500 {
        f.file(&format!("{i:0200}"));
    }
}

#[test]
fn killed_backup_keeps_the_previous_copy() {
    let mut f = Fixture::with_old_copy();
    add_many_files(&f);
    assert_eq!(f.daily(), Outcome::Made);
    f.set_day("2000-01-01");
    let saved = f.content();
    f.conn.execute("UPDATE files SET size = 2", []).unwrap();
    f.tag(1, "새 태그");

    let (_dir, copy) = kill_halfway(&f);
    assert_eq!(content(&open_copy(&copy)), saved);

    // 되돌리는 일도 백업이 스스로 해야 한다.
    let (_dir, copy) = kill_halfway(&f);
    assert_eq!(daily(&f.conn, &copy).unwrap(), Outcome::Made);
    assert_eq!(content(&open_copy(&copy)), f.content());
}

#[test]
fn killed_first_backup_is_retried() {
    let mut f = Fixture::new();
    add_many_files(&f);
    f.tag(1, "계약");
    let (_dir, copy) = kill_halfway(&f);
    assert_eq!(daily(&f.conn, &copy).unwrap(), Outcome::Made);
    assert_eq!(content(&open_copy(&copy)), f.content());
}
