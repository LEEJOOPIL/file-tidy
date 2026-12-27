use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use file_tidy_core::{
    Error, Result,
    annotate::{TagCount, add_tag, all_tags, memo, remove_tag, set_memo, tags},
    db,
    platform::FileIds,
    roots, scan,
};
use rusqlite::{Connection, TransactionBehavior};
use tempfile::TempDir;

// 아래 도우미는 임시 폴더의 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &[u8]) {
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn remove_file(path: &Path) {
    std::fs::remove_file(path).unwrap();
}

/// 등록된 폴더 `r`과 DB가 든 임시 폴더.
struct Fixture {
    // 먼저 선언한 필드가 먼저 닫힌다. Windows에서는 DB가 열려 있으면 임시 폴더를 지울 수 없다.
    conn: Connection,
    dir: TempDir,
    root_id: i64,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = db::open(&dir.path().join("meta.db")).unwrap();
        let root = dir.path().join("r");
        std::fs::create_dir(&root).unwrap();
        let root_id = roots::add(&mut conn, &root).unwrap();
        Self { conn, dir, root_id }
    }

    /// 같은 DB를 여는 다른 연결. `Fixture`보다 뒤에 선언하므로 먼저 닫힌다.
    fn connect(&self) -> Connection {
        db::open(&self.dir.path().join("meta.db")).unwrap()
    }

    /// 파일 행만 넣는다. 실제 파일은 만들지 않는다.
    fn file(&self, name: &str) -> i64 {
        self.file_in(self.root_id, name)
    }

    fn file_in(&self, root_id: i64, name: &str) -> i64 {
        self.conn
            .execute(
                "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
                 VALUES (?1, ?2, ?2, ?2, ?2, 1, 1)",
                (root_id, name),
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    /// 사라진 파일과 뺀 폴더의 파일.
    fn hidden_files(&self) -> [i64; 2] {
        let missing = self.file("missing");
        self.conn
            .execute("UPDATE files SET missing = 1 WHERE id = ?1", [missing])
            .unwrap();
        self.conn
            .execute("INSERT INTO roots (path) VALUES ('removed')", [])
            .unwrap();
        let root_id = self.conn.last_insert_rowid();
        let removed = self.file_in(root_id, "removed/file");
        roots::remove(&self.conn, root_id).unwrap();
        [missing, removed]
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("r").join(name)
    }

    /// 실제 파일을 이 크기로 만들거나 덮어쓴다.
    fn put(&self, name: &str, size: usize) {
        put(&self.path(name), &vec![b'x'; size]);
    }

    fn rescan(&mut self) {
        scan::rescan(&mut self.conn, FileIds::Off, || false).unwrap();
    }

    /// 훑어서 찾은 파일의 (id, 크기, 사라졌는지).
    fn scanned(&self, name: &str) -> (i64, i64, bool) {
        let sql = "SELECT id, size, missing FROM files WHERE name = ?1";
        self.conn
            .query_row(sql, [name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
    }

    fn add(&mut self, file_id: i64, name: &str) {
        add_tag(&mut self.conn, file_id, name).unwrap();
    }

    fn remove(&mut self, file_id: i64, name: &str) {
        remove_tag(&mut self.conn, file_id, name).unwrap();
    }

    fn tags(&self, file_id: i64) -> Vec<String> {
        tags(&self.conn, file_id).unwrap()
    }

    /// 저장된 모든 태그. 어느 파일에도 달리지 않은 것까지 본다.
    fn stored_tags(&self) -> Vec<String> {
        self.strings("SELECT name FROM tags ORDER BY name_key")
    }

    /// 태그와 메모에 관한 모든 값.
    fn dump(&self) -> Vec<String> {
        self.strings(
            "SELECT 'tag ' || id || ' ' || name || ' ' || name_key FROM tags
             UNION ALL SELECT 'link ' || file_id || ' ' || tag_id FROM file_tags
             UNION ALL SELECT 'memo ' || id || ' ' || memo FROM files",
        )
    }

    fn strings(&self, sql: &str) -> Vec<String> {
        self.conn
            .prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
}

#[test]
fn tags_are_added_listed_and_removed() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    assert!(fx.tags(a).is_empty());
    for name in ["나", "B", "가", "a", "B"] {
        fx.add(a, name);
    }
    fx.add(b, "가");
    assert_eq!(fx.tags(a), ["a", "B", "가", "나"]);
    assert_eq!(fx.tags(b), ["가"]);

    fx.remove(a, "가");
    fx.remove(a, "가");
    fx.remove(a, "없는 태그");
    assert_eq!(fx.tags(a), ["a", "B", "나"]);
    assert_eq!(fx.tags(b), ["가"]);
}

#[test]
fn case_and_nfd_variants_are_one_tag() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    let hangul_nfd = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}";
    let latin_nfd = "E\u{301}te\u{301}";
    for (first, other) in [(latin_nfd, "éTÉ"), (hangul_nfd, "한글")] {
        fx.add(a, first);
        fx.add(a, other);
        fx.add(b, other);
    }
    assert_eq!(fx.tags(a), [latin_nfd, hangul_nfd]);
    assert_eq!(fx.tags(b), [latin_nfd, hangul_nfd]);
    assert_eq!(fx.stored_tags(), [latin_nfd, hangul_nfd]);

    fx.remove(a, "한글");
    fx.remove(a, "ÉTÉ");
    assert!(fx.tags(a).is_empty());
    assert_eq!(fx.tags(b), [latin_nfd, hangul_nfd]);
}

#[test]
fn tag_names_are_trimmed_but_inner_spaces_stay() {
    let mut fx = Fixture::new();
    let a = fx.file("a");
    fx.add(a, " \t업무  보고\u{3000}\r\n");
    fx.add(a, "업무  보고");
    fx.add(a, "업무 보고");
    assert_eq!(fx.tags(a), ["업무  보고", "업무 보고"]);
    fx.remove(a, " 업무  보고 ");
    assert_eq!(fx.tags(a), ["업무 보고"]);
}

#[test]
fn bad_tag_names_are_refused() {
    let mut fx = Fixture::new();
    let a = fx.file("a");
    for name in [
        "",
        " \t\r\n\u{3000}",
        "가\n나",
        "가\t나",
        "가\0나",
        "\0",
        "가\u{7f}나",
        "가\u{85}나",
        "가\u{2028}나",
        "가\u{2029}나",
    ] {
        let result = add_tag(&mut fx.conn, a, name);
        assert!(
            matches!(result, Err(Error::InvalidTagName)),
            "{name:?}: {result:?}"
        );
        // 달려 있을 수 없는 이름이므로 떼는 것은 오류가 아니다.
        fx.remove(a, name);
    }
    assert!(fx.stored_tags().is_empty());
}

#[test]
fn unused_tag_does_not_bring_back_its_old_spelling() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    fx.add(a, "Work");
    fx.add(b, "work");
    fx.remove(a, "work");
    fx.add(a, "WORK");
    assert_eq!(fx.tags(a), ["Work"]);

    fx.remove(a, "work");
    fx.remove(b, "work");
    assert!(fx.stored_tags().is_empty());
    fx.add(a, "WORK");
    assert_eq!(fx.tags(a), ["WORK"]);
}

