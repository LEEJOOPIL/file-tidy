use std::{
    path::{MAIN_SEPARATOR, Path, PathBuf},
    time::{Duration, SystemTime},
};

use file_tidy_core::{
    Error,
    annotate::{add_tag, all_tags, memo, set_memo, tags},
    db,
    organize::{
        Contents, FolderSize, Note, add_files, add_folder, add_note, contents, copy_note,
        folder_size, folders, move_note, note, other_folders, remove_file, remove_folder,
        remove_note, rename_folder, set_note,
    },
    platform::FileIds,
    roots, scan,
    search::{file, search},
    walk::walk,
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
fn delete(path: &Path) {
    std::fs::remove_file(path).unwrap();
}

#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn set_modified(path: &Path, time: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// 임시 폴더와 그 안의 DB. 경로는 모두 임시 폴더 기준으로 적는다.
struct Fixture {
    // 먼저 선언한 필드가 먼저 닫힌다. Windows에서는 DB가 열려 있으면 임시 폴더를 지울 수 없다.
    conn: Connection,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("meta.db")).unwrap();
        Self { conn, dir }
    }

    fn connect(&self) -> Connection {
        db::open(&self.dir.path().join("meta.db")).unwrap()
    }

    fn path(&self, relative: &str) -> PathBuf {
        let mut path = self.dir.path().to_path_buf();
        path.extend(relative.split('/'));
        path
    }

    /// 실제 파일을 만든다.
    fn put(&self, relative: &str) -> PathBuf {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        put(&path, b"0123");
        path
    }

    fn root(&mut self, relative: &str) -> i64 {
        let path = self.path(relative);
        std::fs::create_dir_all(&path).unwrap();
        roots::add(&mut self.conn, &path).unwrap()
    }

    fn rescan(&mut self) {
        let report = scan::rescan(&mut self.conn, FileIds::Off, || false).unwrap();
        assert!(report.unseen.is_empty() && report.unsure.is_empty());
    }

    fn folder(&mut self, parent: Option<i64>, name: &str) -> i64 {
        add_folder(&mut self.conn, parent, name).unwrap()
    }

    fn note(&mut self, folder: i64, title: &str) -> i64 {
        add_note(&mut self.conn, folder, title).unwrap()
    }

    fn link(&mut self, folder: i64, paths: &[&Path]) {
        let paths: Vec<_> = paths.iter().map(|p| p.to_path_buf()).collect();
        add_files(&mut self.conn, folder, &paths).unwrap();
    }

    fn contents(&self, folder: i64) -> Contents {
        contents(&self.conn, folder).unwrap()
    }

    /// 폴더에 든 노트의 번호.
    fn notes(&self, folder: i64) -> Vec<i64> {
        self.contents(folder).notes.iter().map(|n| n.id).collect()
    }

    /// 폴더에 든 파일 하나의 번호.
    fn only_file(&self, folder: i64) -> i64 {
        let files = self.contents(folder).files;
        assert_eq!(files.len(), 1, "{files:?}");
        files[0].id
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.conn.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    /// 파일이 속한 폴더의 저장된 경로와, 등록되어 있는지.
    fn root_of(&self, path: &Path) -> (String, bool) {
        let sql = "SELECT r.path, r.active FROM files f JOIN roots r ON r.id = f.root_id
                   WHERE f.path = ?1";
        let path = path.to_str().unwrap();
        self.conn
            .query_row(sql, [path], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    }

    /// 모든 표의 모든 값.
    fn dump(&self) -> Vec<String> {
        let tables = [
            "roots",
            "files",
            "tags",
            "file_tags",
            "folders",
            "folder_files",
            "notes",
            "folder_notes",
        ];
        let mut rows = Vec::new();
        for table in tables {
            let sql = format!("SELECT * FROM {table}");
            let mut stmt = self.conn.prepare(&sql).unwrap();
            let columns = stmt.column_count();
            let mut found = stmt.query([]).unwrap();
            while let Some(row) = found.next().unwrap() {
                let values: Vec<_> = (0..columns).map(|i| row.get_ref_unwrap(i)).collect();
                rows.push(format!("{table} {values:?}"));
            }
        }
        rows
    }
}

#[test]
fn folders_form_a_tree_in_name_order() {
    let mut fx = Fixture::new();
    assert_eq!(folders(&fx.conn).unwrap(), []);
    let na = fx.folder(None, "나");
    let b = fx.folder(None, "B");
    // 앞뒤 공백은 빼고, 같은 이름도 받는다.
    let inner = fx.folder(Some(na), "  가 나 ");
    let a = fx.folder(None, "a");
    let twin = fx.folder(None, "나");

    let expected = [
        (a, None, "a"),
        (b, None, "B"),
        (inner, Some(na), "가 나"),
        (na, None, "나"),
        (twin, None, "나"),
    ];
    let listed = |conn: &Connection| -> Vec<_> {
        let all = folders(conn).unwrap();
        all.into_iter()
            .map(|f| (f.id, f.parent_id, f.name))
            .collect()
    };
    let expected = expected.map(|(id, parent, name)| (id, parent, name.to_owned()));
    assert_eq!(listed(&fx.conn), expected);
    // 다시 켜도 남는다.
    assert_eq!(listed(&fx.connect()), expected);
}

#[test]
fn renaming_a_folder_keeps_its_place_and_identity() {
    let mut fx = Fixture::new();
    let top = fx.folder(None, "위");
    let id = fx.folder(Some(top), "옛 이름");
    let uid = |fx: &Fixture| -> Vec<u8> {
        let sql = "SELECT uid FROM folders WHERE id = ?1";
        fx.conn.query_row(sql, [id], |r| r.get(0)).unwrap()
    };
    let before = uid(&fx);
    assert_eq!(before.len(), 16);
    rename_folder(&fx.conn, id, " 새 이름 ").unwrap();
    let all = folders(&fx.conn).unwrap();
    let renamed = all.iter().find(|f| f.id == id).unwrap();
    assert_eq!(
        (renamed.parent_id, renamed.name.as_str()),
        (Some(top), "새 이름")
    );
    assert_eq!(uid(&fx), before);
}

#[test]
fn names_that_do_not_fit_on_one_line_are_refused() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let id = fx.note(folder, "노트");
    let before = fx.dump();
    for bad in [
        "",
        " \t ",
        "가\n나",
        "가\0나",
        "가\u{2028}나",
        "가\u{2029}나",
    ] {
        for result in [
            add_folder(&mut fx.conn, None, bad).map(drop),
            rename_folder(&fx.conn, folder, bad),
            add_note(&mut fx.conn, folder, bad).map(drop),
            set_note(&fx.conn, id, ("노트", ""), (bad, "")),
        ] {
            assert!(
                matches!(result, Err(Error::InvalidName)),
                "{bad:?}: {result:?}"
            );
        }
    }
    assert_eq!(fx.dump(), before);
}

