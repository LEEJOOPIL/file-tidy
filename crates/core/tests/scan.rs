use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

use file_tidy_core::{
    Error, db,
    platform::{FileId, FileIds},
    roots::{self, Root},
    scan::{self, Report},
    text::search_key,
    walk::{FileEntry, Unseen, Walk},
};
use rusqlite::Connection;
use tempfile::TempDir;

// 아래 도우미는 임시 폴더의 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &[u8]) {
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[allow(clippy::disallowed_methods)]
fn remove_file(path: &Path) {
    std::fs::remove_file(path).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn remove_folder(path: &Path) {
    std::fs::remove_dir_all(path).unwrap();
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

/// 폴더 목록을 읽지 못하게 하고, 끝나면 되돌린다.
/// `TempDir`보다 뒤에 선언해야 임시 폴더를 지우기 전에 되돌린다.
struct Denied(PathBuf);

impl Denied {
    fn new(path: &Path) -> Self {
        let guard = Self(path.to_path_buf());
        guard.set(true);
        guard
    }

    #[cfg(unix)]
    #[allow(clippy::disallowed_methods)]
    fn set(&self, denied: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if denied { 0o000 } else { 0o700 };
        let result = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(mode));
        assert!(result.is_ok() || std::thread::panicking(), "{result:?}");
    }

    #[cfg(windows)]
    fn set(&self, denied: bool) {
        // S-1-1-0은 Everyone, RD는 폴더 목록 읽기 권한이다.
        let args = if denied {
            ["/deny", "*S-1-1-0:(RD)"]
        } else {
            ["/remove:d", "*S-1-1-0"]
        };
        let output = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success() || std::thread::panicking(),
            "{output:?}"
        );
    }
}

