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

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

/// `path`를 등록하면 이미 등록된 `root`와 겹친다고 거부하는지 본다.
fn assert_overlaps(fx: &mut Fixture, path: &Path, root: &Path) {
    let before = fx.active_ids();
    let result = fx.add(path);
    assert!(
        matches!(&result, Err(Error::Overlaps(p)) if Path::new(p) == root),
        "{path:?}: {result:?}"
    );
    assert_eq!(fx.active_ids(), before);
}

#[test]
fn links_to_an_active_root_are_refused() {
    let mut fx = Fixture::new();
    let (parent, root, child) = (fx.folder("a"), fx.folder("a/b"), fx.folder("a/b/c"));
    let links = fx.folder("links");
    let link = |name: &str, target: &Path| {
        let link = links.join(name);
        link_dir(target, &link);
        link
    };
    let to_same = link("same", &root);
    let to_parent = link("parent", &parent);
    let to_child = link("child", &child);
    let id = fx.add(&root).unwrap();
    for path in [&to_same, &to_parent, &to_child] {
        assert_overlaps(&mut fx, path, &root);
    }

    // 링크로 등록한 폴더도 실제 경로와 겹친다.
    roots::remove(&fx.conn, id).unwrap();
    let other = fx.folder("other");
    let to_other = link("other", &other);
    fx.add(&to_other).unwrap();
    assert_overlaps(&mut fx, &other, &to_other);
}

#[test]
fn removed_root_comes_back_through_a_link() {
    let mut fx = Fixture::new();
    let root = fx.folder("a");
    let link = fx.dir.path().join("link");
    link_dir(&root, &link);
    let file = root.join("x.txt");
    let id = fx.add(&root).unwrap();
    fx.insert_tagged_file(id, &file);
    let before = fx.tagged_files();
    roots::remove(&fx.conn, id).unwrap();

    assert_eq!(fx.add(&link).unwrap(), id);
    let listed = roots::list(&fx.conn).unwrap();
    assert_eq!(listed.len(), 1);
    // 저장한 경로는 처음 등록한 철자 그대로다.
    assert_eq!(listed[0].path, root.to_str().unwrap());
    assert_eq!(fx.tagged_files(), before);
    assert_eq!(fx.root_of(&file), id);
}

/// 글자로는 뺀 폴더의 안쪽이고 실제로는 바깥쪽이다. 둘을 섞어 같다고 하면 안 된다.
#[test]
fn link_inside_a_removed_root_to_its_parent_is_another_root() {
    let mut fx = Fixture::new();
    let (parent, root) = (fx.folder("a"), fx.folder("a/b"));
    let link = root.join("up");
    link_dir(&parent, &link);
    let file = root.join("x.txt");
    let id = fx.add(&root).unwrap();
    fx.insert_tagged_file(id, &file);
    roots::remove(&fx.conn, id).unwrap();

    let new_id = fx.add(&link).unwrap();
    assert_ne!(new_id, id);
    assert_eq!(fx.active_ids(), [new_id]);
    assert_eq!(fx.root_of(&file), id);
}

/// 실제 경로로만 일부 겹치면 파일 행의 경로가 새 폴더의 철자와 다르므로 옮기지 않는다.
#[test]
fn files_do_not_move_to_a_root_that_overlaps_only_by_real_path() {
    let mut fx = Fixture::new();
    let (parent, root, child) = (fx.folder("a"), fx.folder("a/b"), fx.folder("a/b/c"));
    let file = child.join("x.txt");
    let id = fx.add(&root).unwrap();
    fx.insert_tagged_file(id, &file);
    let before = fx.tagged_files();
    roots::remove(&fx.conn, id).unwrap();

    for (name, target) in [("parent", &parent), ("child", &child)] {
        let link = fx.dir.path().join(name);
        link_dir(target, &link);
        let new_id = fx.add(&link).unwrap();
        assert_ne!(new_id, id);
        assert_eq!(fx.root_of(&file), id);
        assert_eq!(fx.tagged_files(), before);
        roots::remove(&fx.conn, new_id).unwrap();
    }
}