#[test]
fn unknown_folders_and_notes_are_errors() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let id = fx.note(folder, "노트");
    let path = fx.put("a.txt");
    let before = fx.dump();
    for unknown in [folder + 1, 0, -1] {
        for result in [
            add_folder(&mut fx.conn, Some(unknown), "이름").map(drop),
            rename_folder(&fx.conn, unknown, "이름"),
            folder_size(&fx.conn, unknown).map(drop),
            remove_folder(&mut fx.conn, unknown),
            contents(&fx.conn, unknown).map(drop),
            add_files(&mut fx.conn, unknown, std::slice::from_ref(&path)),
            remove_file(&mut fx.conn, unknown, 1),
            add_note(&mut fx.conn, unknown, "제목").map(drop),
            copy_note(&mut fx.conn, id, unknown).map(drop),
            move_note(&mut fx.conn, id, folder, unknown).map(drop),
            move_note(&mut fx.conn, id, unknown, folder).map(drop),
            remove_note(&mut fx.conn, id, unknown).map(drop),
        ] {
            assert!(
                matches!(result, Err(Error::FolderNotFound(id)) if id == unknown),
                "{unknown}: {result:?}"
            );
        }
    }
    for unknown in [id + 1, 0, -1] {
        for result in [
            note(&fx.conn, unknown).map(drop),
            set_note(&fx.conn, unknown, ("노트", ""), ("노트", "")),
            copy_note(&mut fx.conn, unknown, folder).map(drop),
            move_note(&mut fx.conn, unknown, folder, folder).map(drop),
            other_folders(&fx.conn, unknown, folder).map(drop),
            remove_note(&mut fx.conn, unknown, folder).map(drop),
        ] {
            assert!(
                matches!(result, Err(Error::NoteNotFound(id)) if id == unknown),
                "{unknown}: {result:?}"
            );
        }
    }
    assert_eq!(fx.dump(), before);
}

/// 맨 위 폴더 `top` 아래에 두 단계가 있고, 층마다 파일과 노트가 있다. 옆에 다른 폴더도 있다.
fn tree(fx: &mut Fixture) -> (i64, i64) {
    let (a, b) = (fx.put("a.txt"), fx.put("b.txt"));
    let top = fx.folder(None, "위");
    let middle = fx.folder(Some(top), "가운데");
    let bottom = fx.folder(Some(middle), "아래");
    let other = fx.folder(None, "옆");
    fx.link(top, &[&a]);
    fx.link(middle, &[&b]);
    fx.link(bottom, &[&a, &b]);
    fx.link(other, &[&a]);
    fx.note(top, "노트 1");
    fx.note(bottom, "노트 2");
    fx.note(other, "노트 3");
    let id = fx.only_file(top);
    add_tag(&mut fx.conn, id, "계약").unwrap();
    set_memo(&fx.conn, id, "", "메모").unwrap();
    (top, other)
}