#[test]
fn tag_used_by_a_missing_or_removed_file_is_kept() {
    let mut fx = Fixture::new();
    let a = fx.file("a");
    for hidden in fx.hidden_files() {
        fx.add(hidden, "Work");
        fx.add(a, "work");
        fx.remove(a, "work");
        assert_eq!(fx.tags(hidden), ["Work"]);
        fx.remove(hidden, "work");
        assert!(fx.stored_tags().is_empty());
    }
}

#[test]
fn failed_tag_change_leaves_nothing_behind() {
    let mut fx = Fixture::new();
    let a = fx.file("a");
    fx.add(a, "가");
    let before = fx.dump();
    // 두 번째로 바꾸는 표에서 실패하게 한다.
    fx.conn
        .execute_batch(
            "CREATE TEMP TRIGGER no_link BEFORE INSERT ON file_tags
             BEGIN SELECT RAISE(ABORT, '실패'); END;
             CREATE TEMP TRIGGER no_delete BEFORE DELETE ON tags
             BEGIN SELECT RAISE(ABORT, '실패'); END;",
        )
        .unwrap();
    assert!(add_tag(&mut fx.conn, a, "나").is_err());
    assert_eq!(fx.dump(), before);
    assert!(remove_tag(&mut fx.conn, a, "가").is_err());
    assert_eq!(fx.dump(), before);
}