/// 다른 철자로 다시 켠 폴더는 저장된 철자를 쓴다. 그 철자가 아닌 파일 행은 받지 않는다.
#[test]
fn root_that_comes_back_takes_only_files_under_its_stored_path() {
    let mut fx = Fixture::new();
    let (root, child) = (fx.folder("a"), fx.folder("a/b"));
    let link = fx.dir.path().join("link");
    link_dir(&root, &link);
    let id = fx.add(&link).unwrap();
    roots::remove(&fx.conn, id).unwrap();
    let file = child.join("x.txt");
    let child_id = fx.add(&child).unwrap();
    fx.insert_tagged_file(child_id, &file);
    roots::remove(&fx.conn, child_id).unwrap();

    assert_eq!(fx.add(&root).unwrap(), id);
    assert_eq!(fx.root_of(&file), child_id);
}

/// 뺀 `a/link`를 다시 켜면 등록된 `a`와 겹친다. 이때는 `x`를 새 폴더로 등록한다.
/// 등록된 폴더의 id가 뺀 폴더보다 크든 작든 결과가 같아야 한다.
#[test]
fn removed_link_inside_an_active_root_does_not_come_back() {
    for parent_first in [false, true] {
        let mut fx = Fixture::new();
        let (parent, target) = (fx.folder("a"), fx.folder("x"));
        let link = parent.join("link");
        link_dir(&target, &link);
        let file = link.join("f.txt");
        if parent_first {
            let id = fx.add(&parent).unwrap();
            roots::remove(&fx.conn, id).unwrap();
        }
        let link_id = fx.add(&link).unwrap();
        fx.insert_tagged_file(link_id, &file);
        let before = fx.tagged_files();
        roots::remove(&fx.conn, link_id).unwrap();
        let parent_id = fx.add(&parent).unwrap();
        assert_eq!(parent_id < link_id, parent_first);
        assert_eq!(fx.root_of(&file), parent_id);

        let id = fx.add(&target).unwrap();
        assert!(id != link_id && id != parent_id, "{parent_first}: {id}");
        let active: Vec<_> = roots::list(&fx.conn)
            .unwrap()
            .into_iter()
            .map(|r| (r.id, PathBuf::from(r.path)))
            .collect();
        assert_eq!(active, [(parent_id, parent), (id, target)]);
        assert_eq!(fx.root_of(&file), parent_id);
        assert_eq!(fx.tagged_files(), before);
    }
}

/// 다시 켤 수 없는 행은 건너뛰고, 같은 폴더를 가리키는 다음 행을 켠다.
#[test]
fn first_removed_root_that_can_come_back_is_used() {
    let mut fx = Fixture::new();
    let (parent, target) = (fx.folder("a"), fx.folder("x"));
    let (inner, outer) = (parent.join("link"), fx.dir.path().join("link"));
    link_dir(&target, &inner);
    link_dir(&target, &outer);
    let blocked = fx.add(&inner).unwrap();
    roots::remove(&fx.conn, blocked).unwrap();
    // `add`는 같은 폴더의 행을 또 만들지 않으므로 SQL로 넣는다.
    fx.conn
        .execute(
            "INSERT INTO roots (path, active) VALUES (?1, 0)",
            [outer.to_str().unwrap()],
        )
        .unwrap();
    let outer_id = fx.conn.last_insert_rowid();
    let parent_id = fx.add(&parent).unwrap();

    assert_eq!(fx.add(&target).unwrap(), outer_id);
    assert_eq!(fx.active_ids(), [outer_id, parent_id]);
}

#[cfg(windows)]
mod windows {
    use std::{
        path::{Component, Prefix},
        process::{Command, Output},
    };

    use super::*;

    fn run(program: &str, args: &[&str]) -> Output {
        Command::new(program).args(args).output().unwrap()
    }

    #[test]
    fn junction_to_an_active_root_is_refused() {
        let mut fx = Fixture::new();
        let root = fx.folder("a");
        let link = fx.dir.path().join("junction");
        let (link_text, root_text) = (link.to_str().unwrap(), root.to_str().unwrap());
        let output = run("cmd", &["/C", "mklink", "/J", link_text, root_text]);
        assert!(output.status.success(), "{output:?}");

        let id = fx.add(&root).unwrap();
        assert_overlaps(&mut fx, &link, &root);
        roots::remove(&fx.conn, id).unwrap();
        assert_eq!(fx.add(&link).unwrap(), id);
    }

