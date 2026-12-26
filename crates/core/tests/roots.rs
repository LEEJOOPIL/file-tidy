use std::path::{Path, PathBuf};

use file_tidy_core::{Error, db, roots};
use rusqlite::Connection;
use tempfile::TempDir;

/// 임시 폴더와 그 안의 DB. 등록할 폴더는 `folder`로 만든다.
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

    fn folder(&self, relative: &str) -> PathBuf {
        let path = self.dir.path().join(relative);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn add(&mut self, path: &Path) -> file_tidy_core::Result<i64> {
        roots::add(&mut self.conn, path)
    }

    fn active_ids(&self) -> Vec<i64> {
        roots::list(&self.conn)
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect()
    }

    /// 태그와 메모가 달린 파일 행을 SQL로 넣는다. 실제 파일은 만들지 않는다.
    fn insert_tagged_file(&self, root_id: i64, path: &Path) {
        let path = path.to_str().unwrap();
        self.conn
            .execute(
                "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms, memo)
                 VALUES (?1, ?2, 'n', 'n', ?2, 1, 1, '메모 ' || ?2)",
                (root_id, path),
            )
            .unwrap();
        self.conn
            .execute(
                "INSERT INTO tags (name, name_key) VALUES ('태그 ' || ?1, ?1)",
                [path],
            )
            .unwrap();
        self.conn
            .execute(
                "INSERT INTO file_tags (file_id, tag_id)
                 SELECT f.id, t.id FROM files f, tags t WHERE f.path = ?1 AND t.name_key = ?1",
                [path],
            )
            .unwrap();
    }

    /// 태그까지 이어진 모든 파일 행: (파일 id, 경로, 메모, 태그)
    fn tagged_files(&self) -> Vec<(i64, String, String, String)> {
        self.conn
            .prepare(
                "SELECT f.id, f.path, f.memo, t.name FROM files f
                 JOIN file_tags ft ON ft.file_id = f.id JOIN tags t ON t.id = ft.tag_id
                 ORDER BY f.id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn root_of(&self, path: &Path) -> i64 {
        self.conn
            .query_row(
                "SELECT root_id FROM files WHERE path = ?1",
                [path.to_str().unwrap()],
                |r| r.get(0),
            )
            .unwrap()
    }
}

#[test]
fn add_lists_original_path() {
    let mut fx = Fixture::new();
    assert!(fx.active_ids().is_empty());
    // NFD 이름과 대문자도 바꾸지 않고 저장한다.
    let path = fx.folder("Docs \u{1112}\u{1161}\u{11ab}");
    let id = fx.add(&path).unwrap();
    let listed = roots::list(&fx.conn).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id, listed[0].path.as_str()),
        (id, path.to_str().unwrap())
    );
}

#[test]
fn add_refuses_what_is_not_an_absolute_existing_folder() {
    let mut fx = Fixture::new();
    let dir = fx.folder("a");
    let file = fx.dir.path().join("meta.db");

    let err = fx.add(Path::new("a")).unwrap_err();
    assert!(matches!(err, Error::NotAbsolute), "{err:?}");
    let err = fx.add(Path::new("")).unwrap_err();
    assert!(matches!(err, Error::NotAbsolute), "{err:?}");
    let err = fx.add(&dir.join("..").join("a")).unwrap_err();
    assert!(matches!(err, Error::NotAbsolute), "{err:?}");
    let err = fx.add(&dir.join("missing")).unwrap_err();
    assert!(matches!(err, Error::Io(_)), "{err:?}");
    let err = fx.add(&file).unwrap_err();
    assert!(matches!(err, Error::NotADirectory), "{err:?}");
    assert!(fx.active_ids().is_empty());
}

#[cfg(unix)]
#[test]
fn add_refuses_non_unicode_path() {
    use std::os::unix::ffi::OsStrExt;
    let mut fx = Fixture::new();
    let path = fx.dir.path().join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    let err = fx.add(&path).unwrap_err();
    assert!(matches!(err, Error::NonUnicodePath), "{err:?}");
}