impl Drop for Denied {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// 임시 폴더와 그 안의 DB. 경로는 모두 임시 폴더 기준의 상대 경로로 적고 `/`로 잇는다.
struct Fixture {
    dir: TempDir,
    conn: Connection,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("meta.db")).unwrap();
        Self { dir, conn }
    }

    fn path(&self, relative: &str) -> PathBuf {
        let mut path = self.dir.path().to_path_buf();
        path.extend(relative.split('/'));
        path
    }

    fn relative(&self, path: &Path) -> String {
        let relative = path.strip_prefix(self.dir.path()).unwrap();
        relative.to_str().unwrap().replace('\\', "/")
    }

    /// 등록만 한다. 실제 폴더는 만들지 않는다.
    fn root(&self, relative: &str) -> Root {
        let path = self.path(relative).to_str().unwrap().to_owned();
        self.conn
            .execute("INSERT INTO roots (path) VALUES (?1)", [&path])
            .unwrap();
        let id = self.conn.last_insert_rowid();
        Root { id, path }
    }

    /// 실제 파일을 만든다. 상위 폴더도 만든다.
    fn put(&self, relative: &str) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        put(&path, relative.as_bytes());
    }

    fn apply(&mut self, scanned: Vec<(Root, Walk)>) -> Report {
        scan::apply(&mut self.conn, scanned).unwrap()
    }

    fn rescan(&mut self, ids: FileIds) -> Report {
        scan::rescan(&mut self.conn, ids, || false).unwrap()
    }

    /// 훑은 결과를 반영한 뒤, 파일마다 지금 경로를 메모와 태그로 단다.
    fn seed(&mut self, scanned: Vec<(Root, Walk)>) {
        self.apply(scanned);
        self.label();
    }

    fn label(&self) {
        for (id, path) in self.rows() {
            let label = self.relative(Path::new(&path));
            let sql = [
                "UPDATE files SET memo = ?2 WHERE id = ?1",
                "INSERT INTO tags (id, name, name_key) VALUES (?1, ?2, ?2)",
                "INSERT INTO file_tags (file_id, tag_id) SELECT ?1, id FROM tags WHERE name = ?2",
            ];
            for sql in sql {
                self.conn.execute(sql, (id, &label)).unwrap();
            }
        }
    }

    fn rows(&self) -> Vec<(i64, String)> {
        self.conn
            .prepare("SELECT id, path FROM files")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// 파일마다 `경로 [처음 경로]`. 사라진 파일은 앞에 `-`가 붙고, 새 파일은 괄호가 비어 있다.
    fn state(&self) -> Vec<String> {
        let mut state: Vec<_> = self
            .conn
            .prepare(
                "SELECT f.path, f.memo, ifnull(group_concat(t.name), ''), f.missing FROM files f
                 LEFT JOIN file_tags ft ON ft.file_id = f.id LEFT JOIN tags t ON t.id = ft.tag_id
                 GROUP BY f.id",
            )
            .unwrap()
            .query_map([], |r| {
                let (path, memo): (String, String) = (r.get(0)?, r.get(1)?);
                assert_eq!(memo, r.get::<_, String>(2)?);
                let mark = if r.get(3)? { "-" } else { "" };
                Ok(format!(
                    "{mark}{} [{memo}]",
                    self.relative(Path::new(&path))
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        state.sort();
        state
    }

    /// 파일 행의 모든 값.
    fn dump(&self) -> Vec<String> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM files ORDER BY id")
            .unwrap();
        let columns = stmt.column_count();
        stmt.query_map([], |r| {
            (0..columns)
                .map(|i| Ok(format!("{:?}", r.get_ref(i)?)))
                .collect::<Result<String, _>>()
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn get<T: rusqlite::types::FromSql>(&self, relative: &str, column: &str) -> T {
        let path = self.path(relative);
        let sql = format!("SELECT {column} FROM files WHERE path = ?1");
        self.conn
            .query_row(&sql, [path.to_str().unwrap()], |r| r.get(0))
            .unwrap()
    }

    fn unseen(&self, report: &Report) -> Vec<String> {
        report
            .unseen
            .iter()
            .map(|u| self.relative(&u.path))
            .collect()
    }

    fn unsure(&self, report: &Report) -> Vec<String> {
        let mut paths: Vec<_> = report
            .unsure
            .iter()
            .map(|p| self.relative(Path::new(p)))
            .collect();
        paths.sort();
        paths
    }
}

/// `root`를 훑어 이 파일들을 찾은 것으로 꾸민다. 숫자는 파일 ID이고 0이면 모른다는 뜻이다.
fn found(root: &Root, files: &[(&str, u8)]) -> (Root, Walk) {
    let files = files.iter().map(|&(relative, id)| {
        let mut path = PathBuf::from(&root.path);
        path.extend(relative.split('/'));
        FileEntry {
            path: path.to_str().unwrap().to_owned(),
            name: path.file_name().unwrap().to_str().unwrap().to_owned(),
            size: 1,
            modified_ms: 1,
            online_only: false,
            file_id: (id != 0).then_some(FileId {
                volume_serial: 7,
                id: [id; 16],
            }),
        }
    });
    let walk = Walk {
        files: files.collect(),
        ..Walk::default()
    };
    (root.clone(), walk)
}

fn not_seen(path: PathBuf) -> Unseen {
    let reason = Error::Io(ErrorKind::PermissionDenied.into());
    Unseen { path, reason }
}

#[test]
fn changed_id_on_same_path_keeps_tags() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);

    // 한 번에 값 하나만 바꿔, 어느 값이 바뀌어도 저장하는지 본다.
    for (id, size, modified_ms) in [(2, 1, 1), (2, 20, 1), (2, 20, -30)] {
        let mut saved = found(&r, &[("a", id)]);
        saved.1.files[0].size = size;
        saved.1.files[0].modified_ms = modified_ms;
        let report = fx.apply(vec![saved]);
        assert_eq!(fx.state(), ["r/a [r/a]"]);
        assert_eq!(fx.get::<[u8; 16]>("r/a", "file_id"), [id; 16]);
        assert_eq!(fx.get::<i64>("r/a", "size"), size);
        assert_eq!(fx.get::<i64>("r/a", "modified_ms"), modified_ms);
        assert!(report.unsure.is_empty(), "{report:?}");
    }
}

#[test]
fn unknown_id_keeps_the_stored_id() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);
    let mut unknown = found(&r, &[("a", 0)]);
    unknown.1.files[0].size = 2;
    fx.apply(vec![unknown]);
    assert_eq!(fx.get::<i64>("r/a", "size"), 2);
    assert_eq!(fx.get::<[u8; 16]>("r/a", "file_id"), [1; 16]);
    assert_eq!(fx.get::<i64>("r/a", "volume_serial"), 7);
}

#[test]
fn rows_under_unseen_are_not_missing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    let files = [("a/1", 0), ("ab/2", 0), ("c", 0), ("d", 0)];
    fx.seed(vec![found(&r, &files)]);

    let mut walked = found(&r, &[]);
    walked.1.unseen = vec![not_seen(fx.path("r/a")), not_seen(fx.path("r/c"))];
    let report = fx.apply(vec![walked]);
    assert_eq!(
        fx.state(),
        [
            "-r/ab/2 [r/ab/2]",
            "-r/d [r/d]",
            "r/a/1 [r/a/1]",
            "r/c [r/c]"
        ]
    );
    assert_eq!(fx.unseen(&report), ["r/a", "r/c"]);
}

#[test]
fn rows_under_a_link_are_not_missing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a/1", 0), ("ab/2", 0), ("c", 0)])]);

    let mut walked = found(&r, &[]);
    walked.1.links = vec![fx.path("r/a"), fx.path("r/c")];
    fx.apply(vec![walked]);
    assert_eq!(
        fx.state(),
        ["-r/ab/2 [r/ab/2]", "r/a/1 [r/a/1]", "r/c [r/c]"]
    );
}

#[test]
fn empty_root_is_reported_and_nothing_goes_missing() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    // 처음부터 빈 폴더는 이상한 일이 아니다.
    let report = fx.apply(vec![found(&r, &[]), found(&s, &[])]);
    assert!(report.unseen.is_empty(), "{report:?}");
    fx.seed(vec![
        found(&r, &[("a", 0), ("b", 0)]),
        found(&s, &[("c", 0), ("d", 0)]),
    ]);

    let report = fx.apply(vec![found(&r, &[]), found(&s, &[("d", 0)])]);
    assert_eq!(
        fx.state(),
        ["-s/c [s/c]", "r/a [r/a]", "r/b [r/b]", "s/d [s/d]"]
    );
    assert_eq!(fx.unseen(&report), ["r"]);
    assert!(
        matches!(&report.unseen[0].reason, Error::Io(e) if e.kind() == ErrorKind::NotFound),
        "{report:?}"
    );
}

