//! `bench`와 `folder_check`가 함께 쓰는 입력, 결과 파일, 임시 폴더, 검색 시간 재기.
//!
//! 이름과 경로는 화면과 결과 파일에 쓰지 않는다. 가리는 대신, 오류를 받는 순간 원래 문구를
//! 버려 출력할 값을 남기지 않는다.

use std::{
    env,
    fmt::{self, Display},
    fs,
    io::{self, BufRead, ErrorKind, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use file_tidy_core::{Error, search::search};
use rusqlite::Connection;

pub type Result<T> = std::result::Result<T, Failure>;

/// 한 가지 검색을 되풀이하는 횟수.
pub const RUNS: usize = 100;
/// 화면에 한 번에 보여 줄 만한 개수.
pub const LIMIT: usize = 200;

/// 실패한 이유. 종류와 번호만 담는다. `tempfile`, `rusqlite`, 핵심 코드의 오류 문구에는
/// 경로가 들어 있을 수 있다.
#[derive(Debug)]
pub enum Failure {
    Fixed(&'static str),
    Count(&'static str, usize),
    Io(ErrorKind, Option<i32>),
    Sqlite(Option<i32>),
}

impl Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, code) = match self {
            Failure::Fixed(text) => return f.write_str(text),
            Failure::Count(text, count) => return write!(f, "{text}: {count}개"),
            Failure::Io(kind, code) => (format!("입출력 오류 {kind:?}"), code),
            Failure::Sqlite(code) => (String::from("DB 오류"), code),
        };
        match code {
            Some(code) => write!(f, "{kind}(번호 {code})"),
            None => write!(f, "{kind}(번호 없음)"),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure::Io(e.kind(), e.raw_os_error())
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        Failure::Sqlite(e.sqlite_extended_error_code())
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e.into(),
            Error::Sqlite(e) => e.into(),
            Error::NonUnicodePath => Failure::Fixed("유니코드로 나타낼 수 없는 경로입니다"),
            Error::NotAbsolute => Failure::Fixed("`..`가 없는 절대 경로가 필요합니다"),
            _ => Failure::Fixed("핵심 코드에서 오류가 났습니다"),
        }
    }
}

/// 한 줄을 받는다. Enter까지 받지 못하고 입력이 끊기면 `None`이다.
pub fn ask(input: &mut impl BufRead) -> Result<Option<String>> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    let answer = line.strip_suffix('\n');
    Ok(answer.map(|a| a.trim().to_owned()))
}

/// 실패를 알리고, 두 번 클릭해 연 창이 바로 닫히지 않게 Enter를 기다린다.
pub fn end(result: Result<()>) -> ExitCode {
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("\n오류: {e}");
            ExitCode::FAILURE
        }
    };
    println!("\n끝났습니다. Enter를 누르면 창이 닫힙니다.");
    // 입력이 끊겨 있으면 기다리지 않는다. 결과는 이미 정해졌다.
    let _ = ask(&mut io::stdin().lock());
    code
}

/// 실행 파일이 있는 폴더.
pub fn exe_folder() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    let folder = exe.parent();
    Ok(folder
        .ok_or(Failure::Fixed("실행 파일의 폴더를 알 수 없습니다"))?
        .to_path_buf())
}

/// `folder`에 새 결과 파일을 만들고, 이름이 `prefix`로 시작하는 임시 폴더에서 `work`를 한다.
/// 임시 폴더까지 지운 다음에 결과를 정한다.
pub fn record(
    folder: &Path,
    name: &str,
    prefix: &str,
    work: impl FnOnce(&Path, &mut Report) -> Result<()>,
) -> Result<()> {
    let mut report = Report::create(folder, name)?;
    let outcome = in_temp_dir(prefix, &mut report, work);
    report.finish(outcome)
}

/// 화면과 결과 파일에 같은 줄을 쓴다.
pub struct Report {
    file: Box<dyn Write>,
}

impl Report {
    fn create(folder: &Path, name: &str) -> Result<Self> {
        let (number, file) = create_result_file(folder, name)?;
        let mut report = Self { file };
        report.line(format_args!("결과 파일: {name}-{number}.txt"))?;
        let commit = option_env!("GITHUB_SHA").unwrap_or("알 수 없음");
        report.line(format_args!("만든 커밋: {commit}"))?;
        Ok(report)
    }

    pub fn line(&mut self, text: impl Display) -> Result<()> {
        // 저장하지 못한 줄은 화면에도 쓰지 않는다.
        self.save(&text)?;
        println!("{text}");
        Ok(())
    }

    fn save(&mut self, text: impl Display) -> Result<()> {
        Ok(self.file.write_all(format!("{text}\n").as_bytes())?)
    }

