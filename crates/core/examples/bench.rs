//! 파일 10만 개로 첫 색인, 다시 훑기, 검색의 속도와 DB 크기를 잰다.
//!
//! `cargo run --release --locked -p file-tidy-core --example bench`
//!
//! 스스로 만든 임시 폴더만 쓴다. 사용자 폴더를 훑는 일이 없도록 인자를 받지 않는다.
//! 목표를 넘어도 표시만 하고, 결과가 틀렸을 때만 실패로 끝난다.

use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use file_tidy_core::{db, platform::FileIds, roots, scan, text::search_key};
use rusqlite::Connection;

mod shared;

use shared::{Failure, LIMIT, RUNS, Report, Result, megabytes, time_search};

const FILES: usize = 100_000;

const SEARCH_P95_MS: f64 = 100.0;
const FIRST_INDEX_S: f64 = 60.0;
const RESCAN_S: f64 = 20.0;
const DB_MB: f64 = 100.0;

fn main() -> ExitCode {
    shared::end(run())
}

fn run() -> Result<()> {
    if env::args_os().len() > 1 {
        return Err(Failure::Fixed(
            "인자를 받지 않습니다. 스스로 만든 임시 폴더만 씁니다",
        ));
    }
    if cfg!(debug_assertions) {
        return Err(Failure::Fixed(
            "디버그 빌드로는 재지 않습니다. --release로 실행하세요",
        ));
    }

    println!("임시 폴더에 빈 파일 {FILES}개를 만들어 검색과 훑기의 속도를 잽니다.");
    println!("다른 폴더는 보지 않습니다. 보안 프로그램이 이상 행동으로 볼 수 있으므로");
    println!("회사 PC에서는 IT 담당자에게 허락받은 뒤에만 실행하세요.");
    println!("끝나면 만든 파일을 지웁니다. 중간에 창을 닫으면 남으므로 끝날 때까지 닫지 마세요.");
    println!("\n시작하려면 Enter를 누르세요. 그만두려면 지금 창을 닫으세요.");
    if shared::ask(&mut io::stdin().lock())?.is_none() {
        return Err(Failure::Fixed("재지 않았습니다. Enter 입력이 없습니다"));
    }
    shared::record(
        &shared::exe_folder()?,
        "bench-result",
        "file-tidy-bench-",
        run_in,
    )
}

fn run_in(dir: &Path, report: &mut Report) -> Result<()> {
    let root = dir.join("root");
    let db_path = dir.join("meta.db");
    println!("\n파일 {FILES}개를 만드는 중(측정하지 않음)");
    create_files(&root)?;

    println!("훑는 중");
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
    report.line(format_args!("\n검색({RUNS}번씩, 결과 {LIMIT}개까지)"))?;
    let mut slowest = ("", 0.0);
    for case in &CASES {
        let p95 = measure(&conn, case, report)?;
        if p95 > slowest.1 {
            slowest = (case.kind, p95);
        }
    }
    conn.close().map_err(|(_, e)| e)?;
    let closed_db = megabytes(&db_path)?;

    report.line("\n목표와 비교")?;
    let kind = format!("검색 p95(가장 느린 종류: {})", slowest.0);
    report.line(compare(&kind, slowest.1, SEARCH_P95_MS, "ms"))?;
    report.line(compare("첫 색인", first_index, FIRST_INDEX_S, "초"))?;
    report.line(compare(
        "변경 없는 다시 훑기(3번 중 최대)",
        slowest_rescan,
        RESCAN_S,
        "초",
    ))?;
    report.line(compare("DB 크기(닫은 뒤)", closed_db, DB_MB, "MB"))?;
    report.line("\n참고")?;
    report.line(format_args!("  평균 경로 길이: {path_chars:.1}자"))?;
    report.line(format_args!(
        "  열려 있을 때: DB {open_db:.1} MB, -wal {open_wal:.1} MB"
    ))?;
    report.line("  1 MB는 1,000,000바이트다.")?;
    report.line("  파일 ID도 읽었다. 파일 ID를 끈 앱보다 하는 일이 많다.")?;
    report.line("이 값은 참고용이다. 목표를 달성했는지는 메모리 8GB PC에서 잰 값으로 판정한다.\n")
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
        return Err(Failure::Count(
            "확인하지 못한 곳이 있습니다",
            report.unseen.len(),
        ));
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
fn measure(conn: &Connection, case: &Case, report: &mut Report) -> Result<f64> {
    let tags: Vec<String> = case.tag.map(str::to_owned).into_iter().collect();
    let timing = time_search(conn, case.query, &tags)?;
    report.line(format_args!("  {}: {timing}", case.kind))?;
    let wrong = match case.expected {
        Some(expected) => timing.total != expected,
        // 하나도 못 찾으면 재려던 검색이 아니다.
        None => timing.total == 0,
    };
    if wrong {
        return Err(Failure::Count(
            "검색 결과 수가 예상과 다릅니다",
            timing.total,
        ));
    }
    Ok(timing.p95)
}

fn compare(what: &str, value: f64, target: f64, unit: &str) -> String {
    let verdict = if value <= target {
        "목표 이내"
    } else {
        "목표 초과"
    };
    format!("  {what}: {value:.2} {unit} (목표 {target} {unit} 이하) - {verdict}")
}

fn wal_of(db: &Path) -> PathBuf {
    let mut path = db.as_os_str().to_owned();
    path.push("-wal");
    path.into()
}
