//! 폴더 하나의 목록만 읽어 파일 ID와 온라인 전용 파일 수를 세고 속도를 잰다.
//!
//! Windows 탐색기에서 폴더를 실행 파일 위로 끌어다 놓아 쓴다. 고른 폴더의 파일은 열지 않고,
//! 고른 폴더 안에 아무것도 만들지 않는다. DB는 임시 폴더에 만들고 끝나면 지운다.

use std::{
    env, io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use file_tidy_core::{
    Error, db,
    platform::{self, FileIds},
    roots, scan,
    walk::{FileEntry, Unseen, Walk, walk},
};
use rusqlite::Connection;

mod shared;

use shared::{Failure, LIMIT, RUNS, Report, Result, megabytes, time_search};

/// 목표를 정한 파일 수.
const TARGET_FILES: f64 = 100_000.0;

const SEARCHES: [(&str, &str); 4] = [
    ("빈 검색어", ""),
    ("한 글자", "서"),
    ("흔한 단어", "보고서"),
    ("없는 단어", "없는단어zz"),
];

fn main() -> ExitCode {
    shared::end(run())
}

fn run() -> Result<()> {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let folder = only_folder(&args)?;
    let exe_folder = shared::exe_folder()?;
    refuse_outputs_inside(folder, &[&env::temp_dir(), &exe_folder])?;

    println!("고른 폴더의 파일 목록을 두 번 읽고 검색 속도를 잽니다. 파일은 열지 않습니다.");
    println!("재는 동안 파일 이름과 경로가 암호화되지 않은 채 임시 폴더에 저장됩니다.");
    println!("끝나면 지웁니다. 중간에 창을 닫으면 남으므로 끝날 때까지 닫지 마세요.");
    println!("\n  1: 파일 ID를 읽지 않음");
    println!("  2: 파일 ID도 읽음. 없어져도 되는 파일만 든 연습용 폴더에서만 고르세요");
    println!("\n1이나 2를 입력하고 Enter를 누르세요.");
    let ids = choose(shared::ask(&mut io::stdin().lock())?.as_deref())?;
    check(folder, ids, &exe_folder)
}

/// 받은 것이 폴더 하나인지 확인한다.
fn only_folder(args: &[PathBuf]) -> Result<&Path> {
    let refused = Failure::Fixed("재지 않았습니다. 폴더 하나를 이 프로그램 위로 끌어다 놓으세요");
    let [path] = args else {
        return Err(refused);
    };
    // 폴더인지 보는 `is_dir`은 Windows에서 핸들을 연다. 파일은 그 전에 거른다.
    if platform::online_only(path).is_ok() || !path.is_dir() {
        return Err(refused);
    }
    Ok(path)
}

/// 이 도구가 쓰는 폴더가 고른 폴더 안에 있으면 거부한다.
/// 고른 폴더 안에 파일을 만들게 되고, 두 번의 목록도 달라진다.
fn refuse_outputs_inside(folder: &Path, outputs: &[&Path]) -> Result<()> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let inside = |path: &Path, folder: &Path| roots::is_within(path, folder, cfg!(windows));
    let real_folder = real(folder);
    // 한쪽만 실제 경로를 구하지 못하면 표기가 달라지므로 받은 경로끼리도 비교한다.
    if outputs
        .iter()
        .any(|output| inside(output, folder) || inside(&real(output), &real_folder))
    {
        return Err(Failure::Fixed(
            "재지 않았습니다. 고른 폴더 안에 임시 폴더나 이 프로그램이 있습니다",
        ));
    }
    Ok(())
}

fn choose(answer: Option<&str>) -> Result<FileIds> {
    match answer {
        Some("1") => Ok(FileIds::Off),
        Some("2") => Ok(FileIds::On),
        _ => Err(Failure::Fixed("재지 않았습니다. 1이나 2를 입력해야 합니다")),
    }
}

/// `folder`를 재고 `results`에 결과 파일을 남긴다.
fn check(folder: &Path, ids: FileIds, results: &Path) -> Result<()> {
    shared::record(
        results,
        "folder-result",
        "file-tidy-check-",
        |temp, report| measure(folder, ids, &temp.join("meta.db"), report),
    )
}