    #[test]
    fn verbatim_spelling_of_an_active_root_is_refused() {
        let mut fx = Fixture::new();
        let (root, child) = (fx.folder("a"), fx.folder("a/b"));
        let verbatim = |path: &Path| {
            // `\\?\` 경로에서는 `/`가 구분자가 아니다.
            let text = path.to_str().unwrap().replace('/', r"\");
            PathBuf::from(format!(r"\\?\{text}"))
        };
        let id = fx.add(&root).unwrap();
        assert_overlaps(&mut fx, &verbatim(&root), &root);
        assert_overlaps(&mut fx, &verbatim(&child), &root);
        roots::remove(&fx.conn, id).unwrap();

        assert_eq!(fx.add(&verbatim(&root)).unwrap(), id);
        assert_overlaps(&mut fx, &child, &root);
    }

    /// 이 테스트가 연결한 드라이브 문자. 끝나면 이것만 푼다.
    struct Drive {
        letter: String,
        release: fn(&str) -> Output,
    }

    impl Drive {
        /// 비어 있는 문자를 Z부터 찾아 연결한다. 이미 쓰는 문자에는 연결이 실패한다.
        fn map(map: impl Fn(&str) -> Output, release: fn(&str) -> Output) -> Self {
            let mut failures = Vec::new();
            for letter in ('D'..='Z').rev() {
                let letter = format!("{letter}:");
                if Path::new(&format!(r"{letter}\")).exists() {
                    continue;
                }
                let output = map(&letter);
                if output.status.success() {
                    return Self { letter, release };
                }
                failures.push(output);
            }
            panic!("연결할 수 있는 드라이브 문자가 없다: {failures:?}");
        }

        fn root(&self) -> PathBuf {
            PathBuf::from(format!(r"{}\", self.letter))
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            let output = (self.release)(&self.letter);
            assert!(
                output.status.success() || std::thread::panicking(),
                "{output:?}"
            );
        }
    }

    // 드라이브 문자를 두고 다투지 않도록 테스트 하나에서 차례로 확인한다.
    #[test]
    fn mapped_drives_to_an_active_root_are_refused() {
        let mut fx = Fixture::new();
        let (root, child) = (fx.folder("a"), fx.folder("a/b"));
        let root_text = root.to_str().unwrap();
        let id = fx.add(&root).unwrap();
        {
            let drive = Drive::map(
                |letter| run("subst", &[letter, root_text]),
                |letter| run("subst", &[letter, "/D"]),
            );
            assert_overlaps(&mut fx, &drive.root(), &root);
            assert_overlaps(&mut fx, &drive.root().join("b"), &root);
            roots::remove(&fx.conn, id).unwrap();
            assert_eq!(fx.add(&drive.root()).unwrap(), id);
            roots::remove(&fx.conn, id).unwrap();
        }

        let share = |path: &Path| {
            let real = std::fs::canonicalize(path).unwrap();
            let Some(Component::Prefix(prefix)) = real.components().next() else {
                panic!("{real:?}");
            };
            let Prefix::VerbatimDisk(disk) = prefix.kind() else {
                panic!("{real:?}");
            };
            let rest = real.strip_prefix(prefix.as_os_str()).unwrap();
            let rest = rest.to_str().unwrap().trim_start_matches('\\');
            PathBuf::from(format!(r"\\localhost\{}$\{rest}", char::from(disk)))
        };
        let (share_root, share_child) = (share(&root), share(&child));
        let share_text = share_root.to_str().unwrap();
        let share_id = fx.add(&share_root).unwrap();
        let drive = Drive::map(
            |letter| run("net", &["use", letter, share_text, "/persistent:no"]),
            |letter| run("net", &["use", letter, "/delete", "/y"]),
        );
        assert_overlaps(&mut fx, &drive.root(), &share_root);
        assert_overlaps(&mut fx, &drive.root().join("b"), &share_root);
        roots::remove(&fx.conn, share_id).unwrap();
        assert_eq!(fx.add(&drive.root()).unwrap(), share_id);
        assert_overlaps(&mut fx, &share_child, &share_root);
    }
}

#[test]
fn removing_unknown_root_is_an_error() {
    let fx = Fixture::new();
    assert!(matches!(
        roots::remove(&fx.conn, 7),
        Err(Error::RootNotFound(7))
    ));
}