#[test]
fn rows_of_removed_roots_are_untouched() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![found(&r, &[("a", 1)]), found(&s, &[("b", 2)])]);
    roots::remove(&fx.conn, r.id).unwrap();

    let report = fx.apply(vec![found(&s, &[("b", 2), ("c", 1)])]);
    assert_eq!(fx.state(), ["r/a [r/a]", "s/b [s/b]", "s/c []"]);
    assert_eq!(fx.get::<i64>("r/a", "root_id"), r.id);
    assert_eq!(fx.unsure(&report), ["s/c"]);
}

#[test]
fn root_removed_during_walk_is_skipped() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![found(&r, &[("a", 1)]), found(&s, &[("b", 2)])]);

    let mut stale = found(&r, &[("new", 3)]);
    stale.1.unseen = vec![not_seen(fx.path("r/x"))];
    let walked = vec![stale, found(&s, &[("c", 2)])];
    roots::remove(&fx.conn, r.id).unwrap();
    let report = fx.apply(walked);
    assert!(
        fx.state().contains(&"r/a [r/a]".to_owned()),
        "{:?}",
        fx.state()
    );
    assert_eq!(fx.rows().iter().filter(|r| r.1.contains("new")).count(), 0);
    assert!(fx.get::<i64>("s/c", "id") > 0);
    assert!(report.unseen.is_empty(), "{report:?}");
}

#[test]
fn files_taken_over_during_walk_are_untouched() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("sub/a", 1), ("b", 2)])]);

    let walked = found(&r, &[("sub/new", 3)]);
    let sub = fx.path("r/sub");
    std::fs::create_dir_all(&sub).unwrap();
    roots::remove(&fx.conn, r.id).unwrap();
    let id = roots::add(&mut fx.conn, &sub).unwrap();
    assert_eq!(fx.get::<i64>("r/sub/a", "root_id"), id);

    fx.apply(vec![walked]);
    assert_eq!(fx.state(), ["r/b [r/b]", "r/sub/a [r/sub/a]"]);
    assert_eq!(fx.get::<i64>("r/sub/a", "root_id"), id);
}

#[test]
fn db_error_rolls_everything_back() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2), ("c", 3)])]);
    let before = fx.dump();
    assert_eq!(before.len(), 3);
    let mut walked = found(&r, &[("a", 2), ("b", 1), ("d", 4)]);
    walked.1.files[0].size = 5;

    // 어떤 순서로 쓰더라도 마지막 쓰기에서 실패하는 경우가 들어 있다.
    for event in [
        "INSERT ON main.files",
        "UPDATE ON main.files WHEN NEW.missing = 0 AND NEW.path NOT LIKE 'moving:%'",
        "UPDATE ON main.files WHEN NEW.missing = 1",
    ] {
        let sql = format!(
            "CREATE TEMP TRIGGER fail BEFORE {event} BEGIN SELECT RAISE(ABORT, 'fail'); END"
        );
        fx.conn.execute_batch(&sql).unwrap();
        let (root, walk) = &walked;
        let again = Walk {
            files: walk.files.clone(),
            ..Walk::default()
        };
        let result = scan::apply(&mut fx.conn, vec![(root.clone(), again)]);
        assert!(matches!(result, Err(Error::Sqlite(_))), "{event}");
        assert_eq!(fx.dump(), before, "{event}");
        fx.conn.execute_batch("DROP TRIGGER temp.fail").unwrap();
    }
    fx.apply(vec![walked]);
    assert_ne!(fx.dump(), before);
}

#[test]
fn nfc_and_nfd_names_are_different_paths() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    let (nfc, nfd) = ("\u{ac00}", "\u{1100}\u{1161}");
    assert_eq!(search_key(nfc), search_key(nfd));
    fx.seed(vec![found(&r, &[(nfc, 0)])]);
    fx.apply(vec![found(&r, &[(nfd, 0)])]);
    assert_eq!(
        fx.state(),
        [format!("-r/{nfc} [r/{nfc}]"), format!("r/{nfd} []")]
    );
}

#[test]
fn first_scan_adds_files_with_search_keys() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.put("r/하위/보고서 ABC.TXT");
    fx.put("r/b");
    let report = fx.rescan(FileIds::Off);
    assert_eq!(fx.state(), ["r/b []", "r/하위/보고서 ABC.TXT []"]);
    assert!(report.unseen.is_empty() && report.unsure.is_empty());

    let file = "r/하위/보고서 ABC.TXT";
    let path = fx.path(file);
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let modified = modified.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    assert_eq!(fx.get::<String>(file, "name"), "보고서 ABC.TXT");
    assert_eq!(fx.get::<String>(file, "name_key"), "보고서 abc.txt");
    assert_eq!(
        fx.get::<String>(file, "path_key"),
        search_key(path.to_str().unwrap())
    );
    assert_eq!(fx.get::<i64>(file, "root_id"), r.id);
    assert_eq!(fx.get::<i64>(file, "size"), file.len() as i64);
    assert_eq!(
        fx.get::<i64>(file, "modified_ms"),
        modified.as_millis() as i64
    );
    assert_eq!(fx.get::<Option<i64>>(file, "volume_serial"), None);
    assert_eq!(fx.get::<Option<[u8; 16]>>(file, "file_id"), None);
}