fn measure(folder: &Path, ids: FileIds, db_path: &Path, report: &mut Report) -> Result<()> {
    let mut conn = db::open(db_path)?;
    roots::add(&mut conn, folder)?;
    println!("\n목록을 읽는 중");
    let (first, first_index) = rescan(&mut conn, ids)?;
    let (second, second_index) = rescan(&mut conn, ids)?;
    conn.close().map_err(|(_, e)| e)?;

    let count = |wanted: fn(&FileEntry) -> bool| first.files.iter().filter(|f| wanted(f)).count();
    report.line(match ids {
        FileIds::Off => "\n목록(1: 파일 ID를 읽지 않음)",
        FileIds::On => "\n목록(2: 파일 ID도 읽음)",
    })?;
    report.line(format_args!("  파일: {}개", first.files.len()))?;
    let online_only = count(|f| f.online_only);
    report.line(format_args!("  온라인 전용 파일: {online_only}개"))?;
    let with_id = count(|f| f.file_id.is_some());
    report.line(format_args!("  파일 ID를 얻은 파일: {with_id}개"))?;
    report.line(format_args!(
        "  확인하지 못한 곳: {}개(온라인 전용 폴더 {}개 포함)",
        first.unseen.len(),
        first.online_only_folders
    ))?;
    report.line(format_args!(
        "  따라가지 않은 링크: {}개",
        first.links.len()
    ))?;
    let same = if first == second { "같음" } else { "다름" };
    report.line(format_args!("  두 번의 목록: {same}"))?;

    report.line("\n걸린 시간")?;
    report.line(format_args!("  첫 색인: {first_index:.2} 초"))?;
    report.line(format_args!("  다시 훑기: {second_index:.2} 초"))?;

    let conn = db::open(db_path)?;
    report.line(format_args!("\n검색({RUNS}번씩, 결과 {LIMIT}개까지)"))?;
    for (kind, query) in SEARCHES {
        let timing = time_search(&conn, query, &[])?;
        report.line(format_args!("  {kind}: {timing}"))?;
    }
    conn.close().map_err(|(_, e)| e)?;

    let db_mb = megabytes(db_path)?;
    report.line("\n크기")?;
    report.line(format_args!("  DB 크기(닫은 뒤): {db_mb:.2} MB"))?;
    if !first.files.is_empty() {
        let files = first.files.len() as f64;
        let chars: usize = first.files.iter().map(|f| f.path.chars().count()).sum();
        let path_chars = chars as f64 / files;
        report.line(format_args!("  평균 경로 길이: {path_chars:.1}자"))?;
        let scaled = db_mb * TARGET_FILES / files;
        report.line(format_args!(
            "  파일 10만 개로 환산한 DB 크기: {scaled:.1} MB"
        ))?;
        report.line("  파일이 적으면 환산한 크기가 실제보다 크게 나온다.")?;
    }
    report.line("  1 MB는 1,000,000바이트다.\n")
}

/// `scan::rescan`과 같은 함수를 같은 순서로 부르고, 찾은 것과 걸린 시간(초)을 돌려준다.
/// `rescan`은 온라인 전용 여부와 파일 ID를 돌려주지 않는다.
fn rescan(conn: &mut Connection, ids: FileIds) -> Result<(Seen, f64)> {
    let start = Instant::now();
    let [root] = roots::list(conn)?
        .try_into()
        .map_err(|_| Failure::Fixed("등록된 폴더가 하나가 아닙니다"))?;
    let walk = walk(Path::new(&root.path), ids, || false)?;
    let walked = start.elapsed();
    // 옮겨 적는 시간은 앱에서 하지 않는 일이므로 재지 않는다.
    let seen = Seen::new(&walk);
    let start = Instant::now();
    scan::apply(conn, vec![(root, walk)])?;
    Ok((seen, (walked + start.elapsed()).as_secs_f64()))
}

/// 한 번 훑어 찾은 것. 훑을 때마다 순서가 다를 수 있으므로 정렬해 둔다.
#[derive(PartialEq)]
struct Seen {
    files: Vec<FileEntry>,
    unseen: Vec<PathBuf>,
    online_only_folders: usize,
    links: Vec<PathBuf>,
}

