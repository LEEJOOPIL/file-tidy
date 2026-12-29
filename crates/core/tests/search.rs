use file_tidy_core::{
    Error,
    annotate::{add_tag, remove_tag, set_memo},
    db, roots,
    search::{FileRow, Found, file, search},
    text::search_key,
};
use rusqlite::{
    Connection, TransactionBehavior,
    hooks::{AuthAction, AuthContext, Authorization},
};
use tempfile::TempDir;
use unicode_normalization::UnicodeNormalization;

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
        let conn = db::open(&dir.path().join("meta.db")).unwrap();
        let mut fixture = Self {
            conn,
            dir,
            root_id: 0,
        };
        fixture.root_id = fixture.add_root("r");
        fixture
    }

    fn add_root(&mut self, name: &str) -> i64 {
        let root = self.dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        roots::add(&mut self.conn, &root).unwrap()
    }

    /// 같은 DB를 여는 다른 연결. `Fixture`보다 뒤에 선언하므로 먼저 닫힌다.
    fn connect(&self) -> Connection {
        db::open(&self.dir.path().join("meta.db")).unwrap()
    }

    /// 파일 행만 넣는다. 실제 파일은 만들지 않는다. 임시 폴더의 이름이 검색에
    /// 걸리지 않도록 경로는 등록된 폴더와 관계없이 적은 그대로 쓴다.
    fn file(&self, path: &str) -> i64 {
        self.file_in(self.root_id, path)
    }

    fn file_in(&self, root_id: i64, path: &str) -> i64 {
        let name = name_of(path);
        self.conn
            .execute(
                "INSERT INTO files (root_id, path, name, name_key, path_key, size, modified_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, 10, -20)",
                (root_id, path, name, search_key(name), search_key(path)),
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    fn tagged(&mut self, path: &str, tags: &[&str]) -> i64 {
        let id = self.file(path);
        for tag in tags {
            add_tag(&mut self.conn, id, tag).unwrap();
        }
        id
    }

    fn noted(&self, path: &str, memo: &str) -> i64 {
        let id = self.file(path);
        set_memo(&self.conn, id, "", memo).unwrap();
        id
    }

    fn mark_missing(&self, id: i64) {
        self.conn
            .execute("UPDATE files SET missing = 1 WHERE id = ?1", [id])
            .unwrap();
    }

    fn search(&self, query: &str, tags: &[&str], limit: usize) -> Found {
        let tags: Vec<String> = tags.iter().map(|&t| t.to_owned()).collect();
        search(&self.conn, query, &tags, limit).unwrap()
    }

    /// 찾은 파일을 모두, 나온 순서대로 이름만 돌려준다.
    fn names(&self, query: &str, tags: &[&str]) -> Vec<String> {
        let found = self.search(query, tags, 100);
        assert_eq!(found.total, found.files.len());
        found.files.into_iter().map(|f| f.name).collect()
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

/// 경로와 이름을 바꾼다. 검색 키도 함께 고친다.
fn rename(conn: &Connection, id: i64, path: &str) {
    let name = name_of(path);
    conn.execute(
        "UPDATE files SET path = ?2, name = ?3, name_key = ?4, path_key = ?5 WHERE id = ?1",
        (id, path, name, search_key(name), search_key(path)),
    )
    .unwrap();
}

const NOTHING: [&str; 0] = [];

#[test]
fn one_letter_matches() {
    let mut fx = Fixture::new();
    fx.file("/자료/1 가나.txt");
    fx.tagged("/자료/2.txt", &["나가기"]);
    fx.noted("/자료/3.txt", "다음 주에 가기");
    fx.file("/자료/하마.txt");
    assert_eq!(fx.names("가", &[]), ["1 가나.txt", "2.txt", "3.txt"]);
    assert_eq!(fx.names("마", &[]), ["하마.txt"]);
}

#[test]
fn word_inside_a_longer_word_matches() {
    let fx = Fixture::new();
    fx.file("/자료/보고서최종본.hwp");
    fx.file("/옛보고서최종본모음/사진.jpg");
    fx.file("/자료/회의록.hwp");
    for query in ["보고서", "최종본", "고서최"] {
        let expected = ["보고서최종본.hwp", "사진.jpg"];
        assert_eq!(fx.names(query, &[]), expected, "{query}");
    }
}

#[test]
fn nfd_and_nfc_match_both_ways() {
    let mut fx = Fixture::new();
    let nfc = "한글";
    let nfd: String = nfc.nfd().collect();
    assert_ne!(nfc, nfd);
    fx.tagged("/1.txt", &[&nfd]);
    fx.tagged("/2.txt", &[nfc]);
    fx.noted("/3.txt", &nfd);
    fx.noted("/4.txt", nfc);
    fx.file(&format!("/{nfd}.txt"));
    fx.file(&format!("/자료/{nfc}.txt"));
    fx.file("/다른 이름.txt");
    // 저장된 철자를 그대로 돌려줘야 그 경로로 파일을 찾을 수 있다.
    let names = [
        "1.txt",
        "2.txt",
        "3.txt",
        "4.txt",
        &format!("{nfd}.txt"),
        &format!("{nfc}.txt"),
    ];
    for query in [nfc, &nfd] {
        assert_eq!(fx.names(query, &[]), names);
        assert_eq!(fx.names("", &[query]), ["1.txt", "2.txt"]);
    }
    assert_eq!(fx.search(nfc, &[], 5).files[4].path, format!("/{nfd}.txt"));
}

#[test]
fn percent_and_underscore_are_literal() {
    let mut fx = Fixture::new();
    fx.file("/1 할인 50%.txt");
    fx.file("/2 할인 500.txt");
    fx.file("/3 a_b.txt");
    fx.file("/4 axb.txt");
    fx.tagged("/5.txt", &["c%d_e"]);
    fx.tagged("/6.txt", &["cxdxe"]);
    fx.noted("/7.txt", "f%g_h");
    fx.noted("/8.txt", "fxgxh");
    let all_percents = ["1 할인 50%.txt", "5.txt", "7.txt"];
    assert_eq!(fx.names("%", &[]), all_percents);
    assert_eq!(fx.names("_", &[]), ["3 a_b.txt", "5.txt", "7.txt"]);
    assert_eq!(fx.names("50%", &[]), ["1 할인 50%.txt"]);
    assert_eq!(fx.names("a_b", &[]), ["3 a_b.txt"]);
    assert_eq!(fx.names("c%d_e", &[]), ["5.txt"]);
    assert_eq!(fx.names("f%g_h", &[]), ["7.txt"]);
    assert_eq!(fx.names("", &["c%d_e"]), ["5.txt"]);
    assert_eq!(fx.names("", &["c%"]), NOTHING);
}

#[test]
fn case_and_final_sigma_match_in_every_field() {
    let mut fx = Fixture::new();
    // 낱말 끝의 Σ만 다르게 바꾸면 뒤에 글자가 이어질 때 부분 검색이 어긋난다.
    for (n, word) in ["Report", "ΟΔΟΣ"].into_iter().enumerate() {
        fx.file(&format!("/{n}/1 {word}1.txt"));
        fx.file(&format!("/{n}/{word}/2.txt"));
        fx.tagged(&format!("/{n}/3.txt"), &[word]);
        fx.noted(&format!("/{n}/4.txt"), word);
        fx.noted(&format!("/{n}/5.txt"), &format!("한글 {word}1"));
        let first = format!("1 {word}1.txt");
        let names = [&first, "2.txt", "3.txt", "4.txt", "5.txt"];
        for query in [word, &search_key(word)] {
            assert_eq!(fx.names(query, &[]), names, "{query}");
            assert_eq!(fx.names("", &[query]), ["3.txt"], "{query}");
        }
    }
    assert_eq!(fx.names("rEPORT", &[]).len(), 5);
}

#[test]
fn memo_after_nul_is_searched() {
    let fx = Fixture::new();
    fx.noted("/1.txt", "앞\0뒤");
    fx.noted("/2.txt", "앞");
    assert_eq!(fx.names("뒤", &[]), ["1.txt"]);
    assert_eq!(fx.names("앞", &[]), ["1.txt", "2.txt"]);
}

#[test]
fn all_words_must_match_in_any_field() {
    let mut fx = Fixture::new();
    let all = fx.tagged("/계약/1.txt", &["급함", "검토"]);
    set_memo(&fx.conn, all, "", "서명 완료, 원본 보관").unwrap();
    fx.tagged("/계약/2.txt", &["급함"]);
    fx.noted("/3.txt", "서명 완료");
    assert_eq!(fx.names("계약 급함 서명", &[]), ["1.txt"]);
    assert_eq!(fx.names("서명 계약 급함", &[]), ["1.txt"]);
    assert_eq!(fx.names("보관 서명", &[]), ["1.txt"]);
    assert_eq!(fx.names("검토 급함", &[]), ["1.txt"]);
    assert_eq!(fx.names("계약\t급함\u{3000}", &[]), ["1.txt", "2.txt"]);
    assert_eq!(fx.names("계약 없는말", &[]), NOTHING);
    assert_eq!(fx.names("없는말 계약", &[]), NOTHING);
}

#[test]
fn tag_filter_needs_every_tag() {
    let mut fx = Fixture::new();
    fx.tagged("/1 계약.txt", &["Urgent", "검토"]);
    fx.tagged("/2 계약.txt", &["Urgent"]);
    fx.tagged("/3 견적.txt", &["Urgent", "검토"]);
    fx.tagged("/4 계약.txt", &["Urgent2", "검토 끝"]);
    fx.file("/5 Urgent 검토.txt");
    let both = ["1 계약.txt", "3 견적.txt"];
    assert_eq!(
        fx.names("", &["Urgent"]),
        ["1 계약.txt", "2 계약.txt", "3 견적.txt"]
    );
    assert_eq!(fx.names("", &["Urgent", "검토"]), both);
    assert_eq!(fx.names("", &["검토", "Urgent"]), both);
    // 앞뒤 공백과 대소문자는 태그를 달 때처럼 무시한다.
    assert_eq!(fx.names("", &[" uRGENT\t", "검토 "]), both);
    assert_eq!(fx.names("계약", &["Urgent", "검토"]), ["1 계약.txt"]);
    // 이름 일부만 같은 태그나 없는 태그를 무시하면 거르지 않은 결과가 나온다.
    for tag in ["Urg", "없는 태그", "", " "] {
        assert_eq!(fx.names("", &[tag]), NOTHING, "{tag:?}");
        assert_eq!(fx.names("계약", &["Urgent", tag]), NOTHING, "{tag:?}");
    }
}

#[test]
fn removed_roots_never_appear() {
    let mut fx = Fixture::new();
    let id = fx.tagged("/폴더/이름.txt", &["태그"]);
    set_memo(&fx.conn, id, "", "메모").unwrap();
    let other = fx.add_root("other");
    let kept = fx.file_in(other, "/폴더/이름 남음.txt");
    add_tag(&mut fx.conn, kept, "태그").unwrap();
    set_memo(&fx.conn, kept, "", "메모").unwrap();

    let cases: [(&str, &[&str]); 6] = [
        ("이름", &[]),
        ("폴더", &[]),
        ("태그", &[]),
        ("메모", &[]),
        ("", &["태그"]),
        ("", &[]),
    ];
    let check = |fx: &Fixture, expected: &[&str]| {
        for (query, tags) in cases {
            assert_eq!(fx.names(query, tags), expected, "{query:?} {tags:?}");
        }
    };
    let both = ["이름 남음.txt", "이름.txt"];
    check(&fx, &both);
    roots::remove(&fx.conn, fx.root_id).unwrap();
    check(&fx, &["이름 남음.txt"]);
    assert_eq!(fx.add_root("r"), fx.root_id);
    check(&fx, &both);
}

#[test]
fn blank_query_lists_every_file() {
    let mut fx = Fixture::new();
    fx.file("/1.txt");
    fx.tagged("/2.txt", &["태그"]);
    fx.noted("/3.txt", "메모");
    let missing = fx.file("/4.txt");
    fx.mark_missing(missing);
    for query in ["", " ", "\t\r\n", "\u{3000}"] {
        let expected = ["1.txt", "2.txt", "3.txt", "4.txt"];
        assert_eq!(fx.names(query, &[]), expected, "{query:?}");
    }
}

#[test]
fn repeated_words_change_nothing() {
    let mut fx = Fixture::new();
    fx.tagged("/1 보고서.txt", &["급함"]);
    fx.tagged("/2.txt", &["급함", "보고서"]);
    fx.noted("/3.txt", "보고서");
    fx.file("/4.txt");
    let once = fx.search("보고서", &[], 100);
    assert_eq!(once.total, 3);
    assert_eq!(fx.search("보고서 보고서  보고서", &[], 100), once);
    let once = fx.search("", &["급함"], 100);
    assert_eq!(once.total, 2);
    assert_eq!(fx.search("", &["급함", "급함"], 100), once);
}

/// 앱에서 붙인 이름과 원래 이름으로 모두 찾고, 보이는 이름의 순서로 늘어놓는다.
#[test]
fn labels_are_searched_and_sorted() {
    let mut fx = Fixture::new();
    let (a, b) = (fx.file("/a.hwp"), fx.file("/b.hwp"));
    let label = |fx: &mut Fixture, id, name| {
        file_tidy_core::annotate::set_label(&mut fx.conn, id, name).unwrap();
    };
    label(&mut fx, a, "  Zoo 계약 ");
    let ids = |fx: &Fixture, query: &str| -> Vec<i64> {
        let found = search(&fx.conn, query, &[], 9).unwrap();
        assert_eq!(found.total, found.files.len());
        found.files.iter().map(|f| f.id).collect()
    };
    assert_eq!(ids(&fx, ""), [b, a]);
    assert_eq!(ids(&fx, "zoo"), [a]);
    assert_eq!(ids(&fx, "a.hwp 계약"), [a]);
    let found = search(&fx.conn, "zoo", &[], 9).unwrap().files.remove(0);
    assert_eq!(
        (found.name.as_str(), found.label.as_deref()),
        ("a.hwp", Some("Zoo 계약"))
    );
    // 바꾸면 전에 붙인 이름으로는 찾지 않고, 비우면 원래 이름으로 돌아간다.
    label(&mut fx, a, "b");
    assert_eq!(ids(&fx, "zoo"), []);
    label(&mut fx, a, " ");
    assert_eq!(ids(&fx, ""), [a, b]);
    let set =
        |fx: &mut Fixture, id, name| file_tidy_core::annotate::set_label(&mut fx.conn, id, name);
    assert!(matches!(
        set(&mut fx, a, "두\n줄"),
        Err(file_tidy_core::Error::InvalidName)
    ));
    assert!(matches!(
        set(&mut fx, 99, "이름"),
        Err(file_tidy_core::Error::FileNotFound(99))
    ));
}

#[test]
fn missing_files_are_marked_and_last() {
    let fx = Fixture::new();
    let gone = fx.file("/자료/가.txt");
    fx.mark_missing(gone);
    let here = fx.file("/자료/나.txt");
    let row = |id, name: &str, missing| FileRow {
        id,
        label: None,
        name: name.to_owned(),
        path: format!("/자료/{name}"),
        size: 10,
        modified_ms: -20,
        missing,
    };
    let files = vec![row(here, "나.txt", false), row(gone, "가.txt", true)];
    for query in ["", "txt"] {
        let found = fx.search(query, &[], 100);
        assert_eq!(found.files, files);
        // 개수를 제한해도 있는 파일이 먼저다.
        assert_eq!(fx.search(query, &[], 1).files, files[..1]);
    }
}

#[test]
fn file_is_found_by_id() {
    let fx = Fixture::new();
    let (here, gone) = (fx.file("/자료/가.txt"), fx.file("/자료/나.txt"));
    fx.mark_missing(gone);
    let rows = [here, gone].map(|id| file(&fx.conn, id).unwrap());
    assert_eq!(rows.to_vec(), fx.search("", &[], 2).files);
    assert_eq!((rows[0].id, rows[0].missing), (here, false));
    assert_eq!((rows[1].id, rows[1].missing), (gone, true));
}

#[test]
fn file_of_a_removed_root_is_not_found() {
    let mut fx = Fixture::new();
    let root = fx.add_root("뺀 폴더");
    let (kept, removed) = (fx.file("/가.txt"), fx.file_in(root, "/나.txt"));
    file(&fx.conn, removed).unwrap();
    roots::remove(&fx.conn, root).unwrap();
    for unknown in [removed, removed + 1, 0, -1] {
        let result = file(&fx.conn, unknown);
        assert!(
            matches!(result, Err(Error::FileNotFound(id)) if id == unknown),
            "{unknown}: {result:?}"
        );
    }
    assert_eq!(file(&fx.conn, kept).unwrap().id, kept);
}

#[test]
fn order_limit_and_total() {
    let fx = Fixture::new();
    // 넣은 순서, 경로 순서, 대소문자를 구별한 순서가 모두 이름 순서와 다르다.
    for path in ["/1/c.txt", "/2/B.txt", "/4/a.txt", "/3/A.txt"] {
        fx.file(path);
    }
    let paths = ["/4/a.txt", "/3/A.txt", "/2/B.txt", "/1/c.txt"];
    for query in ["", "txt"] {
        for limit in [0, 1, 2, 3, 4, 5, usize::MAX] {
            let found = fx.search(query, &[], limit);
            let found_paths: Vec<_> = found.files.iter().map(|f| f.path.as_str()).collect();
            assert_eq!(found_paths, paths[..limit.min(4)], "{limit}");
            assert_eq!(found.total, 4, "{limit}");
        }
    }
    let none = Found {
        total: 0,
        files: vec![],
    };
    assert_eq!(fx.search("없는말", &[], 0), none);
    assert_eq!(fx.search("없는말", &[], 5), none);
}

#[test]
fn search_during_a_write_sees_committed_rows() {
    let fx = Fixture::new();
    let id = fx.file("/옛 이름.txt");
    let mut writer = fx.connect();
    let tx = writer
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    rename(&tx, id, "/새 이름.txt");
    assert_eq!(fx.names("이름", &[]), ["옛 이름.txt"]);
    tx.commit().unwrap();
    assert_eq!(fx.names("이름", &[]), ["새 이름.txt"]);
}

#[test]
fn write_in_the_middle_of_a_search_is_not_mixed_in() {
    let mut fx = Fixture::new();
    let id = fx.tagged("/옛 이름.txt", &["급함"]);
    let mut writer = fx.connect();
    let mut pending = true;
    // 태그를 읽은 다음 파일을 훑으려고 준비할 때, 다른 연결이 이름을 바꾸고 태그를 뗀다.
    let hook = move |ctx: AuthContext<'_>| {
        let scans_roots =
            matches!(ctx.action, AuthAction::Read { table_name, .. } if table_name == "roots");
        if scans_roots && std::mem::take(&mut pending) {
            rename(&writer, id, "/새 이름.txt");
            remove_tag(&mut writer, id, "급함").unwrap();
        }
        Authorization::Allow
    };
    fx.conn.authorizer(Some(hook)).unwrap();
    let during = fx.names("급함", &[]);
    fx.conn
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(during, ["옛 이름.txt"]);
    assert_eq!(fx.names("급함", &[]), NOTHING);
    assert_eq!(fx.names("이름", &[]), ["새 이름.txt"]);
}
