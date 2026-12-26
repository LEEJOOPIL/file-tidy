//! 파일 10만 개로 첫 색인, 다시 훑기, 검색의 속도와 DB 크기를 잰다.
//!
//! `cargo run --release --locked -p file-tidy-core --example bench`
//!
//! 스스로 만든 임시 폴더만 쓴다. 사용자 폴더를 훑는 일이 없도록 인자를 받지 않는다.
//! 목표를 넘어도 표시만 하고, 결과가 틀렸을 때만 실패로 끝난다.

use std::{
    collections::HashSet,
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use file_tidy_core::{db, platform::FileIds, roots, scan, search::search, text::search_key};
use rusqlite::Connection;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const FILES: usize = 100_000;
const RUNS: usize = 100;
/// 화면에 한 번에 보여 줄 만한 개수.
const LIMIT: usize = 200;

const SEARCH_P95_MS: f64 = 100.0;
const FIRST_INDEX_S: f64 = 60.0;
const RESCAN_S: f64 = 20.0;
const DB_MB: f64 = 100.0;

fn main() -> Result<()> {
    if env::args_os().len() > 1 {
        return Err("인자를 받지 않습니다. 스스로 만든 임시 폴더만 씁니다".into());
    }
    if cfg!(debug_assertions) {
        return Err("디버그 빌드로는 재지 않습니다. --release로 실행하세요".into());
    }

    // 연결보다 먼저 선언해, 중간에 실패해도 연결이 모두 닫힌 뒤에 지운다.
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("root");
    let db_path = dir.path().join("meta.db");
    println!("파일 {FILES}개를 만드는 중(측정하지 않음)");
    create_files(&root)?;

    let mut conn = db::open(&db_path)?;
    roots::add(&mut conn, &root)?;
    let first_index = rescan(&mut conn)?;
    let mut slowest_rescan: f64 = 0.0;
    for _ in 0..3 {
        slowest_rescan = slowest_rescan.max(rescan(&mut conn)?);
    }
    annotate(&mut conn)?;
    let path_chars: f64 =
        conn.query_row("SELECT avg(length(path)) FROM files", [], |r| r.get(0))?;
    // 닫으면 -wal이 DB에 합쳐지므로 쓰던 연결이 열려 있을 때 잰다.
    let (open_db, open_wal) = (megabytes(&db_path)?, megabytes(&wal_of(&db_path))?);
    conn.close().map_err(|(_, e)| e)?;

    let conn = db::open(&db_path)?;
    println!("\n검색({RUNS}번씩, 결과 {LIMIT}개까지)");
    let mut slowest = ("", 0.0);
    for case in &CASES {
        let p95 = measure(&conn, case)?;
        if p95 > slowest.1 {
            slowest = (case.kind, p95);
        }
    }
    conn.close().map_err(|(_, e)| e)?;
    let closed_db = megabytes(&db_path)?;

    println!("\n목표와 비교");
    let kind = format!("검색 p95(가장 느린 종류: {})", slowest.0);
    compare(&kind, slowest.1, SEARCH_P95_MS, "ms");
    compare("첫 색인", first_index, FIRST_INDEX_S, "초");
    compare(
        "변경 없는 다시 훑기(3번 중 최대)",
        slowest_rescan,
        RESCAN_S,
        "초",
    );
    compare("DB 크기(닫은 뒤)", closed_db, DB_MB, "MB");
    println!("\n참고");
    println!("  평균 경로 길이: {path_chars:.1}자");
    println!("  열려 있을 때: DB {open_db:.1} MB, -wal {open_wal:.1} MB");
    println!("  1 MB는 1,000,000바이트다.");
    println!("이 값은 참고용이다. 목표를 달성했는지는 메모리 8GB PC에서 잰 값으로 판정한다.");

    dir.close()?;
    Ok(())
}

/// 업무 폴더와 비슷한 이름으로 빈 파일을 만든다.
fn create_files(root: &Path) -> Result<()> {
    let mut made = HashSet::new();
    for i in 0..FILES {
        let (folders, name) = file_path(i);
        let mut folder = root.to_path_buf();
        folder.extend(folders);
        if !made.contains(&folder) {
            fs::create_dir_all(&folder)?;
            made.insert(folder.clone());
        }
        create_empty(&folder.join(name))?;
    }
    Ok(())
}

// 이 프로그램이 만든 임시 폴더에 빈 파일만 만든다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn create_empty(path: &Path) -> std::io::Result<()> {
    fs::write(path, b"")
}

fn file_path(i: usize) -> ([String; 4], String) {
    let team = [
        "경영지원팀",
        "영업본부",
        "개발1팀",
        "인사총무",
        "재무회계",
        "품질관리",
    ][i % 6];
    let kind = [
        "보고서",
        "회의록",
        "견적서",
        "계약서",
        "발표자료",
        "사진",
        "명세표",
        "설계도",
    ][i / 7 % 8];
    let state = ["최종본", "초안", "검토용", "v2", "수정", "최종_진짜최종"][i / 5 % 6];
    let extension = ["hwp", "docx", "xlsx", "pdf", "JPG", "pptx"][i / 3 % 6];
    let folders = [
        format!("{}년", 2015 + i % 12),
        format!("{team} 공유 자료"),
        format!("프로젝트 {:03}", i / 50 % 340),
        // DB 크기는 경로 길이에 크게 좌우되므로 깊은 폴더도 넣는다.
        String::from("하위 분류 폴더 0 상세 자료 보관함"),
    ];
    // 7919는 10000과 서로소라서 거래처 번호마다 파일이 FILES / 10000개씩 생긴다.
    let client = i * 7919 % 10_000;
    let name = format!("{team}_{kind}{state} 거래처{client:04} {i:06}.{extension}");
    (folders, name)
}