#[test]
fn removing_a_folder_removes_what_is_inside_but_no_files() {
    let mut fx = Fixture::new();
    let (top, other) = tree(&mut fx);
    let size = |fx: &Fixture, id| {
        let FolderSize {
            folders,
            files,
            notes,
            notes_elsewhere,
        } = folder_size(&fx.conn, id).unwrap();
        assert_eq!(notes_elsewhere, 0);
        (folders, files, notes)
    };
    assert_eq!(size(&fx, top), (2, 4, 2));
    assert_eq!(size(&fx, other), (0, 1, 1));
    let kept = |fx: &Fixture| -> Vec<String> {
        let of_files = ["roots", "files", "tags", "file_tags"];
        let rows = fx.dump().into_iter();
        rows.filter(|r| of_files.contains(&r.split(' ').next().unwrap()))
            .collect()
    };
    let before = kept(&fx);

    remove_folder(&mut fx.conn, top).unwrap();
    assert_eq!(kept(&fx), before);
    let left: Vec<_> = folders(&fx.conn)
        .unwrap()
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(left, [other]);
    assert_eq!(size(&fx, other), (0, 1, 1));
    assert_eq!((fx.count("folder_files"), fx.count("notes")), (1, 1));
    let id = fx.only_file(other);
    assert_eq!(tags(&fx.conn, id).unwrap(), ["계약"]);
    assert_eq!(memo(&fx.conn, id).unwrap(), "메모");
}

#[test]
fn failed_removal_of_a_folder_changes_nothing() {
    let mut fx = Fixture::new();
    let (top, _) = tree(&mut fx);
    let before = fx.dump();
    for table in ["folder_files", "folder_notes", "notes", "folders"] {
        fx.conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER stop BEFORE DELETE ON main.{table}
                 BEGIN SELECT RAISE(ABORT, 'stop'); END;"
            ))
            .unwrap();
        assert!(remove_folder(&mut fx.conn, top).is_err(), "{table}");
        assert_eq!(fx.dump(), before, "{table}");
        fx.conn.execute_batch("DROP TRIGGER stop").unwrap();
    }
    remove_folder(&mut fx.conn, top).unwrap();
}

/// 끌어다 놓은 파일의 행은 훑어서 만든 행과 같아야 하고, 원본은 바뀌지 않아야 한다.
#[test]
fn dropped_file_gets_the_same_row_as_a_scan() {
    let name = "자료/\u{1112}\u{1161}\u{11ab} B.TXT";
    let mut scanned = Fixture::new();
    let path = scanned.put(name);
    let modified = || std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = modified();
    let row = |fx: &Fixture| -> Vec<String> {
        let rows = fx.dump().into_iter();
        rows.filter(|r| r.starts_with("files ")).collect()
    };

    scanned.root("자료");
    scanned.rescan();
    let mut fx = Fixture::new();
    // 소속 폴더의 번호도 같게, 같은 자리를 등록한다.
    roots::add(&mut fx.conn, path.parent().unwrap()).unwrap();
    let folder = fx.folder(None, "폴더");
    fx.link(folder, &[&path]);
    assert_eq!(row(&fx), row(&scanned));
    assert_eq!(row(&fx).len(), 1);

    let files = fx.contents(folder).files;
    assert_eq!(files[0].path, path.to_str().unwrap());
    assert_eq!(files[0].name, name.split('/').next_back().unwrap());
    assert_eq!((files[0].size, files[0].missing), (4, false));
    assert_eq!(read(&path), b"0123");
    assert_eq!(modified(), before);
}

fn link_file(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, link).unwrap();
}