#[test]
fn two_connections_can_add_the_same_tag() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    let mut other = fx.connect();

    tag_while_waiting(&mut other, b, "Work", || add_tag(&mut fx.conn, a, "work"));
    assert_eq!(fx.tags(a), ["Work"]);
    assert_eq!(fx.tags(b), ["Work"]);
    assert_eq!(fx.stored_tags(), ["Work"]);

    // 마지막으로 쓰던 파일에서 떼는 동안 다른 파일에 달아도 태그가 남아야 한다.
    fx.remove(b, "Work");
    tag_while_waiting(&mut other, b, "Work", || {
        remove_tag(&mut fx.conn, a, "work")
    });
    assert!(fx.tags(a).is_empty());
    assert_eq!(fx.tags(b), ["Work"]);
}

/// `conn`이 쓰기 잠금을 잡고 태그를 다는 동안 다른 스레드에서 `change`를 시작한다.
/// `change`는 기다렸다가 성공해야 한다.
fn tag_while_waiting(
    conn: &mut Connection,
    file_id: i64,
    name: &str,
    change: impl FnOnce() -> Result<()> + Send,
) {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let (started, wait) = mpsc::channel();
    thread::scope(|s| {
        let change = s.spawn(move || {
            started.send(()).unwrap();
            change()
        });
        wait.recv().unwrap();
        // 그사이 `change`가 잠금에 부딪히게 한다. 늦게 부딪혀도 테스트가 실패하지는 않는다.
        thread::sleep(Duration::from_millis(300));
        tx.execute(
            "INSERT INTO tags (name, name_key) VALUES (?1, lower(?1)) ON CONFLICT DO NOTHING",
            [name],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO file_tags SELECT ?1, id FROM tags WHERE name_key = lower(?2)",
            (file_id, name),
        )
        .unwrap();
        tx.commit().unwrap();
        change.join().unwrap().unwrap();
    });
}

/// 훑기가 목록을 고치는 동안 메모를 저장하면 실패하지 않고 기다렸다가 저장한다.
#[test]
fn memo_waits_for_another_connection() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    let mut other = fx.connect();
    let conn = &mut fx.conn;
    tag_while_waiting(&mut other, b, "Work", move || set_memo(conn, a, "", "메모"));
    assert_eq!(memo(&fx.conn, a).unwrap(), "메모");
    assert_eq!(fx.tags(b), ["Work"]);
    fx.remove(b, "Work");
    // 기다리는 사이에 바뀐 메모는 덮어쓰지 않는다.
    let conn = &mut fx.conn;
    tag_while_waiting(&mut other, b, "Work", move || {
        let result = set_memo(conn, a, "", "나중");
        assert!(matches!(result, Err(Error::MemoChanged)), "{result:?}");
        Ok(())
    });
    assert_eq!(memo(&fx.conn, a).unwrap(), "메모");
}

#[test]
fn all_tags_are_counted_in_registered_folders() {
    let mut fx = Fixture::new();
    assert_eq!(all_tags(&fx.conn).unwrap(), []);
    let (a, b) = (fx.file("a"), fx.file("b"));
    let [missing, removed] = fx.hidden_files();
    for (file, name) in [
        (b, "나"),
        (a, "나"),
        (missing, "나"),
        (removed, "나"),
        (a, "Work"),
        (a, "가"),
        (removed, "뺀 폴더에만"),
    ] {
        fx.add(file, name);
    }
    let count = |name: &str, files| TagCount {
        name: name.into(),
        files,
    };
    // 검색 결과에도 나오는 사라진 파일은 세고, 뺀 폴더의 파일은 세지 않는다.
    assert_eq!(
        all_tags(&fx.conn).unwrap(),
        [count("Work", 1), count("가", 1), count("나", 3)]
    );
    fx.remove(a, "work");
    assert_eq!(
        all_tags(&fx.conn).unwrap(),
        [count("가", 1), count("나", 3)]
    );
}

#[test]
fn memo_is_kept_exactly() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("a"), fx.file("b"));
    set_memo(&fx.conn, b, "", "다른 파일").unwrap();
    let mut old = String::new();
    assert_eq!(memo(&fx.conn, a).unwrap(), old);
    for new in [
        "첫 줄\n\n  셋째 줄 \t\n",
        "\r\n첫 줄\r\n둘째 줄\r\n",
        "\u{1112}\u{1161}\u{11ab} E\u{301}",
        "앞\0뒤",
        "앞\0끝",
        "",
        "   ",
    ] {
        set_memo(&fx.conn, a, &old, new).unwrap();
        fx.conn = fx.connect();
        assert_eq!(memo(&fx.conn, a).unwrap(), new);
        old = new.to_owned();
    }
    assert_eq!(memo(&fx.conn, b).unwrap(), "다른 파일");
}