#[test]
fn missing_file_keeps_tags_and_comes_back() {
    let mut fx = Fixture::new();
    fx.root("r");
    fx.put("r/a");
    fx.put("r/b");
    fx.rescan(FileIds::Off);
    fx.label();

    remove_file(&fx.path("r/a"));
    fx.rescan(FileIds::Off);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b [r/b]"]);
    fx.put("r/a");
    fx.rescan(FileIds::Off);
    assert_eq!(fx.state(), ["r/a [r/a]", "r/b [r/b]"]);

    // 다시 만든 파일은 시각이 달라진다. 크기, 시각, ID가 모두 그대로여도 돌아와야 한다.
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    fx.apply(vec![found(&r, &[("b", 2)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b [r/b]"]);
    fx.apply(vec![found(&r, &[("a", 1), ("b", 2)])]);
    assert_eq!(fx.state(), ["r/a [r/a]", "r/b [r/b]"]);
}

#[test]
fn denied_folder_is_not_missing() {
    let mut fx = Fixture::new();
    fx.root("r");
    fx.put("r/m/a");
    fx.put("r/b");
    fx.rescan(FileIds::Off);
    fx.label();

    remove_file(&fx.path("r/b"));
    let denied = fx.path("r/m");
    let guard = Denied::new(&denied);
    std::fs::read_dir(&denied).expect_err("거부되어야 한다");
    let report = fx.rescan(FileIds::Off);
    drop(guard);
    assert_eq!(fx.state(), ["-r/b [r/b]", "r/m/a [r/m/a]"]);
    assert_eq!(fx.unseen(&report), ["r/m"]);
}

#[test]
fn unavailable_root_is_not_missing() {
    let mut fx = Fixture::new();
    fx.root("r");
    fx.root("s");
    for file in ["r/a", "s/b", "s/c"] {
        fx.put(file);
    }
    fx.rescan(FileIds::Off);
    fx.label();

    remove_folder(&fx.path("r"));
    remove_file(&fx.path("s/b"));
    let report = fx.rescan(FileIds::Off);
    assert_eq!(fx.state(), ["-s/b [s/b]", "r/a [r/a]", "s/c [s/c]"]);
    assert_eq!(fx.unseen(&report), ["r"]);
}

#[test]
fn folder_that_became_a_link_is_not_missing() {
    let mut fx = Fixture::new();
    fx.root("r");
    for file in ["r/sub/a", "r/b", "r/c", "outside/x"] {
        fx.put(file);
    }
    fx.rescan(FileIds::Off);
    fx.label();

    remove_folder(&fx.path("r/sub"));
    remove_file(&fx.path("r/b"));
    link_dir(&fx.path("outside"), &fx.path("r/sub"));
    fx.rescan(FileIds::Off);
    assert_eq!(fx.state(), ["-r/b [r/b]", "r/c [r/c]", "r/sub/a [r/sub/a]"]);
}

#[test]
fn cancelled_rescan_changes_nothing() {
    let mut fx = Fixture::new();
    fx.root("r");
    fx.root("s");
    for file in ["r/a", "r/b", "r/sub/c", "s/d", "s/e"] {
        fx.put(file);
    }
    fx.rescan(FileIds::Off);
    fx.label();
    for file in ["r/a", "s/d"] {
        remove_file(&fx.path(file));
    }
    fx.put("s/new");
    let before = fx.dump();
    assert_eq!(before.len(), 5);

    let mut stop_at = 0;
    loop {
        stop_at += 1;
        let mut calls = 0;
        let result = scan::rescan(&mut fx.conn, FileIds::Off, || {
            calls += 1;
            calls == stop_at
        });
        if result.is_ok() {
            break;
        }
        assert!(
            matches!(result, Err(Error::Cancelled)),
            "{stop_at}: {result:?}"
        );
        assert_eq!(fx.dump(), before, "{stop_at}");
    }
    // 폴더 셋과 그 안의 항목 다섯마다 멈출 수 있었는지 본다.
    assert!(stop_at > 3 + 5, "{stop_at}");
    assert_eq!(
        fx.state(),
        [
            "-r/a [r/a]",
            "-s/d [s/d]",
            "r/b [r/b]",
            "r/sub/c [r/sub/c]",
            "s/e [s/e]",
            "s/new []"
        ]
    );
}

#[test]
fn unchanged_rescan_writes_nothing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    let changes = |fx: &Fixture| -> i64 {
        fx.conn
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap()
    };
    fx.apply(vec![found(&r, &[("a", 1), ("gone", 2)])]);
    fx.apply(vec![found(&r, &[("a", 1)])]);
    let before = changes(&fx);
    assert_eq!(before, 1 + 2 + 1);
    fx.apply(vec![found(&r, &[("a", 1)])]);
    fx.apply(vec![found(&r, &[("a", 0)])]);
    assert_eq!(changes(&fx), before);

    let mut fx = Fixture::new();
    fx.root("r");
    fx.put("r/a");
    fx.put("r/b");
    fx.rescan(FileIds::On);
    let before = changes(&fx);
    assert_eq!(before, 1 + 2);
    fx.rescan(FileIds::On);
    assert_eq!(changes(&fx), before);
}

/// 상대 경로마다 (파일 내용, 수정 시각). 폴더는 내용이 없다.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Option<Vec<u8>>, SystemTime)> {
    let mut entries = BTreeMap::new();
    let mut paths = vec![root.to_path_buf()];
    while let Some(path) = paths.pop() {
        let metadata = std::fs::metadata(&path).unwrap();
        let content = if metadata.is_dir() {
            paths.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            None
        } else {
            Some(read(&path))
        };
        entries.insert(path, (content, metadata.modified().unwrap()));
    }
    entries
}

#[test]
fn rescan_leaves_files_unchanged() {
    let mut fx = Fixture::new();
    fx.root("r");
    fx.put("r/a");
    fx.put("r/하위/한글.txt");
    let folder = fx.path("r");
    let before = snapshot(&folder);
    assert_eq!(before.len(), 4);
    for ids in [FileIds::Off, FileIds::On] {
        fx.rescan(ids);
        assert_eq!(fx.rows().len(), 2);
        assert_eq!(snapshot(&folder), before);
    }
}

#[test]
fn id_match_moves_tags_on_rename() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    let report = fx.apply(vec![found(&r, &[("b", 2), ("sub/C", 1)])]);
    assert_eq!(fx.state(), ["r/b [r/b]", "r/sub/C [r/a]"]);
    assert_eq!(fx.get::<String>("r/sub/C", "name"), "C");
    assert_eq!(fx.get::<String>("r/sub/C", "name_key"), "c");
    assert_eq!(
        fx.get::<String>("r/sub/C", "path_key"),
        search_key(fx.path("r/sub/C").to_str().unwrap())
    );
    assert!(report.unsure.is_empty(), "{report:?}");
}

/// 드라이브를 통째로 등록하면 휴지통도 훑는다. 버린 파일을 따라가면 옛 자리에 다시 만든 파일에
/// 태그가 돌아오지 않는다.
#[test]
fn file_in_the_recycle_bin_is_not_followed() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    let trash = ("$Recycle.Bin/S-1/$RAB12.txt", 1);
    fx.seed(vec![found(&r, &[("a.txt", 1), ("b", 2)])]);
    fx.apply(vec![found(&r, &[("b", 2), trash])]);
    let binned = "r/$Recycle.Bin/S-1/$RAB12.txt []";
    assert_eq!(fx.state(), ["-r/a.txt [r/a.txt]", binned, "r/b [r/b]"]);
    // 새 버전을 옛 자리에 두거나, 버린 파일을 다른 자리로 되돌리면 이어진다.
    fx.apply(vec![found(&r, &[("b", 2), trash, ("a.txt", 3)])]);
    assert_eq!(fx.state(), [binned, "r/a.txt [r/a.txt]", "r/b [r/b]"]);
}