/// 훑기가 목록에 넣는 파일은 끌어다 놓아도 받고, 크기와 시각도 같게 읽는다. 링크로 본 것은
/// 똑같이 링크로 본다.
#[test]
fn dropped_files_are_read_as_a_walk_reads_them() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let epoch = SystemTime::UNIX_EPOCH;
    let part = Duration::from_micros(900);
    let now = Duration::from_millis(1_700_000_000_123);
    for (name, content, time) in [
        ("빈 파일", &b""[..], epoch),
        ("a.txt", b"0123", epoch + now + part),
        ("옛 파일", b"x", epoch - Duration::from_millis(1500) - part),
        (
            "a. b [1] 100%",
            &[7; 70_000],
            epoch + Duration::from_secs(1),
        ),
    ] {
        let path = fx.put(&format!("자료/{name}"));
        put(&path, content);
        set_modified(&path, time);
    }
    let root = fx.path("자료");
    link_file(&root.join("a.txt"), &root.join("링크"));
    // Windows가 아니면 훑기가 특수 파일도 목록에 넣는다.
    #[cfg(unix)]
    let _socket = std::os::unix::net::UnixListener::bind(root.join("s")).unwrap();

    let walk = walk(&root, FileIds::Off, || false).unwrap();
    assert_eq!(walk.files.len(), if cfg!(unix) { 5 } else { 4 });
    for expected in &walk.files {
        fx.link(folder, &[Path::new(&expected.path)]);
        let files = fx.contents(folder).files;
        let dropped = files.iter().find(|f| f.path == expected.path).unwrap();
        assert_eq!(
            (&dropped.name, dropped.size, dropped.modified_ms),
            (&expected.name, expected.size, expected.modified_ms)
        );
    }
    assert_eq!(walk.links, [root.join("링크")]);
    let result = add_files(&mut fx.conn, folder, &walk.links);
    assert!(matches!(result, Err(Error::NotAFile)), "{result:?}");
}

/// Windows의 기존 경로 길이 제한(260자)을 넘는 파일도 넣을 수 있다.
#[test]
fn long_path_can_be_dropped() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let path = fx.put(&format!("{}a.txt", "d/".repeat(200)));
    assert!(path.as_os_str().len() > 260);
    fx.link(folder, &[&path]);
    assert_eq!(fx.contents(folder).files[0].path, path.to_str().unwrap());
}

#[test]
fn spare_separators_and_dots_do_not_make_another_file() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let path = fx.put("안/a.txt");
    let (parent, s) = (path.parent().unwrap().display(), MAIN_SEPARATOR);
    let mut spellings = vec![
        format!("{parent}{s}{s}a.txt"),
        format!("{parent}{s}.{s}a.txt"),
        format!("{}{s}", path.display()),
        path.display().to_string(),
    ];
    if cfg!(windows) {
        spellings.push(path.display().to_string().replace('\\', "/"));
    }
    for spelling in spellings {
        fx.link(folder, &[Path::new(&spelling)]);
        let files = fx.contents(folder).files;
        assert_eq!(files.len(), 1, "{spelling}");
        // 훑기가 만드는 경로와 같아야 다시 훑을 때 같은 행으로 이어진다.
        assert_eq!(files[0].path, path.to_str().unwrap(), "{spelling}");
    }
}

#[test]
fn one_refused_path_cancels_the_whole_drop() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let good = fx.put("안/a.txt");
    let link = fx.path("링크");
    link_file(&good, &link);
    let before = fx.dump();

    #[cfg(unix)]
    let not_unicode = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"bad\xff");
    let cases = [
        ("상대 경로", PathBuf::from("a.txt")),
        ("빈 경로", PathBuf::new()),
        ("..", fx.path("안/../안/a.txt")),
        ("폴더", fx.path("안")),
        ("링크", link),
        ("없는 파일", fx.path("없음.txt")),
        #[cfg(unix)]
        ("유니코드 아님", fx.dir.path().join(not_unicode)),
    ];
    for (state, bad) in cases {
        for paths in [[good.clone(), bad.clone()], [bad, good.clone()]] {
            let err = add_files(&mut fx.conn, folder, &paths).expect_err(state);
            let expected = match state {
                "상대 경로" | "빈 경로" | ".." => matches!(err, Error::NotAbsolute),
                "폴더" | "링크" => matches!(err, Error::NotAFile),
                "없는 파일" => matches!(err, Error::Io(_)),
                _ => matches!(err, Error::NonUnicodePath),
            };
            assert!(expected, "{state}: {err:?}");
            assert_eq!(fx.dump(), before, "{state}");
        }
    }
    add_files(&mut fx.conn, folder, &[]).unwrap();
    assert_eq!(fx.dump(), before);
}

/// DB에 쓰다가 실패해도 앞에서 넣은 파일이 남지 않는다.
#[test]
fn failed_write_links_nothing() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (a, b) = (fx.put("a.txt"), fx.put("b.txt"));
    let before = fx.dump();
    fx.conn
        .execute_batch(
            "CREATE TEMP TRIGGER stop BEFORE INSERT ON main.files WHEN NEW.name = 'b.txt'
             BEGIN SELECT RAISE(ABORT, 'stop'); END;",
        )
        .unwrap();
    assert!(add_files(&mut fx.conn, folder, &[a, b]).is_err());
    assert_eq!(fx.dump(), before);
}