    fn finish(mut self, outcome: Result<()>) -> Result<()> {
        match outcome {
            Ok(()) => self.line("완료: 예"),
            Err(e) => {
                // 화면에는 `end`가 알린다. 여기서도 저장하지 못하면 먼저 난 오류를 알린다.
                let _ = self.save(format_args!("\n오류: {e}\n완료: 아니요"));
                Err(e)
            }
        }
    }
}

/// 새 번호의 결과 파일. 앞의 결과는 덮지 않는다.
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "실행 파일 옆에 새 결과 파일만 만든다. 이미 있는 파일은 열지 않는다"
)]
fn create_result_file(folder: &Path, name: &str) -> Result<(u32, Box<dyn Write>)> {
    let mut number = 1;
    loop {
        match fs::File::create_new(folder.join(format!("{name}-{number}.txt"))) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => number += 1,
            file => return Ok((number, Box::new(file?))),
        }
    }
}

/// 임시 폴더를 만들어 `work`에 주고, 어떻게 끝나든 지운다. 지우지 못하면 실패다.
fn in_temp_dir(
    prefix: &str,
    report: &mut Report,
    work: impl FnOnce(&Path, &mut Report) -> Result<()>,
) -> Result<()> {
    let dir = tempfile::Builder::new().prefix(prefix).tempdir()?;
    // `work`가 연 DB는 돌아올 때 모두 닫혀 있다. 열려 있으면 Windows에서 지우지 못한다.
    let result = work(dir.path(), report);
    let Err(e) = dir.close() else {
        return result;
    };
    let note = "임시 폴더를 지우지 못했습니다. 임시 폴더 안에서 이름이 다음으로 시작하는 폴더를 직접 지우세요";
    let noted = report.line(format_args!("\n{note}: {prefix}"));
    // 먼저 난 오류를 알린다.
    result.and(noted).and(Err(e.into()))
}

/// 검색 시간(밀리초)과 결과 수.
pub struct Timing {
    first: f64,
    median: f64,
    pub p95: f64,
    max: f64,
    pub total: usize,
}

impl Timing {
    /// `times`는 잰 순서대로다.
    fn new(mut times: Vec<f64>, total: usize) -> Self {
        let first = times[0];
        times.sort_by(f64::total_cmp);
        // 전체의 percent%가 이 값 이하다.
        let at = |percent: usize| times[(times.len() * percent).div_ceil(100) - 1];
        Self {
            first,
            median: at(50),
            p95: at(95),
            max: at(100),
            total,
        }
    }
}

impl Display for Timing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "첫 번째 {:.1} ms, 중앙값 {:.1} ms, p95 {:.1} ms, 최대 {:.1} ms, 결과 {}개",
            self.first, self.median, self.p95, self.max, self.total
        )
    }
}

/// 같은 검색을 `RUNS`번 해서 시간을 잰다.
pub fn time_search(conn: &Connection, query: &str, tags: &[String]) -> Result<Timing> {
    let mut times = Vec::new();
    let mut total = None;
    for _ in 0..RUNS {
        let start = Instant::now();
        let found = search(conn, query, tags, LIMIT)?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        let same = *total.get_or_insert(found.total) == found.total;
        if !same || found.files.len() != found.total.min(LIMIT) {
            return Err(Failure::Count("검색 결과 수가 맞지 않습니다", found.total));
        }
    }
    Ok(Timing::new(times, total.unwrap_or(0)))
}

/// 1 MB는 1,000,000바이트다.
pub fn megabytes(path: &Path) -> Result<f64> {
    Ok(fs::metadata(path)?.len() as f64 / 1e6)
}