#[test]
fn memo_changed_elsewhere_is_not_overwritten() {
    let fx = Fixture::new();
    let a = fx.file("a");
    let other = fx.connect();
    set_memo(&other, a, "", "먼저 저장").unwrap();
    for new in ["나중 저장", ""] {
        let result = set_memo(&fx.conn, a, "", new);
        assert!(matches!(result, Err(Error::MemoChanged)), "{result:?}");
        assert_eq!(memo(&fx.conn, a).unwrap(), "먼저 저장");
    }
    set_memo(&fx.conn, a, "먼저 저장", "나중 저장").unwrap();
    assert_eq!(memo(&other, a).unwrap(), "나중 저장");
}

#[test]
fn tags_and_memo_survive_rescans() {
    let mut fx = Fixture::new();
    fx.put("a", 1);
    // 폴더가 비면 드라이브가 빠진 것으로 보고 사라짐으로 표시하지 않으므로 하나를 남겨 둔다.
    fx.put("b", 1);
    fx.rescan();
    let (a, size, _) = fx.scanned("a");
    assert_eq!(size, 1);
    let text = "첫 줄\r\n둘째 줄\n";
    fx.add(a, "Work");
    fx.add(a, "한글");
    set_memo(&fx.conn, a, "", text).unwrap();

    let check = |fx: &mut Fixture, size, missing| {
        fx.rescan();
        assert_eq!(fx.scanned("a"), (a, size, missing));
        assert_eq!(fx.tags(a), ["Work", "한글"]);
        assert_eq!(memo(&fx.conn, a).unwrap(), text);
    };
    check(&mut fx, 1, false);
    fx.put("a", 100);
    check(&mut fx, 100, false);
    remove_file(&fx.path("a"));
    check(&mut fx, 100, true);
    fx.put("a", 1000);
    check(&mut fx, 1000, false);
}

#[test]
fn annotation_made_during_a_rescan_survives() {
    let mut fx = Fixture::new();
    fx.put("a", 1);
    fx.rescan();
    let (a, ..) = fx.scanned("a");
    // 파일이 달라져야 훑기가 이 행을 고친다.
    fx.put("a", 100);
    let mut other = fx.connect();
    let mut annotated = false;
    scan::rescan(&mut fx.conn, FileIds::Off, || {
        if !annotated {
            add_tag(&mut other, a, "가").unwrap();
            set_memo(&other, a, "", "메모").unwrap();
            annotated = true;
        }
        false
    })
    .unwrap();
    assert!(annotated);
    assert_eq!(fx.scanned("a"), (a, 100, false));
    assert_eq!(fx.tags(a), ["가"]);
    assert_eq!(memo(&fx.conn, a).unwrap(), "메모");
}

#[test]
fn missing_and_removed_files_can_be_annotated() {
    let mut fx = Fixture::new();
    for id in fx.hidden_files() {
        fx.add(id, "가");
        fx.add(id, "나");
        fx.remove(id, "가");
        assert_eq!(fx.tags(id), ["나"]);
        set_memo(&fx.conn, id, "", "메모").unwrap();
        assert_eq!(memo(&fx.conn, id).unwrap(), "메모");
    }
}

#[test]
fn unknown_file_is_an_error() {
    let mut fx = Fixture::new();
    let a = fx.file("a");
    fx.add(a, "가");
    let before = fx.dump();
    let unknown = a + 1;
    let not_found = |result: Result<()>| {
        assert!(
            matches!(result, Err(Error::FileNotFound(id)) if id == unknown),
            "{result:?}"
        );
    };
    not_found(add_tag(&mut fx.conn, unknown, "나"));
    not_found(remove_tag(&mut fx.conn, unknown, "가"));
    not_found(tags(&fx.conn, unknown).map(drop));
    not_found(memo(&fx.conn, unknown).map(drop));
    not_found(set_memo(&fx.conn, unknown, "", "메모"));
    assert_eq!(fx.dump(), before);
}