#[test]
fn known_file_keeps_its_row() {
    let mut fx = Fixture::new();
    let (first, second) = (fx.folder(None, "하나"), fx.folder(None, "둘"));
    let path = fx.put("자료/a.txt");
    let root = fx.root("자료");
    fx.rescan();
    let id = search(&fx.conn, "a.txt", &[], 1).unwrap().files[0].id;
    add_tag(&mut fx.conn, id, "계약").unwrap();
    set_memo(&fx.conn, id, "", "메모").unwrap();
    // 뺀 폴더의 파일도 그 행을 쓴다.
    roots::remove(&fx.conn, root).unwrap();

    // 한 번에 두 번, 이미 든 폴더에 다시, 다른 폴더에도 넣는다.
    fx.link(first, &[&path, &path]);
    let once = fx.dump();
    fx.link(first, &[&path]);
    assert_eq!(fx.dump(), once);
    fx.link(second, &[&path]);
    assert_eq!((fx.only_file(first), fx.only_file(second)), (id, id));
    assert_eq!(fx.count("files"), 1);
    assert_eq!(tags(&fx.conn, id).unwrap(), ["계약"]);
    assert_eq!(memo(&fx.conn, id).unwrap(), "메모");

    // 한 폴더에서 빼도 다른 폴더의 연결과 파일 행은 남는다. 없는 연결을 빼도 된다.
    for _ in 0..2 {
        remove_file(&mut fx.conn, first, id).unwrap();
        assert_eq!(fx.contents(first).files, []);
        assert_eq!(fx.only_file(second), id);
    }
    assert_eq!(fx.count("files"), 1);
}

/// 방금 그 자리에서 본 파일을 사라진 파일로 보여 주면 안 된다.
#[test]
fn dropped_file_is_no_longer_missing() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let path = fx.put("a.txt");
    fx.link(folder, &[&path]);
    fx.conn.execute("UPDATE files SET missing = 1", []).unwrap();
    fx.link(folder, &[&path]);
    assert!(!fx.contents(folder).files[0].missing);
}

/// Windows에서 대소문자만 다른 경로는 같은 파일이다. 정규화 형태가 다르면 어디서나 다르다.
#[test]
fn paths_are_compared_by_the_platform_rule() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (lower, upper) = (fx.put("a.txt"), fx.put("A.TXT"));
    // 한 번에 놓은 것끼리도, 이미 있는 행과도 비교한다.
    fx.link(folder, &[&lower, &upper]);
    fx.link(folder, &[&upper]);
    let rows = if cfg!(windows) { 1 } else { 2 };
    assert_eq!(fx.contents(folder).files.len(), rows);
    assert_eq!(fx.count("files"), rows as i64);

    let other = fx.folder(None, "정규화");
    let (nfc, nfd) = (fx.put("가.txt"), fx.put("\u{1100}\u{1161}.txt"));
    fx.link(other, &[&nfc, &nfd]);
    assert_eq!(fx.contents(other).files.len(), 2);
}

#[test]
fn file_outside_registered_folders_belongs_to_a_hidden_root() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (inside, outside) = (fx.put("자료/안/a.txt"), fx.put("밖/b.txt"));
    let near = fx.put("자료 2/c.txt");
    let root = fx.root("자료");
    assert_eq!(fx.count("roots"), 1);
    fx.link(folder, &[&inside]);
    // 필요할 때만 만든다.
    assert_eq!(fx.count("roots"), 1);
    fx.link(folder, &[&outside]);
    fx.link(folder, &[&near]);

    let registered = fx.path("자료").to_str().unwrap().to_owned();
    assert_eq!(fx.root_of(&inside), (registered, true));
    for path in [&outside, &near] {
        assert_eq!(fx.root_of(path), (String::new(), false));
    }
    assert_eq!(fx.count("roots"), 2);
    let listed = roots::list(&fx.conn).unwrap();
    assert_eq!(listed.iter().map(|r| r.id).collect::<Vec<_>>(), [root]);
}

#[test]
fn registering_a_folder_takes_over_the_files_dropped_from_it() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (a, b) = (fx.put("가/안/a.txt"), fx.put("나/b.txt"));
    fx.link(folder, &[&a]);
    let id = fx.only_file(folder);
    fx.link(folder, &[&b]);
    add_tag(&mut fx.conn, id, "계약").unwrap();

    // 빈 경로가 모든 폴더와 겹쳐 보여 거부되거나, 대신 다시 켜지면 안 된다.
    for (name, path) in [("가", &a), ("나", &b)] {
        fx.root(name);
        let registered = fx.path(name).to_str().unwrap().to_owned();
        assert_eq!(fx.root_of(path), (registered, true));
    }
    let hidden = "roots WHERE path = '' AND active = 0";
    assert_eq!(fx.count(hidden), 1);
    let listed = roots::list(&fx.conn).unwrap();
    let paths: Vec<_> = listed.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        [fx.path("가"), fx.path("나")].map(|p| p.to_str().unwrap().to_owned())
    );

    let before = fx.dump();
    fx.rescan();
    assert_eq!(fx.dump(), before);
    assert_eq!(tags(&fx.conn, id).unwrap(), ["계약"]);
}