/// 다시 훑는 데 걸린 시간(초). 확인하지 못한 곳이 있으면 실패다.
fn rescan(conn: &mut Connection) -> Result<f64> {
    let start = Instant::now();
    let report = scan::rescan(conn, FileIds::On, || false)?;
    let seconds = start.elapsed().as_secs_f64();
    if !report.unseen.is_empty() {
        return Err(format!("확인하지 못한 곳이 있습니다: {:?}", report.unseen).into());
    }
    Ok(seconds)
}

/// 파일 30%에 태그를 1~3개씩 달고 10%에 메모를 적는다.
/// 하나씩 커밋하면 오래 걸리므로 `annotate`를 쓰지 않고 한 트랜잭션으로 넣는다.
fn annotate(conn: &mut Connection) -> Result<()> {
    const TAGS: usize = 200;
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM files ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let tx = conn.transaction()?;
    let mut tag_ids = Vec::new();
    for t in 0..TAGS {
        let name = format!("{} {t}", ["급함", "검토 중", "보고서", "완료"][t % 4]);
        tx.execute(
            "INSERT INTO tags (name, name_key) VALUES (?1, ?2)",
            [&name, &search_key(&name)],
        )?;
        tag_ids.push(tx.last_insert_rowid());
    }
    {
        let mut tag = tx.prepare("INSERT INTO file_tags (file_id, tag_id) VALUES (?1, ?2)")?;
        let mut memo = tx.prepare("UPDATE files SET memo = ?2 WHERE id = ?1")?;
        for (i, id) in ids.iter().enumerate() {
            if i % 10 < 3 {
                for k in 0..=i % 3 {
                    tag.execute([*id, tag_ids[(i / 10 * 31 + k * 7) % TAGS]])?;
                }
            }
            if i % 10 == 0 {
                let mut text = String::from("고객 요청으로 수정함. 회의 전에 Kim 부장님 확인 필요");
                if i % MEMO_ONLY_EVERY == 0 {
                    text.push_str("\n긴급처리");
                }
                memo.execute((id, text))?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// 메모에만 있는 단어를 넣는 간격.
const MEMO_ONLY_EVERY: usize = 5000;

struct Case {
    kind: &'static str,
    query: &'static str,
    tag: Option<&'static str>,
    /// 만든 방법으로 미리 알 수 있는 결과 수.
    expected: Option<usize>,
}

const fn case(kind: &'static str, query: &'static str, expected: Option<usize>) -> Case {
    Case {
        kind,
        query,
        tag: None,
        expected,
    }
}

const CASES: [Case; 8] = [
    case("한 글자", "서", None),
    case("흔한 단어", "보고서", None),
    case("드문 단어", "거래처0042", Some(FILES / 10_000)),
    case(
        "메모에만 있는 단어",
        "긴급처리",
        Some(FILES / MEMO_ONLY_EVERY),
    ),
    case("없는 단어", "없는단어zz", Some(0)),
    case("여러 단어", "보고서 급함 2020년", None),
    Case {
        kind: "태그 필터",
        query: "",
        tag: Some("급함 0"),
        expected: None,
    },
    case("빈 검색어", "", Some(FILES)),
];

/// 한 종류를 여러 번 찾아 걸린 시간을 적고 p95(밀리초)를 돌려준다.
fn measure(conn: &Connection, case: &Case) -> Result<f64> {
    let tags: Vec<String> = case.tag.map(str::to_owned).into_iter().collect();
    let mut times = Vec::new();
    let mut total = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        let found = search(conn, case.query, &tags, LIMIT)?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        total = found.total;
        let wrong = match case.expected {
            Some(expected) => total != expected,
            // 하나도 못 찾으면 재려던 검색이 아니다.
            None => total == 0,
        };
        if wrong || found.files.len() != total.min(LIMIT) {
            let (kind, expected) = (case.kind, case.expected);
            return Err(format!("{kind}: 결과가 {total}개입니다(예상 {expected:?})").into());
        }
    }
    times.sort_by(f64::total_cmp);
    // 전체의 percent%가 이 값 이하다.
    let at = |percent: usize| times[(RUNS * percent).div_ceil(100) - 1];
    let (median, p95, max) = (at(50), at(95), at(100));
    println!(
        "  {}: 중앙값 {median:.1} ms, p95 {p95:.1} ms, 최대 {max:.1} ms, 결과 {total}개",
        case.kind
    );
    Ok(p95)
}

fn compare(what: &str, value: f64, target: f64, unit: &str) {
    let verdict = if value <= target {
        "목표 이내"
    } else {
        "목표 초과"
    };
    println!("  {what}: {value:.2} {unit} (목표 {target} {unit} 이하) - {verdict}");
}

fn wal_of(db: &Path) -> PathBuf {
    let mut path = db.as_os_str().to_owned();
    path.push("-wal");
    path.into()
}

fn megabytes(path: &Path) -> Result<f64> {
    Ok(fs::metadata(path)?.len() as f64 / 1e6)
}