// `folder_check`의 테스트로 실행된다. 임시 폴더에만 쓰고 지운다. 사용자 파일이 아니므로 허용한다.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    const NAME: &str = "비밀이름";
    const PREFIX: &str = "file-tidy-test-";

    fn read(folder: &Path, number: u32) -> String {
        fs::read_to_string(folder.join(format!("result-{number}.txt"))).unwrap()
    }

    #[test]
    fn no_names_in_failures() {
        let secret = Path::new("/사용자").join(NAME);
        let missing = tempfile::tempdir_in(&secret).unwrap_err();
        assert!(
            missing.to_string().contains(NAME),
            "원래 문구에는 경로가 있다"
        );
        let sqlite = rusqlite::ffi::Error::new(14);
        let failures: [(Failure, &str); 7] = [
            (missing.into(), "입출력 오류 NotFound(번호 없음)"),
            (
                io::Error::other(NAME).into(),
                "입출력 오류 Other(번호 없음)",
            ),
            (
                rusqlite::Error::SqliteFailure(sqlite, Some(NAME.into())).into(),
                "DB 오류(번호 14)",
            ),
            (
                rusqlite::Error::InvalidPath(secret).into(),
                "DB 오류(번호 없음)",
            ),
            (
                Error::Overlaps(NAME.into()).into(),
                "핵심 코드에서 오류가 났습니다",
            ),
            (
                Error::Io(io::Error::other(NAME)).into(),
                "입출력 오류 Other(번호 없음)",
            ),
            (
                Error::Sqlite(rusqlite::Error::InvalidParameterName(NAME.into())).into(),
                "DB 오류(번호 없음)",
            ),
        ];
        for (failure, expected) in failures {
            assert_eq!(failure.to_string(), expected);
            assert!(!format!("{failure:?}").contains(NAME));
        }
    }

    #[test]
    fn failure_keeps_the_os_number() {
        let e = io::Error::from_raw_os_error(5);
        let expected = format!("입출력 오류 {:?}(번호 5)", e.kind());
        assert_eq!(Failure::from(e).to_string(), expected);
    }

    #[test]
    fn answer_needs_enter() {
        let ask = |input: &str| ask(&mut input.as_bytes()).unwrap();
        assert_eq!(ask(""), None);
        assert_eq!(ask("1"), None);
        assert_eq!(ask("\n").as_deref(), Some(""));
        assert_eq!(ask("1\r\n2\n").as_deref(), Some("1"));
    }

    #[test]
    fn results_are_numbered_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        for text in ["하나", "둘"] {
            record(dir.path(), "result", PREFIX, |_, report| report.line(text)).unwrap();
        }
        for (number, text) in [(1, "하나"), (2, "둘")] {
            let expected = format!(
                "결과 파일: result-{number}.txt\n만든 커밋: {}\n{text}\n완료: 예\n",
                option_env!("GITHUB_SHA").unwrap_or("알 수 없음")
            );
            assert_eq!(read(dir.path(), number), expected);
        }
    }

    #[test]
    fn nothing_runs_without_a_result_file() {
        let dir = tempfile::tempdir().unwrap();
        let result = record(&dir.path().join("없음"), "result", PREFIX, |_, _| {
            panic!("측정하면 안 된다")
        });
        assert!(matches!(result, Err(Failure::Io(ErrorKind::NotFound, _))));
    }

    #[test]
    fn failed_work_is_not_complete() {
        let dir = tempfile::tempdir().unwrap();
        let work = |_: &Path, _: &mut Report| Err(Failure::Count("틀림", 3));
        let result = record(dir.path(), "result", PREFIX, work);
        assert!(matches!(result, Err(Failure::Count("틀림", 3))));
        assert!(read(dir.path(), 1).ends_with("\n오류: 틀림: 3개\n완료: 아니요\n"));
    }

    #[test]
    fn unsaved_result_is_a_failure() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut report = Report {
            file: Box::new(Full),
        };
        assert!(report.line("줄").is_err());
        assert!(report.finish(Ok(())).is_err());
    }

    #[test]
    fn cleanup_after_success_and_error() {
        let dir = tempfile::tempdir().unwrap();
        for fails in [false, true] {
            let mut used = PathBuf::new();
            let result = record(dir.path(), "result", PREFIX, |temp, _| {
                used = temp.to_path_buf();
                fs::write(temp.join("a"), "x")?;
                match fails {
                    true => Err(Failure::Fixed("틀림")),
                    false => Ok(()),
                }
            });
            assert_eq!(result.is_err(), fails);
            let name = used.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(PREFIX));
            assert!(!used.exists());
        }
    }

    /// 이미 없는 폴더는 지울 수 없으므로 정리가 실패한다.
    #[test]
    fn cleanup_failure_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let result = record(dir.path(), "result", PREFIX, |temp, _| {
            Ok(fs::remove_dir(temp)?)
        });
        assert!(matches!(result, Err(Failure::Io(ErrorKind::NotFound, _))));
        let both = record(dir.path(), "result", PREFIX, |temp, _| {
            fs::remove_dir(temp)?;
            Err(Failure::Fixed("먼저 난 오류"))
        });
        assert!(matches!(both, Err(Failure::Fixed("먼저 난 오류"))));
        for number in [1, 2] {
            let text = read(dir.path(), number);
            assert!(text.contains(PREFIX), "남은 폴더를 찾을 수 있어야 한다");
            assert!(text.ends_with("\n완료: 아니요\n"));
        }
    }

    #[test]
    fn percentiles() {
        // 1부터 100까지를 거꾸로 넣는다.
        let times = (1..=RUNS).rev().map(|n| n as f64).collect();
        let timing = Timing::new(times, 7);
        assert_eq!(
            timing.to_string(),
            "첫 번째 100.0 ms, 중앙값 50.0 ms, p95 95.0 ms, 최대 100.0 ms, 결과 7개"
        );
        assert_eq!(timing.p95, 95.0);
    }
}
