use std::path::{MAIN_SEPARATOR_STR, Path};

use file_tidy_core::{
    Connection, Error,
    browse::{Inside, Listing, list},
    db, roots,
    text::search_key,
};
use tempfile::TempDir;

struct Fixture {
    // Windows에서는 DB가 열려 있으면 임시 폴더를 지울 수 없어 먼저 닫는다.
    conn: Connection,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("meta.db")).unwrap();
        Self { conn, dir }
    }

    fn root(&mut self, name: &str) -> i64 {
        let root = self.dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        roots::add(&mut self.conn, &root).unwrap()
    }

    /// 파일 행만 넣는다. 실제 파일은 없어도 된다.
    fn file(&self, root: i64, path: &str) -> i64 {
        let folder = roots::list(&self.conn).unwrap();
        let folder = &folder.iter().find(|r| r.id == root).unwrap().path;
        let path = path.replace('/', MAIN_SEPARATOR_STR);
        let path = Path::new(folder).join(path);
        let name = path.file_name().unwrap().to_str().unwrap();
        let text = path.to_str().unwrap();
        self.conn
            .execute(
                "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, 1)",
                (root, text, name, search_key(name), search_key(text)),
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }
}

fn names(listing: &Listing) -> (Vec<&str>, Vec<&str>) {
    let folders = listing.folders.iter().map(|f| f.name.as_str());
    let files = listing.files.iter().map(|f| f.name.as_str());
    (folders.collect(), files.collect())
}

/// 바로 든 것만 이름 순서로 보이고, 하위 폴더로 한 단계씩 들어간다.
#[test]
fn folders_open_one_level_at_a_time() {
    let mut f = Fixture::new();
    let root = f.root("문서");
    for path in ["나.txt", "B/2.txt", "a/깊은/1.txt", "a/0.txt", "가.txt"] {
        f.file(root, path);
    }
    let top = list(&f.conn, root, None).unwrap();
    assert_eq!(names(&top), (vec!["a", "B"], vec!["가.txt", "나.txt"]));

    let a = Inside {
        file: top.folders[0].file,
        depth: 1,
    };
    let inner = list(&f.conn, root, Some(a)).unwrap();
    assert_eq!(names(&inner), (vec!["깊은"], vec!["0.txt"]));

    let file = inner.folders[0].file;
    let deep = list(&f.conn, root, Some(Inside { file, depth: 2 })).unwrap();
    assert_eq!(names(&deep), (vec![], vec!["1.txt"]));
    // 안쪽 폴더의 파일로 상위 폴더도 가리킬 수 있다.
    let up = list(&f.conn, root, Some(Inside { file, depth: 1 })).unwrap();
    assert_eq!(names(&up), names(&inner));
}

/// 이름의 앞부분만 같은 폴더의 파일이 섞이지 않는다.
#[test]
fn similar_names_are_separate() {
    let mut f = Fixture::new();
    let root = f.root("r");
    let one = f.file(root, "사진/1.png");
    f.file(root, "사진 2/2.png");
    let top = list(&f.conn, root, None).unwrap();
    assert_eq!(names(&top).0, ["사진", "사진 2"]);
    let inside = Inside {
        file: one,
        depth: 1,
    };
    let photos = list(&f.conn, root, Some(inside)).unwrap();
    assert_eq!(names(&photos), (vec![], vec!["1.png"]));
}

/// 마지막으로 훑을 때 없던 파일은 보이지 않고, 그런 파일만 든 폴더도 보이지 않는다.
#[test]
fn missing_files_are_left_out() {
    let mut f = Fixture::new();
    let root = f.root("r");
    let gone = f.file(root, "옛것/1.txt");
    f.file(root, "2.txt");
    f.conn
        .execute("UPDATE files SET missing = 1 WHERE id = ?1", [gone])
        .unwrap();
    let top = list(&f.conn, root, None).unwrap();
    assert_eq!(names(&top), (vec![], vec!["2.txt"]));
    // 보고 있던 폴더가 비어도 그 폴더는 열린다.
    let inside = Inside {
        file: gone,
        depth: 1,
    };
    let old = list(&f.conn, root, Some(inside)).unwrap();
    assert_eq!(names(&old), (vec![], vec![]));
}

/// 등록하지 않은 폴더, 다른 폴더의 파일, 없는 단계로는 아무것도 볼 수 없다.
#[test]
fn only_registered_folders_are_listed() {
    let mut f = Fixture::new();
    let (root, other) = (f.root("r"), f.root("s"));
    let file = f.file(root, "a/1.txt");
    let foreign = f.file(other, "b/2.txt");
    for (file, depth) in [(foreign, 1), (999, 1), (file, 2), (file, usize::MAX)] {
        let found = list(&f.conn, root, Some(Inside { file, depth }));
        assert!(matches!(found, Err(Error::FileNotFound(id)) if id == file));
    }
    assert!(matches!(
        list(&f.conn, 999, None),
        Err(Error::RootNotFound(999))
    ));
    roots::remove(&f.conn, root).unwrap();
    for inside in [None, Some(Inside { file, depth: 1 })] {
        let found = list(&f.conn, root, inside);
        assert!(matches!(found, Err(Error::RootNotFound(id)) if id == root));
    }
}

/// 파일이 많아도 폴더를 여는 데 오래 걸리지 않는다. 느린 PC를 생각해 넉넉히 잡는다.
#[test]
fn many_files_open_quickly() {
    let mut f = Fixture::new();
    let root = f.root("r");
    f.conn.execute_batch("BEGIN").unwrap();
    for i in 0..20_000 {
        f.file(root, &format!("폴더 {}/안/{i}.txt", i % 50));
    }
    f.conn.execute_batch("COMMIT").unwrap();
    let start = std::time::Instant::now();
    let top = list(&f.conn, root, None).unwrap();
    let took = start.elapsed();
    assert_eq!(top.folders.len(), 50);
    println!("20,000개: {took:?}");
    assert!(took.as_secs() < 5, "{took:?}");
}