impl Seen {
    fn new(walk: &Walk) -> Self {
        let online_only = |unseen: &&Unseen| matches!(unseen.reason, Error::OnlineOnlyFolder);
        let mut seen = Self {
            files: walk.files.clone(),
            unseen: walk.unseen.iter().map(|u| u.path.clone()).collect(),
            online_only_folders: walk.unseen.iter().filter(online_only).count(),
            links: walk.links.clone(),
        };
        seen.files.sort_by(|a, b| a.path.cmp(&b.path));
        seen.unseen.sort();
        seen.links.sort();
        seen
    }
}

// 임시 폴더의 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use std::{fs, time::SystemTime};

    use tempfile::{TempDir, tempdir};

    use super::*;

    const NAMES: [&str; 5] = ["비밀폴더", "비밀하나", "비밀둘", "비밀셋", "비밀안쪽"];

    /// 파일 세 개가 든 연습용 폴더. 하나는 하위 폴더에 있다.
    fn practice() -> (TempDir, PathBuf) {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("비밀폴더");
        fs::create_dir_all(folder.join("비밀안쪽")).unwrap();
        for name in ["비밀하나.hwp", "비밀안쪽/비밀둘.pdf", "비밀셋.docx"] {
            fs::write(folder.join(name), name).unwrap();
        }
        // `OFFLINE` 속성은 내려받기 프로그램 없이도 켤 수 있다.
        #[cfg(windows)]
        assert!(
            std::process::Command::new("attrib")
                .arg("+O")
                .arg(folder.join("비밀셋.docx"))
                .status()
                .unwrap()
                .success()
        );
        (dir, folder)
    }

    /// 이름, 크기, 수정 시각, 내용. Windows는 폴더 목록에 든 시각을 늦게 갱신하므로,
    /// 목록의 값이 아니라 파일과 폴더에서 직접 읽는다.
    fn snapshot(folder: &Path) -> Vec<(PathBuf, u64, SystemTime, Option<Vec<u8>>)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let metadata = fs::metadata(&path).unwrap();
            let content = metadata.is_file().then(|| fs::read(&path).unwrap());
            if metadata.is_dir() {
                found.extend(snapshot(&path));
            }
            found.push((path, metadata.len(), metadata.modified().unwrap(), content));
        }
        found.sort();
        found
    }

    fn result(folder: &Path) -> String {
        fs::read_to_string(folder.join("folder-result-1.txt")).unwrap()
    }

    fn assert_no_names(text: &str) {
        for name in NAMES {
            assert!(!text.contains(name), "{text}");
        }
        assert!(!text.contains(['/', '\\']), "{text}");
    }

    #[test]
    fn no_names_in_results_and_files_stay_the_same() {
        let (_dir, folder) = practice();
        let before = snapshot(&folder);
        // 파일 ID와 온라인 전용은 Windows에서만 구분한다.
        let on_windows = |count| if cfg!(windows) { count } else { 0 };
        for (ids, with_id) in [(FileIds::Off, 0), (FileIds::On, on_windows(3))] {
            let results = tempdir().unwrap();
            check(&folder, ids, results.path()).unwrap();
            let text = result(results.path());
            assert_no_names(&text);
            for line in [
                String::from("  파일: 3개"),
                format!("  온라인 전용 파일: {}개", on_windows(1)),
                format!("  파일 ID를 얻은 파일: {with_id}개"),
                String::from("  확인하지 못한 곳: 0개(온라인 전용 폴더 0개 포함)"),
                String::from("  두 번의 목록: 같음"),
            ] {
                assert!(text.lines().any(|l| l == line), "{line}\n{text}");
            }
            assert!(text.contains("  파일 10만 개로 환산한 DB 크기: "));
            assert!(text.ends_with("\n완료: 예\n"));
        }
        assert_eq!(snapshot(&folder), before);
    }

    #[test]
    fn no_names_after_an_error() {
        let (_dir, folder) = practice();
        let results = tempdir().unwrap();
        assert!(check(&folder.join("비밀없음"), FileIds::Off, results.path()).is_err());
        let text = result(results.path());
        assert_no_names(&text);
        assert!(text.contains("\n오류: 입출력 오류 NotFound(번호 "));
        assert!(text.ends_with("\n완료: 아니요\n"));
    }

    #[test]
    fn empty_folder_has_no_averages() {
        let (folder, results) = (tempdir().unwrap(), tempdir().unwrap());
        check(folder.path(), FileIds::Off, results.path()).unwrap();
        let text = result(results.path());
        assert!(text.contains("\n  파일: 0개\n"));
        assert!(!text.contains("평균") && !text.contains("환산") && !text.contains("NaN"));
        assert!(text.ends_with("\n완료: 예\n"));
    }

    #[test]
    fn refuses_anything_but_one_folder() {
        let (_dir, folder) = practice();
        let file = folder.join("비밀하나.hwp");
        let refused = [
            vec![],
            vec![file],
            vec![folder.join("없음")],
            vec![folder.clone(), folder.join("비밀안쪽")],
        ];
        for args in refused {
            assert!(only_folder(&args).is_err(), "{args:?}");
        }
        assert_eq!(
            only_folder(std::slice::from_ref(&folder)).unwrap(),
            folder.as_path()
        );
    }

    #[test]
    fn refuses_a_folder_that_holds_the_outputs() {
        let dir = tempdir().unwrap();
        let (chosen, other) = (dir.path().join("a"), dir.path().join("ab"));
        let inside = chosen.join("b");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir(&other).unwrap();
        for outputs in [
            [&chosen, &other],
            [&other, &chosen],
            [&inside, &other],
            [&other, &inside],
        ] {
            assert!(refuse_outputs_inside(&chosen, &outputs.map(PathBuf::as_path)).is_err());
        }
        assert!(refuse_outputs_inside(&chosen, &[&other, dir.path()]).is_ok());
        // 실제 경로를 구하지 못하면 받은 경로로 비교한다.
        assert!(refuse_outputs_inside(&chosen, &[&chosen.join("없음")]).is_err());
    }

    /// 링크를 거친 경로로 받아도 실제 위치로 비교한다.
    #[cfg(unix)]
    #[test]
    fn refuses_outputs_inside_through_a_link() {
        let dir = tempdir().unwrap();
        let chosen = dir.path().join("a");
        fs::create_dir_all(chosen.join("b")).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(chosen.join("b"), &link).unwrap();
        assert!(refuse_outputs_inside(&chosen, &[&link]).is_err());
    }

    #[test]
    fn refuses_other_answers() {
        for answer in [
            None,
            Some(""),
            Some("3"),
            Some("12"),
            Some("예"),
            Some("-1"),
        ] {
            assert!(choose(answer).is_err(), "{answer:?}");
        }
        assert_eq!(choose(Some("1")).unwrap(), FileIds::Off);
        assert_eq!(choose(Some("2")).unwrap(), FileIds::On);
    }

    #[test]
    fn lists_are_compared_without_order() {
        let file = |name: &str| FileEntry {
            path: name.into(),
            name: name.into(),
            size: 1,
            modified_ms: 1,
            online_only: true,
            file_id: None,
        };
        let unseen = |path: &str, reason| Unseen {
            path: path.into(),
            reason,
        };
        let walk = || Walk {
            files: vec![file("a"), file("b")],
            unseen: vec![
                unseen("c", Error::OnlineOnlyFolder),
                unseen("d", Error::NonUnicodePath),
            ],
            links: vec!["e".into(), "f".into()],
        };
        let seen = Seen::new(&walk());
        assert_eq!(seen.online_only_folders, 1);

        let mut reordered = walk();
        reordered.files.reverse();
        reordered.unseen.reverse();
        reordered.links.reverse();
        assert!(Seen::new(&reordered) == seen);

        let changes: [fn(&mut Walk); 4] = [
            // 훑는 사이에 내려받은 파일.
            |walk| walk.files[1].online_only = false,
            |walk| walk.files.truncate(1),
            |walk| walk.unseen.truncate(1),
            |walk| walk.links.truncate(1),
        ];
        for change in changes {
            let mut changed = walk();
            change(&mut changed);
            assert!(Seen::new(&changed) != seen);
        }
    }
}
