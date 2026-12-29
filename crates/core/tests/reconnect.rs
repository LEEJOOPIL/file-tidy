use std::{collections::HashSet, path::Path};

use file_tidy_core::{
    Connection, Error,
    annotate::{add_tag, memo, set_label, set_memo, tags},
    db,
    organize::{add_folder, contents},
    platform::FileIds,
    reconnect::{Found, MAX_CANDIDATES, Match, find, link, refuse},
    roots, scan,
    search::search,
    text::search_key,
};
use tempfile::TempDir;

// 임시 폴더의 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn rename(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(from, to).unwrap();
}

struct Fixture {
    // Windows에서는 DB가 열려 있으면 임시 폴더를 지울 수 없어 먼저 닫는다.
    conn: Connection,
    dir: TempDir,
}

impl Fixture {
    /// 등록한 폴더 `a`와 `b`가 있다. 번호는 1과 2다.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = db::open(&dir.path().join("meta.db")).unwrap();
        for name in ["a", "b"] {
            let root = dir.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            roots::add(&mut conn, &root).unwrap();
        }
        Self { conn, dir }
    }

    /// 파일 행만 넣는다. 실제 파일은 없다.
    fn row(&self, root: i64, path: &str, (size, time): (i64, i64), missing: bool) -> i64 {
        let name = path.rsplit('/').next().unwrap();
        self.conn
            .execute(
                "INSERT INTO files
                 (root_id, path, name, name_key, path_key, size, modified_ms, missing)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                (
                    root,
                    path,
                    name,
                    search_key(name),
                    search_key(path),
                    size,
                    time,
                    missing,
                ),
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    /// 태그가 있고 사라진 파일.
    fn lost(&mut self, path: &str, info: (i64, i64)) -> i64 {
        let id = self.row(1, path, info, true);
        add_tag(&mut self.conn, id, "계약").unwrap();
        id
    }

    fn find(&self) -> Found {
        find(&self.conn, &HashSet::new(), 100).unwrap()
    }

    /// 사라진 파일의 경로와, 후보의 경로와 종류.
    fn found(&self) -> Vec<(String, Vec<(String, Match)>)> {
        let lost = self.find().lost.into_iter();
        lost.map(|l| {
            let candidates = l.candidates.into_iter();
            let candidates = candidates.map(|c| (c.file.path, c.kind)).collect();
            (l.file.path, candidates)
        })
        .collect()
    }

    fn row_of(&self, id: i64) -> (String, i64, bool) {
        let sql = "SELECT path, root_id, missing FROM files WHERE id = ?1";
        self.conn
            .query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
    }

    /// 모든 파일과 연결, 답의 값.
    fn dump(&self) -> Vec<String> {
        [
            "files",
            "file_tags",
            "folder_files",
            "not_same",
            "file_labels",
        ]
        .iter()
        .flat_map(|table| {
            let mut stmt = self
                .conn
                .prepare(&format!("SELECT * FROM {table}"))
                .unwrap();
            let columns = stmt.column_count();
            let rows = stmt.query_map([], |r| {
                let values: Vec<_> = (0..columns).map(|i| r.get_ref_unwrap(i)).collect();
                Ok(format!("{table} {values:?}"))
            });
            rows.unwrap().map(|r| r.unwrap()).collect::<Vec<_>>()
        })
        .collect()
    }
}

/// 실제로 옮기고 이름을 바꾼 파일을 훑어 찾는다. 이으면 태그, 메모, 정리용 폴더의 자리가 새
/// 위치의 파일에 있고, 다시 훑어도 그대로다.
#[test]
fn moved_and_renamed_files_keep_everything() {
    let mut f = Fixture::new();
    let dir = f.dir.path().to_path_buf();
    put(&dir.join("a/계약서.txt"), "계약");
    put(&dir.join("a/옛 이름.txt"), "이름이 바뀔 파일");
    scan::rescan(&mut f.conn, FileIds::Off, || false).unwrap();
    let tidy = add_folder(&mut f.conn, None, "업무").unwrap();
    for id in [1, 2] {
        add_tag(&mut f.conn, id, "중요").unwrap();
        set_memo(&f.conn, id, "", "메모").unwrap();
        let sql = "INSERT INTO folder_files VALUES (?1, ?2)";
        f.conn.execute(sql, [tidy, id]).unwrap();
    }
    assert_eq!(f.find(), Found::default());

    rename(&dir.join("a/계약서.txt"), &dir.join("b/2026/계약서.txt"));
    rename(&dir.join("a/옛 이름.txt"), &dir.join("a/새 이름.txt"));
    // 폴더가 비면 드라이브가 빠진 것으로 보므로 하나를 남긴다.
    put(&dir.join("a/남은 파일.md"), "");
    scan::rescan(&mut f.conn, FileIds::Off, || false).unwrap();

    let found = f.find();
    assert_eq!(found.total, 2);
    let kinds: Vec<_> = found.lost.iter().map(|l| l.candidates[0].kind).collect();
    assert_eq!(kinds, [Match::Same, Match::Renamed]);
    // 이름이 바뀐 것은 한꺼번에 잇지 않는다.
    assert_eq!(found.sure.len(), 1);
    let pairs: Vec<_> = found
        .lost
        .iter()
        .map(|l| (l.file.id, l.candidates[0].file.id))
        .collect();
    link(&mut f.conn, &pairs, false).unwrap();

    for _ in 0..2 {
        assert_eq!(f.find(), Found::default());
        let files = contents(&f.conn, tidy).unwrap().files;
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        let expected = [dir.join("a/새 이름.txt"), dir.join("b/2026/계약서.txt")];
        let expected = expected.map(|p| p.components().collect::<std::path::PathBuf>());
        assert_eq!(paths.len(), 2);
        for path in &expected {
            assert!(paths.iter().any(|p| Path::new(p) == path), "{paths:?}");
        }
        for file in &files {
            assert!(!file.missing);
            assert_eq!(tags(&f.conn, file.id).unwrap(), ["중요"]);
            assert_eq!(memo(&f.conn, file.id).unwrap(), "메모");
        }
        scan::rescan(&mut f.conn, FileIds::Off, || false).unwrap();
    }

    // 옛 위치에 다시 생긴 파일은 태그가 없는 파일이다.
    put(&dir.join("a/계약서.txt"), "계약");
    scan::rescan(&mut f.conn, FileIds::Off, || false).unwrap();
    let sql = "SELECT id FROM files WHERE root_id = 1 AND name = '계약서.txt' AND missing = 0";
    let back = f.conn.query_row(sql, [], |r| r.get(0)).unwrap();
    assert!(tags(&f.conn, back).unwrap().is_empty());
}

#[test]
fn candidates_are_told_apart_and_all_listed() {
    let mut f = Fixture::new();
    f.lost("a/x.hwp", (10, 100_000));
    for (path, info) in [
        ("b/이름.hwp", (10, 100_000)),
        ("b/이름.pdf", (10, 100_000)),
        ("b/늦음.hwp", (10, 102_001)),
        ("b/1/x.hwp", (11, 5)),
        ("b/2/x.hwp", (10, 5)),
        ("b/3/X.HWP", (10, 102_000)),
        ("b/y.hwp", (11, 100_000)),
    ] {
        f.row(2, path, info, false);
    }
    // 사라진 파일은 후보가 아니다.
    f.row(2, "b/4/x.hwp", (10, 100_000), true);
    let candidates = [
        ("b/3/X.HWP", Match::Same),
        ("b/이름.hwp", Match::Renamed),
        ("b/2/x.hwp", Match::NameOnly),
        ("b/1/x.hwp", Match::NameOnly),
    ];
    let candidates = candidates.map(|(path, kind)| (path.to_owned(), kind));
    assert_eq!(f.found(), [("a/x.hwp".to_owned(), candidates.to_vec())]);
    assert!(f.find().sure.is_empty());
}

/// 태그, 메모, 자리가 없는 파일은 묻지 않고, 빈 파일은 이름이 다르면 견주지 않는다.
#[test]
fn files_without_items_and_empty_files_are_left_out() {
    let mut f = Fixture::new();
    f.row(1, "a/x.txt", (10, 1), true);
    f.row(2, "b/x.txt", (10, 1), false);
    f.lost("a/빈.txt", (0, 1));
    f.row(2, "b/다른.txt", (0, 1), false);
    assert_eq!(f.find(), Found::default());
    let folder = add_folder(&mut f.conn, None, "폴더").unwrap();
    let sql = "INSERT INTO folder_files VALUES (?1, 1)";
    f.conn.execute(sql, [folder]).unwrap();
    assert_eq!(f.find().total, 1);
}

/// 후보가 서로 하나뿐이고 합칠 것이 없는 짝만 한꺼번에 잇는다.
#[test]
fn only_single_plain_pairs_are_sure() {
    let mut f = Fixture::new();
    let one = f.lost("a/1.txt", (1, 1));
    let new_one = f.row(2, "b/1.txt", (1, 1), false);
    // 후보가 둘.
    f.lost("a/2.txt", (2, 1));
    f.row(2, "b/2.txt", (2, 1), false);
    f.row(2, "b/2/2.txt", (9, 1), false);
    // 새 파일 하나를 둘이 원한다.
    f.lost("a/3.txt", (3, 1));
    f.lost("a/3/3.txt", (3, 1));
    f.row(2, "b/3.txt", (3, 1), false);
    // 합쳐야 한다.
    f.lost("a/4.txt", (4, 1));
    let new = f.row(2, "b/4.txt", (4, 1), false);
    set_memo(&f.conn, new, "", "메모").unwrap();
    // 확실하지 않다.
    f.lost("a/5.txt", (5, 1));
    f.row(2, "b/5.txt", (6, 1), false);
    let found = f.find();
    assert_eq!(found.total, 6);
    assert_eq!(found.sure, [(one, new_one)]);

    // 다 보이지 못하면 확실한 것부터 보이고, 보이지 않는 것은 한꺼번에 잇지 않는다.
    let last = f.lost("a/9.txt", (90, 1));
    let new_last = f.row(2, "b/9.txt", (90, 1), false);
    let shown = |limit| {
        let found = find(&f.conn, &HashSet::new(), limit).unwrap();
        assert_eq!((found.total, found.lost.len()), (7, limit));
        (found.lost.last().unwrap().file.id, found.sure)
    };
    assert_eq!(shown(1), (one, vec![(one, new_one)]));
    assert_eq!(shown(2), (last, vec![(one, new_one), (last, new_last)]));
}

/// 등록을 해제한 폴더의 파일은 제자리에 있을 수 있어 먼저 확인하게 하고, 있으면 묻지 않는다.
#[test]
fn files_of_a_removed_root_are_checked_first() {
    let mut f = Fixture::new();
    let id = f.row(1, "a/x.txt", (1, 1), false);
    add_tag(&mut f.conn, id, "계약").unwrap();
    let new = f.row(2, "b/x.txt", (1, 1), false);
    assert_eq!(f.find(), Found::default());
    roots::remove(&f.conn, 1).unwrap();
    let found = f.find();
    assert_eq!(found.unchecked, [(id, "a/x.txt".to_owned())]);
    assert_eq!(found.sure, [(id, new)]);
    let present = HashSet::from([id]);
    assert_eq!(find(&f.conn, &present, 9).unwrap(), Found::default());
    link(&mut f.conn, &[(id, new)], false).unwrap();
    assert_eq!(f.row_of(id), ("b/x.txt".into(), 2, false));
    assert_eq!(f.row_of(new), ("a/x.txt".into(), 1, true));
}

/// 다른 파일이라고 답한 짝은 다시 묻지 않고, 나중에 생긴 후보는 묻는다.
#[test]
fn refused_pairs_are_not_offered_again() {
    let mut f = Fixture::new();
    let old = f.lost("a/x.txt", (1, 1));
    let new = f.row(2, "b/x.txt", (1, 1), false);
    let before = f.row_of(old);
    refuse(&mut f.conn, old, &[new]).unwrap();
    refuse(&mut f.conn, old, &[new]).unwrap();
    f.conn
        .execute("UPDATE files SET size = 7 WHERE id = ?1", [new])
        .unwrap();
    assert_eq!(f.find(), Found::default());
    assert_eq!(f.row_of(old), before);
    assert_eq!(tags(&f.conn, old).unwrap(), ["계약"]);
    let linked = link(&mut f.conn, &[(old, new)], true);
    assert!(matches!(linked, Err(Error::FileNotFound(id)) if id == old));
    f.row(2, "b/새/x.txt", (1, 1), false);
    let one = vec![("b/새/x.txt".to_owned(), Match::Same)];
    assert_eq!(f.found(), [("a/x.txt".to_owned(), one)]);
}

/// 새 파일을 다른 사라진 파일에 이어도, 그 파일과 다르다고 한 답은 남는다.
#[test]
fn refusals_follow_the_linked_file() {
    let mut f = Fixture::new();
    let (one, two) = (f.lost("a/x.txt", (1, 1)), f.lost("a/2/x.txt", (1, 1)));
    let new = f.row(2, "b/x.txt", (1, 1), false);
    refuse(&mut f.conn, two, &[new]).unwrap();
    link(&mut f.conn, &[(one, new)], false).unwrap();
    assert_eq!(f.row_of(one).0, "b/x.txt");
    assert_eq!(f.find(), Found::default());
}

/// 합치면 태그와 자리는 모두 남고, 두 메모는 적은 그대로 이어 붙는다.
#[test]
fn merging_keeps_everything_from_both() {
    for (old_memo, new_memo, expected) in [
        ("옛\n글", "새 글", "옛\n글\n\n[합친 파일의 메모]\n새 글"),
        ("같음", "같음", "같음"),
        ("", "새 글", "새 글"),
        ("옛 글", "", "옛 글"),
    ] {
        let mut f = Fixture::new();
        let old = f.lost("a/x.txt", (1, 1));
        let new = f.row(2, "b/x.txt", (1, 1), false);
        for name in ["계약", "새 태그"] {
            add_tag(&mut f.conn, new, name).unwrap();
        }
        set_memo(&f.conn, old, "", old_memo).unwrap();
        set_memo(&f.conn, new, "", new_memo).unwrap();
        let folders = ["둘 다", "새 파일만"].map(|n| add_folder(&mut f.conn, None, n).unwrap());
        for (folder, file) in [(folders[0], old), (folders[0], new), (folders[1], new)] {
            let sql = "INSERT INTO folder_files VALUES (?1, ?2)";
            f.conn.execute(sql, [folder, file]).unwrap();
        }
        let before = f.dump();
        assert!(f.find().lost[0].candidates[0].has_items);
        assert!(link(&mut f.conn, &[(old, new)], false).is_err());
        assert_eq!(f.dump(), before);

        link(&mut f.conn, &[(old, new)], true).unwrap();
        assert_eq!(tags(&f.conn, old).unwrap(), ["계약", "새 태그"]);
        assert_eq!(memo(&f.conn, old).unwrap(), expected);
        for folder in folders {
            let files = contents(&f.conn, folder).unwrap().files;
            assert_eq!(files.len(), 1);
            assert_eq!((files[0].id, files[0].path.as_str()), (old, "b/x.txt"));
        }
        assert!(tags(&f.conn, new).unwrap().is_empty());
        assert_eq!(memo(&f.conn, new).unwrap(), "");
    }
}

/// 앱에서 붙인 이름만 있어도 이을 수 있고, 둘 다 있으면 새 파일의 이름은 메모에 남는다.
#[test]
fn labels_follow_the_file_and_are_not_lost_by_merging() {
    for (old_label, new_label, label, expected) in [
        ("옛 이름", "", "옛 이름", ""),
        ("", "새 이름", "새 이름", "메모"),
        ("같음", "같음", "같음", ""),
        (
            "옛 이름",
            "새 이름",
            "옛 이름",
            "[합친 파일에 붙인 이름]\n새 이름",
        ),
    ] {
        let mut f = Fixture::new();
        let old = f.row(1, "a/x.txt", (1, 1), true);
        let new = f.row(2, "b/x.txt", (1, 1), false);
        set_label(&mut f.conn, old, old_label).unwrap();
        set_label(&mut f.conn, new, new_label).unwrap();
        if old_label.is_empty() {
            set_memo(&f.conn, old, "", "메모").unwrap();
        }
        let merges = f.find().lost[0].candidates[0].has_items;
        assert_eq!(merges, !new_label.is_empty());
        link(&mut f.conn, &[(old, new)], merges).unwrap();
        let found = search(&f.conn, "", &[], 9).unwrap().files;
        assert_eq!(found[0].label.as_deref(), Some(label));
        assert_eq!((found[0].id, found[1].label.as_ref()), (old, None));
        assert_eq!(memo(&f.conn, old).unwrap(), expected);
    }
}

/// 짝 가운데 하나라도 더는 후보가 아니면 아무것도 바꾸지 않는다. 찾기도 아무것도 바꾸지 않는다.
#[test]
fn one_outdated_pair_links_nothing() {
    let mut f = Fixture::new();
    let (one, two) = (f.lost("a/1.txt", (1, 1)), f.lost("a/2.txt", (2, 1)));
    let new_one = f.row(2, "b/1.txt", (1, 1), false);
    let new_two = f.row(2, "b/2.txt", (2, 1), false);
    let before = f.dump();
    f.find();
    // 다른 파일, 없는 번호, 자기 자신, 거꾸로 된 짝, 같은 새 파일을 두 번.
    for bad in [
        (two, new_one),
        (two, 99),
        (99, new_two),
        (two, two),
        (new_two, two),
    ] {
        let linked = link(&mut f.conn, &[(one, new_one), bad], true);
        assert!(matches!(linked, Err(Error::FileNotFound(_))), "{bad:?}");
        assert_eq!(f.dump(), before);
    }
    assert!(refuse(&mut f.conn, one, &[new_one, 99]).is_err());
    assert_eq!(f.dump(), before);
    link(&mut f.conn, &[(one, new_one), (two, new_two)], false).unwrap();
    assert_eq!(f.row_of(two).0, "b/2.txt");
}

/// 위치와 함께 크기, 시각, 드라이브와 파일 번호까지 정확히 맞바꾼다.
#[test]
fn rows_swap_every_place_value() {
    let mut f = Fixture::new();
    let old = f.lost("a/x.txt", (10, 1_000));
    let new = f.row(2, "b/Y.txt", (10, 2_000), false);
    f.conn
        .execute(
            "UPDATE files SET volume_serial = 7, file_id = x'0102' WHERE id = ?1",
            [new],
        )
        .unwrap();
    let values = |f: &Fixture, id: i64| -> String {
        let sql = "SELECT concat_ws('|', root_id, path, name, name_key, path_key, size,
                   modified_ms, volume_serial, hex(file_id)) FROM files WHERE id = ?1";
        f.conn.query_row(sql, [id], |r| r.get(0)).unwrap()
    };
    let before = (values(&f, old), values(&f, new));
    link(&mut f.conn, &[(old, new)], false).unwrap();
    assert_eq!((values(&f, new), values(&f, old)), before);
    assert_eq!((f.row_of(old).2, f.row_of(new).2), (false, true));
}

/// 이름이 같은 파일이 아주 많아도 정해진 수만 돌려주고 오래 걸리지 않는다.
#[test]
fn many_same_names_are_limited() {
    let f = Fixture::new();
    f.conn.execute_batch("BEGIN").unwrap();
    for i in 0..300 {
        let id = f.row(1, &format!("a/{i}/x.txt"), (i, 1), true);
        set_memo(&f.conn, id, "", "메모").unwrap();
    }
    for i in 0..20_000 {
        f.row(2, &format!("b/{i}/{}.txt", i % 1000), (i, 1), false);
        if i < 2_000 {
            f.row(2, &format!("b/{i}/x.txt"), (i, 1), false);
        }
    }
    f.conn.execute_batch("COMMIT").unwrap();
    let start = std::time::Instant::now();
    let found = find(&f.conn, &HashSet::new(), 100).unwrap();
    let took = start.elapsed();
    println!("{took:?}");
    assert_eq!((found.total, found.lost.len()), (300, 100));
    assert!(
        found
            .lost
            .iter()
            .all(|l| l.candidates.len() == MAX_CANDIDATES)
    );
    assert!(took.as_secs() < 5, "{took:?}");
}