#[test]
fn file_restored_from_the_recycle_bin_is_followed() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    fx.apply(vec![found(&r, &[("b", 2), ("$RECYCLE.BIN/S-1/$RAB12", 1)])]);
    fx.apply(vec![found(&r, &[("b", 2), ("sub/a", 1)])]);
    let binned = "-r/$RECYCLE.BIN/S-1/$RAB12 []";
    assert_eq!(fx.state(), [binned, "r/b [r/b]", "r/sub/a [r/a]"]);
}

/// 등록을 해제한 폴더에서 옮긴 파일을 이은 뒤에도, 다음에 옮기면 ID로 따라간다.
#[test]
fn linked_file_with_the_same_id_is_followed_again() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![found(&r, &[("a", 1)]), found(&s, &[("b", 2)])]);
    file_tidy_core::roots::remove(&fx.conn, r.id).unwrap();
    fx.apply(vec![found(&s, &[("b", 2), ("a", 1)])]);
    let (old, new) = (fx.get("r/a", "id"), fx.get("s/a", "id"));
    file_tidy_core::reconnect::link(&mut fx.conn, &[(old, new)], false).unwrap();
    let report = fx.apply(vec![found(&s, &[("b", 2), ("새 이름", 1)])]);
    assert_eq!(fx.state(), ["-r/a []", "s/b [s/b]", "s/새 이름 [r/a]"]);
    assert!(report.unsure.is_empty(), "{report:?}");
}

#[test]
fn id_match_moves_tags_between_roots() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![
        found(&r, &[("a", 1), ("b", 2)]),
        found(&s, &[("c", 3)]),
    ]);
    fx.apply(vec![
        found(&r, &[("b", 2)]),
        found(&s, &[("a", 1), ("c", 3)]),
    ]);
    assert_eq!(fx.state(), ["r/b [r/b]", "s/a [r/a]", "s/c [s/c]"]);
    assert_eq!(fx.get::<i64>("s/a", "root_id"), s.id);
}