#[test]
fn rescan_keeps_rows_links_and_tags() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (inside, outside) = (fx.put("자료/a.txt"), fx.put("밖/b.txt"));
    fx.put("자료/c.txt");
    fx.root("자료");
    fx.link(folder, &[&inside, &outside]);
    let ids: Vec<_> = fx.contents(folder).files.iter().map(|f| f.id).collect();
    for &id in &ids {
        add_tag(&mut fx.conn, id, "계약").unwrap();
    }

    // 등록한 폴더 밖의 파일은 훑지 않으므로 사라졌는지 알 수 없다.
    delete(&inside);
    delete(&outside);
    fx.rescan();
    let files = fx.contents(folder).files;
    assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), ids);
    assert_eq!(
        files.iter().map(|f| f.missing).collect::<Vec<_>>(),
        [true, false]
    );
    for &id in &ids {
        assert_eq!(tags(&fx.conn, id).unwrap(), ["계약"]);
    }
}

#[test]
fn files_in_a_folder_are_visible_wherever_they_are() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let (inside, outside) = (fx.put("자료/a.txt"), fx.put("밖/b.txt"));
    let root = fx.root("자료");
    fx.link(folder, &[&inside, &outside]);
    let ids: Vec<_> = fx.contents(folder).files.iter().map(|f| f.id).collect();
    for &id in &ids {
        add_tag(&mut fx.conn, id, "계약").unwrap();
    }
    // 보이는 파일의 번호. 세 곳이 같은 조건을 써야 한다.
    let visible = |fx: &Fixture| -> Vec<i64> {
        let found = search(&fx.conn, "", &[], 10).unwrap();
        let found: Vec<_> = found.files.iter().map(|f| f.id).collect();
        for id in &ids {
            assert_eq!(file(&fx.conn, *id).is_ok(), found.contains(id));
        }
        let tagged = search(&fx.conn, "txt", &["계약".into()], 10).unwrap();
        assert_eq!(tagged.total, found.len());
        let counted: u32 = all_tags(&fx.conn).unwrap().iter().map(|t| t.files).sum();
        assert_eq!(counted as usize, found.len());
        found
    };
    assert_eq!(visible(&fx), ids);
    // 등록을 빼도 정리용 폴더에 있으면 보인다.
    roots::remove(&fx.conn, root).unwrap();
    assert_eq!(visible(&fx), ids);
    remove_file(&mut fx.conn, folder, ids[0]).unwrap();
    assert_eq!(visible(&fx), ids[1..]);
    remove_folder(&mut fx.conn, folder).unwrap();
    assert_eq!(visible(&fx), []);

    // 다시 넣으면 태그가 그대로 있다.
    let folder = fx.folder(None, "새 폴더");
    fx.link(folder, &[&outside]);
    assert_eq!(visible(&fx), ids[1..]);
}

#[test]
fn contents_are_direct_and_in_name_order() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let inner = fx.folder(Some(folder), "안");
    assert_eq!(
        fx.contents(folder),
        Contents {
            files: vec![],
            notes: vec![]
        }
    );
    // 경로 순서와 이름 순서가 다르다.
    let paths = ["1/c.txt", "2/B.txt", "3/a.txt"].map(|p| fx.put(p));
    let [c, b, a] = &paths;
    fx.link(folder, &[c, b, a]);
    let inner_file = fx.put("0.txt");
    fx.link(inner, &[&inner_file]);
    for title in ["나", "b", "A"] {
        fx.note(folder, title);
    }
    fx.note(inner, "안쪽");

    let found = fx.contents(folder);
    let names: Vec<_> = found.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["a.txt", "B.txt", "c.txt"]);
    for f in &found.files {
        assert_eq!(&file(&fx.conn, f.id).unwrap(), f);
    }
    let titles: Vec<_> = found.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["A", "b", "나"]);
}