#[test]
fn overlapping_active_root_is_refused() {
    let mut fx = Fixture::new();
    let (parent, root, child) = (fx.folder("a"), fx.folder("a/b"), fx.folder("a/b/c"));
    let sibling = fx.folder("a/bc");
    let id = fx.add(&root).unwrap();

    // 끝에 구분자가 붙어도 같은 폴더다.
    for path in [&root, &root.join(""), &parent, &child] {
        let err = fx.add(path).unwrap_err();
        assert!(
            matches!(&err, Error::Overlaps(p) if Path::new(p) == root),
            "{path:?}: {err:?}"
        );
    }
    assert_eq!(fx.active_ids(), [id]);

    // 이름 앞부분만 같은 폴더는 겹치지 않는다.
    let sibling_id = fx.add(&sibling).unwrap();
    assert_eq!(fx.active_ids(), [id, sibling_id]);
}

#[test]
fn within_compares_components_and_case_by_platform_rule() {
    let within = |p: &str, f: &str, ci| roots::is_within(Path::new(p), Path::new(f), ci);
    assert!(within("/a/b", "/a/b", false));
    assert!(within("/a/b/c", "/a/b", false));
    assert!(!within("/a", "/a/b", false));
    assert!(!within("/a/bc", "/a/b", false));
    assert!(!within("/A/B", "/a/b", false));
    // Windows 규칙
    assert!(within("/A/É/c", "/a/é", true));
    assert!(!within("/A/BC", "/a/b", true));
}

#[test]
fn removed_root_comes_back_with_tags_and_memo() {
    let mut fx = Fixture::new();
    let root = fx.folder("a");
    let id = fx.add(&root).unwrap();
    fx.insert_tagged_file(id, &root.join("x.txt"));
    let before = fx.tagged_files();
    assert_eq!(before.len(), 1);

    roots::remove(&fx.conn, id).unwrap();
    assert!(fx.active_ids().is_empty());
    assert_eq!(fx.tagged_files(), before);

    assert_eq!(fx.add(&root).unwrap(), id);
    assert_eq!(fx.active_ids(), [id]);
    assert_eq!(fx.tagged_files(), before);
    assert_eq!(fx.root_of(&root.join("x.txt")), id);
}

/// 뺀 하위 폴더의 파일은 새로 등록한 상위 폴더로 옮겨 가고, 반대로도 돌아온다.
#[test]
fn new_parent_takes_over_files_of_inactive_child() {
    let mut fx = Fixture::new();
    let (parent, child) = (fx.folder("a"), fx.folder("a/b"));
    let file = child.join("x.txt");
    let child_id = fx.add(&child).unwrap();
    fx.insert_tagged_file(child_id, &file);
    let before = fx.tagged_files();
    roots::remove(&fx.conn, child_id).unwrap();

    let parent_id = fx.add(&parent).unwrap();
    assert_eq!(fx.root_of(&file), parent_id);
    assert_eq!(fx.tagged_files(), before);
    assert_eq!(fx.active_ids(), [parent_id]);
    // 비활성 하위 폴더는 활성 상위 폴더와 겹치므로 되살릴 수 없다.
    assert!(matches!(fx.add(&child), Err(Error::Overlaps(_))));

    roots::remove(&fx.conn, parent_id).unwrap();
    assert_eq!(fx.add(&child).unwrap(), child_id);
    assert_eq!(fx.root_of(&file), child_id);
    assert_eq!(fx.tagged_files(), before);
}

#[test]
fn new_child_takes_only_its_files_from_inactive_parent() {
    let mut fx = Fixture::new();
    let (parent, child) = (fx.folder("a"), fx.folder("a/b"));
    let (inside, outside) = (child.join("x.txt"), parent.join("bc.txt"));
    let parent_id = fx.add(&parent).unwrap();
    fx.insert_tagged_file(parent_id, &inside);
    fx.insert_tagged_file(parent_id, &outside);
    let before = fx.tagged_files();
    roots::remove(&fx.conn, parent_id).unwrap();

    let child_id = fx.add(&child).unwrap();
    assert_eq!(fx.root_of(&inside), child_id);
    assert_eq!(fx.root_of(&outside), parent_id);
    assert_eq!(fx.tagged_files(), before);
}

#[test]
fn removing_unknown_root_is_an_error() {
    let fx = Fixture::new();
    assert!(matches!(
        roots::remove(&fx.conn, 7),
        Err(Error::RootNotFound(7))
    ));
}