#[test]
fn moving_everything_out_of_a_root_keeps_tags() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)]), found(&s, &[])]);

    // `b`가 어디로 갔는지는 알 수 없다.
    let report = fx.apply(vec![found(&r, &[]), found(&s, &[("a", 1)])]);
    assert_eq!(fx.state(), ["r/b [r/b]", "s/a [r/a]"]);
    assert_eq!(fx.unseen(&report), ["r"]);

    let report = fx.apply(vec![found(&r, &[]), found(&s, &[("a", 1), ("b", 2)])]);
    assert_eq!(fx.state(), ["s/a [r/a]", "s/b [r/b]"]);
    assert!(report.unseen.is_empty(), "{report:?}");
}

#[test]
fn missing_file_that_returns_elsewhere_is_matched_by_id() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    fx.apply(vec![found(&r, &[("b", 2)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b [r/b]"]);
    fx.apply(vec![found(&r, &[("b", 2), ("c", 1)])]);
    assert_eq!(fx.state(), ["r/b [r/b]", "r/c [r/a]"]);
}

#[test]
fn id_match_needs_the_old_path_to_be_seen_gone() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    let seed = [found(&r, &[("denied/a", 1), ("link/b", 2), ("c", 3)])];
    fx.seed(seed.into());

    let mut walked = found(&r, &[("c", 3), ("x", 1), ("y", 2)]);
    walked.1.unseen = vec![not_seen(fx.path("r/denied"))];
    walked.1.links = vec![fx.path("r/link")];
    let report = fx.apply(vec![walked]);
    let kept = [
        "r/c [r/c]",
        "r/denied/a [r/denied/a]",
        "r/link/b [r/link/b]",
    ];
    assert_eq!(fx.state()[..3], kept);
    assert_eq!(fx.state()[3..], ["r/x []", "r/y []"]);
    assert_eq!(fx.unsure(&report), ["r/x", "r/y"]);

    // `r`은 이번에 훑지 않았다.
    let report = fx.apply(vec![found(&s, &[("z", 3)])]);
    assert_eq!(fx.state()[..3], kept);
    assert_eq!(fx.unsure(&report), ["s/z"]);
}

#[test]
fn two_entries_with_one_id_move_nothing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);
    let report = fx.apply(vec![found(&r, &[("b", 1), ("c", 1)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b []", "r/c []"]);
    assert_eq!(fx.unsure(&report), ["r/b", "r/c"]);
}

#[test]
fn two_rows_with_one_id_move_nothing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 1)])]);
    let report = fx.apply(vec![found(&r, &[("c", 1)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "-r/b [r/b]", "r/c []"]);
    assert_eq!(fx.unsure(&report), ["r/c"]);
}

#[test]
fn same_id_on_another_volume_is_not_a_match() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);
    let mut walked = found(&r, &[("b", 1)]);
    walked.1.files[0].file_id.as_mut().unwrap().volume_serial = 8;
    let report = fx.apply(vec![walked]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b []"]);
    assert!(report.unsure.is_empty(), "{report:?}");
}

/// 원본의 이름을 바꿔 백업으로 두고 새 파일을 원래 이름으로 저장한 경우.
#[test]
fn save_that_keeps_a_backup_leaves_tags_on_the_path() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);
    let report = fx.apply(vec![found(&r, &[("a", 3), ("c", 1)])]);
    assert_eq!(fx.state(), ["r/a [r/a]", "r/c []"]);
    assert_eq!(fx.unsure(&report), ["r/a", "r/c"]);
}

/// `b`를 `c`로, `a`를 `b`로 바꾼 경우.
#[test]
fn chain_keeps_tags_on_paths_and_is_reported() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    let report = fx.apply(vec![found(&r, &[("b", 1), ("c", 2)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b [r/b]", "r/c []"]);
    assert_eq!(fx.unsure(&report), ["r/b", "r/c"]);
}

#[test]
fn overwritten_path_keeps_its_tags_and_is_reported() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2)])]);
    let report = fx.apply(vec![found(&r, &[("b", 1)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/b [r/b]"]);
    assert_eq!(fx.unsure(&report), ["r/b"]);
}

#[test]
fn row_without_an_id_that_gets_a_known_id_is_reported() {
    // `b`로 `a`를 덮어쓴 경우.
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 0), ("b", 2)])]);
    let report = fx.apply(vec![found(&r, &[("a", 2)])]);
    assert_eq!(fx.state(), ["-r/b [r/b]", "r/a [r/a]"]);
    assert_eq!(fx.unsure(&report), ["r/a"]);

    // 이름을 바꾼 뒤 처음 훑을 때 ID를 얻지 못해 새 파일로 넣은 경우.
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1)])]);
    let report = fx.apply(vec![found(&r, &[("c", 0)])]);
    assert!(report.unsure.is_empty(), "{report:?}");
    let report = fx.apply(vec![found(&r, &[("c", 1)])]);
    assert_eq!(fx.state(), ["-r/a [r/a]", "r/c []"]);
    assert_eq!(fx.unsure(&report), ["r/c"]);
}

#[test]
fn turning_ids_on_reports_nothing() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 0), ("b", 0)])]);
    let report = fx.apply(vec![found(&r, &[("a", 1), ("b", 2)])]);
    assert_eq!(fx.state(), ["r/a [r/a]", "r/b [r/b]"]);
    assert_eq!(fx.get::<[u8; 16]>("r/a", "file_id"), [1; 16]);
    assert!(report.unsure.is_empty(), "{report:?}");
}