#[test]
fn note_is_saved_only_over_what_was_read() {
    let mut fx = Fixture::new();
    let folder = fx.folder(None, "폴더");
    let id = fx.note(folder, " 제목 ");
    let saved = |title: &str, body: &str| Note {
        id,
        title: title.into(),
        body: body.into(),
    };
    assert_eq!(note(&fx.conn, id).unwrap(), saved("제목", ""));
    // 본문은 적은 그대로 저장한다.
    let body = "  첫 줄\r\n둘째 줄\0\n ";
    set_note(&fx.conn, id, ("제목", ""), (" 새 제목 ", body)).unwrap();
    assert_eq!(note(&fx.connect(), id).unwrap(), saved("새 제목", body));

    for old in [("제목", body), ("새 제목", ""), ("제목", "")] {
        let result = set_note(&fx.conn, id, old, ("덮어쓰기", "덮어쓰기"));
        assert!(
            matches!(result, Err(Error::NoteChanged)),
            "{old:?}: {result:?}"
        );
        assert_eq!(note(&fx.conn, id).unwrap(), saved("새 제목", body));
    }
    set_note(&fx.conn, id, ("새 제목", body), ("새 제목", "")).unwrap();
    assert_eq!(note(&fx.conn, id).unwrap(), saved("새 제목", ""));

    let other = fx.note(folder, "다른 노트");
    assert!(remove_note(&mut fx.conn, id, folder).unwrap());
    assert!(matches!(note(&fx.conn, id), Err(Error::NoteNotFound(_))));
    assert_eq!(fx.notes(folder), [other]);
}

/// 복사해도 노트는 하나라서, 어디에서 고쳐도 모든 폴더에서 바뀐다.
#[test]
fn copied_note_is_one_note_in_two_folders() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.folder(None, "가"), fx.folder(None, "나"));
    let id = fx.note(a, "제목");
    assert_eq!(other_folders(&fx.conn, id, a).unwrap(), 0);
    assert!(copy_note(&mut fx.conn, id, b).unwrap());
    let before = fx.dump();
    // 이미 있으면 그대로 둔다.
    for folder in [a, b] {
        assert!(!copy_note(&mut fx.conn, id, folder).unwrap());
    }
    assert_eq!(fx.dump(), before);
    assert_eq!((fx.count("notes"), fx.count("folder_notes")), (1, 2));

    set_note(&fx.conn, id, ("제목", ""), ("새 제목", "본문")).unwrap();
    assert_eq!(fx.contents(a).notes, fx.contents(b).notes);
    assert_eq!(fx.contents(b).notes[0].title, "새 제목");
    for folder in [a, b] {
        assert_eq!(other_folders(&fx.conn, id, folder).unwrap(), 1);
    }
}

#[test]
fn moved_note_leaves_only_the_folder_it_was_taken_from() {
    let mut fx = Fixture::new();
    let [a, b, c] = ["가", "나", "다"].map(|name| fx.folder(None, name));
    let id = fx.note(a, "제목");
    set_note(&fx.conn, id, ("제목", ""), ("제목", "본문")).unwrap();
    let before = note(&fx.conn, id).unwrap();
    assert!(move_note(&mut fx.conn, id, a, b).unwrap());
    assert_eq!((fx.notes(a), fx.notes(b)), (vec![], vec![id]));
    assert_eq!(note(&fx.conn, id).unwrap(), before);

    // 같은 폴더로 옮기거나, 없는 자리에서 옮기면 아무것도 바뀌지 않는다.
    let rows = fx.dump();
    assert!(!move_note(&mut fx.conn, id, b, b).unwrap());
    for (from, to) in [(a, c), (a, a), (a, b)] {
        let result = move_note(&mut fx.conn, id, from, to);
        assert!(
            matches!(result, Err(Error::NoteNotFound(_))),
            "{from} {to}: {result:?}"
        );
    }
    assert_eq!(fx.dump(), rows);

    // 옮길 폴더에 이미 있으면 원래 폴더에서만 빠진다.
    copy_note(&mut fx.conn, id, c).unwrap();
    assert!(!move_note(&mut fx.conn, id, b, c).unwrap());
    assert_eq!((fx.notes(b), fx.notes(c)), (vec![], vec![id]));
    assert_eq!(note(&fx.conn, id).unwrap(), before);
}

/// 새 자리를 만들다 실패하면 원래 자리에 그대로 있다.
#[test]
fn failed_move_or_copy_changes_nothing() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.folder(None, "가"), fx.folder(None, "나"));
    let id = fx.note(a, "제목");
    let before = fx.dump();
    for event in ["INSERT", "DELETE"] {
        fx.conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER stop AFTER {event} ON main.folder_notes
                 BEGIN SELECT RAISE(ABORT, 'stop'); END;"
            ))
            .unwrap();
        assert!(move_note(&mut fx.conn, id, a, b).is_err(), "{event}");
        if event == "INSERT" {
            assert!(copy_note(&mut fx.conn, id, b).is_err());
            assert!(add_note(&mut fx.conn, b, "새 노트").is_err());
        }
        assert_eq!(fx.dump(), before, "{event}");
        fx.conn.execute_batch("DROP TRIGGER stop").unwrap();
    }
}