#[test]
fn swapped_files_keep_their_own_tags() {
    let mut fx = Fixture::new();
    let (r, s) = (fx.root("r"), fx.root("s"));
    fx.seed(vec![
        found(&r, &[("a", 1), ("b", 2), ("c", 3)]),
        found(&s, &[("d", 4)]),
    ]);
    let report = fx.apply(vec![
        found(&r, &[("a", 2), ("b", 1), ("c", 4)]),
        found(&s, &[("d", 3)]),
    ]);
    assert_eq!(
        fx.state(),
        ["r/a [r/b]", "r/b [r/a]", "r/c [s/d]", "s/d [r/c]"]
    );
    assert_eq!(fx.get::<i64>("s/d", "root_id"), s.id);
    assert_eq!(fx.get::<[u8; 16]>("r/a", "file_id"), [2; 16]);
    assert!(report.unsure.is_empty(), "{report:?}");
}

#[test]
fn three_way_rotation_keeps_tags() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("a", 1), ("b", 2), ("c", 3)])]);
    let report = fx.apply(vec![found(&r, &[("a", 3), ("b", 1), ("c", 2)])]);
    assert_eq!(fx.state(), ["r/a [r/c]", "r/b [r/a]", "r/c [r/b]"]);
    assert!(report.unsure.is_empty(), "{report:?}");
}