#[test]
fn note_is_deleted_only_at_its_last_place() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.folder(None, "가"), fx.folder(None, "나"));
    let id = fx.note(a, "제목");
    copy_note(&mut fx.conn, id, b).unwrap();
    assert!(!remove_note(&mut fx.conn, id, a).unwrap());
    assert_eq!((fx.notes(a), fx.notes(b)), (vec![], vec![id]));
    // 이미 없는 자리에서 또 지워도 다른 자리는 그대로다.
    let result = remove_note(&mut fx.conn, id, a);
    assert!(matches!(result, Err(Error::NoteNotFound(_))), "{result:?}");
    let result = other_folders(&fx.conn, id, a);
    assert!(matches!(result, Err(Error::NoteNotFound(_))), "{result:?}");
    assert_eq!(fx.notes(b), [id]);
    assert!(remove_note(&mut fx.conn, id, b).unwrap());
    assert_eq!((fx.count("notes"), fx.count("folder_notes")), (0, 0));
}

/// 지우는 폴더 밖에도 있는 노트는 남는다. 안쪽의 여러 폴더에만 있는 노트는 하나로 센다.
#[test]
fn removing_a_folder_keeps_notes_that_are_also_elsewhere() {
    let mut fx = Fixture::new();
    let top = fx.folder(None, "위");
    let inner = fx.folder(Some(top), "안");
    let other = fx.folder(None, "옆");
    let [twice, shared, single] = ["가", "나", "다"].map(|title| fx.note(top, title));
    for (id, to) in [(twice, inner), (shared, inner), (shared, other)] {
        copy_note(&mut fx.conn, id, to).unwrap();
    }
    let size = |fx: &Fixture, id| {
        let size = folder_size(&fx.conn, id).unwrap();
        (size.notes, size.notes_elsewhere)
    };
    assert_eq!(size(&fx, top), (2, 1));
    // 상위 폴더도 지우는 폴더의 밖이다.
    assert_eq!(size(&fx, inner), (0, 2));
    assert_eq!(size(&fx, other), (0, 1));

    remove_folder(&mut fx.conn, inner).unwrap();
    assert_eq!(fx.notes(top), [twice, shared, single]);
    remove_folder(&mut fx.conn, top).unwrap();
    assert_eq!(fx.notes(other), [shared]);
    assert_eq!((fx.count("notes"), fx.count("folder_notes")), (1, 1));
    assert_eq!(size(&fx, other), (1, 0));
}

/// 다른 연결이 저장하는 중이면 실패하지 않고 기다렸다가 저장한다.
#[test]
fn writes_wait_for_another_connection() {
    type Write = fn(&mut Connection, i64, &Path) -> file_tidy_core::Result<()>;
    let writes: [(&str, Write); 8] = [
        ("add_folder", |c, id, _| {
            add_folder(c, Some(id), "안").map(drop)
        }),
        ("add_files", |c, id, p| add_files(c, id, &[p.to_path_buf()])),
        ("remove_file", |c, id, _| remove_file(c, id, 1)),
        ("add_note", |c, id, _| add_note(c, id, "노트").map(drop)),
        // 폴더에는 1번 노트가 있다.
        ("copy_note", |c, id, _| copy_note(c, 1, id).map(drop)),
        ("move_note", |c, id, _| move_note(c, 1, id, id).map(drop)),
        ("remove_note", |c, id, _| remove_note(c, 1, id).map(drop)),
        ("remove_folder", |c, id, _| remove_folder(c, id)),
    ];
    for (name, write) in writes {
        let mut fx = Fixture::new();
        let folder = fx.folder(None, "폴더");
        assert_eq!(fx.note(folder, "노트"), 1);
        let path = fx.put("a.txt");
        let mut other = Some(fx.connect());
        let sql = "BEGIN IMMEDIATE; INSERT INTO tags (name, name_key) VALUES ('x', 'x');";
        other.as_ref().unwrap().execute_batch(sql).unwrap();
        // 잠금에 부딪힌 순간에 다른 연결의 저장을 끝낸다.
        fx.conn
            .busy_handler(Some(move |_| {
                other
                    .take()
                    .is_some_and(|c| c.execute_batch("COMMIT").is_ok())
            }))
            .unwrap();
        let result = write(&mut fx.conn, folder, &path);
        assert!(result.is_ok(), "{name}: {result:?}");
        assert_eq!(fx.count("tags"), 1, "{name}");
    }
}