#[test]
fn cycle_and_chain_in_one_scan_do_not_mix() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    let files = [("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5)];
    fx.seed(vec![found(&r, &files)]);
    let files = [("c", 4), ("a", 2), ("d", 5), ("b", 1)];
    let report = fx.apply(vec![found(&r, &files)]);
    assert_eq!(
        fx.state(),
        [
            "-r/e [r/e]",
            "r/a [r/b]",
            "r/b [r/a]",
            "r/c [r/c]",
            "r/d [r/d]"
        ]
    );
    assert_eq!(fx.unsure(&report), ["r/c", "r/d"]);
}

#[test]
fn swap_with_a_repeated_id_stays_on_paths() {
    for (seed, walked) in [
        (&[("a", 1), ("b", 2)][..], &[("a", 2), ("b", 1), ("c", 1)]),
        (
            &[("a", 1), ("b", 2), ("c", 1)],
            &[("a", 2), ("b", 1), ("c", 0)],
        ),
    ] {
        let mut fx = Fixture::new();
        let r = fx.root("r");
        fx.seed(vec![found(&r, seed)]);
        let report = fx.apply(vec![found(&r, walked)]);
        assert_eq!(fx.state()[..2], ["r/a [r/a]", "r/b [r/b]"]);
        assert_eq!(fx.unsure(&report)[..2], ["r/a", "r/b"]);
    }
}

#[cfg(not(windows))]
#[test]
fn case_variants_are_different_paths() {
    let mut fx = Fixture::new();
    let r = fx.root("r");
    fx.seed(vec![found(&r, &[("Foo", 0)])]);
    fx.apply(vec![found(&r, &[("foo", 0)])]);
    assert_eq!(fx.state(), ["-r/Foo [r/Foo]", "r/foo []"]);
}

#[cfg(windows)]
mod windows {
    use super::*;

    // 임시 폴더의 파일만 옮긴다. 사용자 파일이 아니므로 허용한다.
    #[allow(clippy::disallowed_methods)]
    fn rename(from: &Path, to: &Path) {
        std::fs::rename(from, to).unwrap();
    }

    #[test]
    fn case_only_rename_keeps_tags() {
        let mut fx = Fixture::new();
        fx.root("r");
        fx.put("r/Sub/Foo.TXT");
        fx.put("r/b");
        fx.rescan(FileIds::Off);
        fx.label();

        rename(&fx.path("r/Sub/Foo.TXT"), &fx.path("r/Sub/foo.txt"));
        rename(&fx.path("r/Sub"), &fx.path("r/sub"));
        fx.rescan(FileIds::Off);
        assert_eq!(fx.state(), ["r/b [r/b]", "r/sub/foo.txt [r/Sub/Foo.TXT]"]);
        assert_eq!(fx.get::<String>("r/sub/foo.txt", "name"), "foo.txt");
    }

    /// 폴더마다 대소문자를 구별하도록 설정할 수 있어 둘 다 있을 수 있다.
    #[test]
    fn case_variants_that_both_exist_stay_apart() {
        let mut fx = Fixture::new();
        let r = fx.root("r");
        fx.seed(vec![found(&r, &[("foo", 0)])]);
        fx.apply(vec![found(&r, &[("Foo", 0), ("foo", 0)])]);
        assert_eq!(fx.state(), ["r/Foo []", "r/foo [r/foo]"]);

        // 어느 쪽이 바뀐 것인지 알 수 없으면 잇지 않는다.
        fx.apply(vec![found(&r, &[("FOO", 0)])]);
        assert_eq!(fx.state(), ["-r/Foo []", "-r/foo [r/foo]", "r/FOO []"]);

        let mut fx = Fixture::new();
        let r = fx.root("r");
        fx.seed(vec![found(&r, &[("foo", 0)])]);
        fx.apply(vec![found(&r, &[("Foo", 0), ("FOO", 0)])]);
        assert_eq!(fx.state(), ["-r/foo [r/foo]", "r/FOO []", "r/Foo []"]);
    }

    /// 검색 키가 같아도 정규화 형태가 다르면 다른 이름이다.
    #[test]
    fn case_match_tells_nfc_and_nfd_apart() {
        let mut fx = Fixture::new();
        let r = fx.root("r");
        let (nfc, nfd) = ("\u{ac00}", "\u{1100}\u{1161}");
        fx.seed(vec![found(&r, &[(&format!("{nfc}A"), 0)])]);
        let (same, other) = (format!("{nfc}a"), format!("{nfd}a"));
        fx.apply(vec![found(&r, &[(&other, 0), (&same, 0)])]);
        assert_eq!(
            fx.state(),
            [format!("r/{other} []"), format!("r/{same} [r/{nfc}A]")]
        );
    }

    #[test]
    fn unseen_ignores_case() {
        let mut fx = Fixture::new();
        let r = fx.root("r");
        fx.seed(vec![found(&r, &[("Sub/a", 0), ("Link/b", 0), ("c", 0)])]);
        let mut walked = found(&r, &[]);
        walked.1.unseen = vec![not_seen(fx.path("r/sub"))];
        walked.1.links = vec![fx.path("r/link")];
        fx.apply(vec![walked]);
        assert_eq!(
            fx.state(),
            ["-r/c [r/c]", "r/Link/b [r/Link/b]", "r/Sub/a [r/Sub/a]"]
        );
    }

    #[test]
    fn folder_that_became_a_junction_is_not_missing() {
        let mut fx = Fixture::new();
        fx.root("r");
        for file in ["r/sub/a", "r/b", "r/c", "outside/x"] {
            fx.put(file);
        }
        fx.rescan(FileIds::Off);
        fx.label();

        remove_folder(&fx.path("r/sub"));
        remove_file(&fx.path("r/b"));
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(fx.path("r/sub"))
            .arg(fx.path("outside"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        // 정션이 실제로 대상 폴더로 이어지는지 확인한다.
        assert!(std::fs::metadata(fx.path("r/sub/x")).is_ok());
        fx.rescan(FileIds::Off);
        assert_eq!(fx.state(), ["-r/b [r/b]", "r/c [r/c]", "r/sub/a [r/sub/a]"]);
    }

    /// 파일 ID를 켜고 두 폴더를 훑어 파일마다 처음 경로를 태그로 단다.
    fn tracked(files: &[&str]) -> Fixture {
        let mut fx = Fixture::new();
        for root in ["r", "s"] {
            fx.root(root);
            std::fs::create_dir_all(fx.path(root)).unwrap();
        }
        for file in files {
            fx.put(file);
        }
        fx.rescan(FileIds::On);
        fx.label();
        fx
    }

    fn assert_moved(mut fx: Fixture, expected: &[&str]) {
        let report = fx.rescan(FileIds::On);
        assert_eq!(fx.state(), expected);
        assert!(
            report.unseen.is_empty() && report.unsure.is_empty(),
            "{report:?}"
        );
    }

    #[test]
    fn rename_and_move_keep_tags() {
        let fx = tracked(&["r/a", "r/b", "r/c"]);
        std::fs::create_dir_all(fx.path("r/하위")).unwrap();
        rename(&fx.path("r/a"), &fx.path("r/새 이름"));
        rename(&fx.path("r/b"), &fx.path("r/하위/b"));
        assert_moved(fx, &["r/c [r/c]", "r/새 이름 [r/a]", "r/하위/b [r/b]"]);
    }

    #[test]
    fn move_between_roots_keeps_tags() {
        let fx = tracked(&["r/a", "s/b"]);
        // `r`이 비어도 파일이 간 곳을 알면 빈 폴더로 알리지 않는다.
        rename(&fx.path("r/a"), &fx.path("s/a"));
        assert_moved(fx, &["s/a [r/a]", "s/b [s/b]"]);
    }

    #[test]
    fn swap_keeps_tags() {
        let fx = tracked(&["r/a", "r/b"]);
        rename(&fx.path("r/a"), &fx.path("r/tmp"));
        rename(&fx.path("r/b"), &fx.path("r/a"));
        rename(&fx.path("r/tmp"), &fx.path("r/b"));
        assert_moved(fx, &["r/a [r/b]", "r/b [r/a]"]);
    }

    /// 새 파일을 만들어 원래 이름으로 덮어쓰는 저장 방식.
    #[test]
    fn replaced_file_keeps_tags() {
        let mut fx = tracked(&["r/a", "r/b"]);
        let old: [u8; 16] = fx.get("r/a", "file_id");
        fx.put("r/tmp");
        rename(&fx.path("r/tmp"), &fx.path("r/a"));
        let report = fx.rescan(FileIds::On);
        assert_eq!(fx.state(), ["r/a [r/a]", "r/b [r/b]"]);
        assert_ne!(fx.get::<[u8; 16]>("r/a", "file_id"), old);
        assert!(report.unsure.is_empty(), "{report:?}");
    }
}
