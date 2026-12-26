//! 화면에 보이는 문구. index.html에 고정된 제목 말고는 모두 여기에 둔다.

use std::{io::ErrorKind, path::Path};

use file_tidy_core::{Error, backup::Outcome};
use serde::Serialize;

pub const ALREADY_RUNNING: &str =
    "file-tidy가 이미 켜져 있습니다. 작업 표시줄에서 창을 선택하세요.";
pub const OPENING: &str = "파일 목록을 여는 중입니다…";
pub const CHECKING_BACKUP: &str = "태그와 메모의 백업을 확인하는 중입니다…";
pub const READY: &str = "파일 목록을 열었습니다. 폴더 추가와 검색은 아직 쓸 수 없습니다.";

const OPEN_FOLDER_STEP: &str = "[데이터 폴더 열기]를 누릅니다.";
const CLOSE_STEP: &str =
    "닫으면 이 안내가 보이지 않으니 아래 순서를 적어 두거나 사진을 찍은 뒤 이 앱을 닫습니다.";

/// 전체 화면 안내나 알림 띠에 보일 내용.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub title: &'static str,
    pub body: Vec<String>,
    /// 사용자가 차례대로 할 일.
    pub steps: Vec<&'static str>,
    /// [데이터 폴더 열기] 단추를 함께 보일지.
    pub open_folder: bool,
}

/// `db::open`이나 데이터 폴더 만들기가 실패했을 때.
pub fn open_failed(error: &Error, has_backup: bool) -> Message {
    if error.is_damaged_db() {
        return move_db(
            "태그와 메모가 든 파일이 손상되었습니다",
            vec![
                "손상된 파일에 더 쓰지 않으려고 멈췄습니다. 정리하는 파일들은 그대로입니다.".into(),
            ],
            has_backup,
        );
    }
    let (title, body) = match error {
        Error::NewerVersion { .. } => (
            "더 새로운 버전의 목록입니다",
            "더 새로운 버전의 file-tidy가 만든 목록입니다. 최신 버전으로 열어 주세요.".into(),
        ),
        Error::ForeignDatabase => (
            "파일 목록을 열지 못했습니다",
            "데이터 폴더의 meta.db가 손상되었거나 file-tidy의 파일이 아니어서 열지 않았습니다. 데이터 폴더의 파일은 옮기거나 지우지 마세요.".into(),
        ),
        _ => (
            "파일 목록을 열지 못했습니다",
            format!(
                "{} 데이터 폴더의 파일은 옮기거나 지우지 마세요. 앱을 닫고 잠시 뒤에 다시 켜 주세요.",
                reason(error)
            ),
        ),
    };
    Message {
        title,
        body: vec![body],
        steps: vec![],
        open_folder: false,
    }
}

/// `backup::daily`가 계속 써도 된다고 볼 수 없는 오류를 냈을 때.
pub fn check_failed(error: &Error, has_backup: bool) -> Message {
    if error.is_damaged_db() {
        return open_failed(error, has_backup);
    }
    let mut body = vec![
        format!(
            "태그와 메모를 확인하다 멈췄습니다. 정리하는 파일들은 그대로입니다. {}",
            reason(error)
        ),
        "먼저 이 앱을 닫았다가 다시 켜 보세요.".into(),
    ];
    if has_backup {
        body.push("다시 켜도 이 화면이 나오면 아래 순서대로 하세요.".into());
    }
    move_db(
        "태그와 메모가 든 파일이 손상되었을 수 있습니다",
        body,
        has_backup,
    )
}

/// 백업이 있을 때만 DB를 옮기는 순서를 안내한다. 없으면 그 DB가 태그와 메모를 건질
/// 마지막 파일일 수 있다.
fn move_db(title: &'static str, mut body: Vec<String>, has_backup: bool) -> Message {
    let steps = if has_backup {
        vec![
            OPEN_FOLDER_STEP,
            CLOSE_STEP,
            "meta.db, meta.db-wal, meta.db-shm 중 있는 것을 모두 함께 새 폴더로 옮깁니다. 지우지 마세요.",
            "앱을 다시 켭니다. 백업에 태그나 메모가 있으면 알려 줍니다.",
        ]
    } else {
        body.push(
            "백업 파일을 찾지 못했습니다. 데이터 폴더의 파일을 옮기거나 지우지 말고 그대로 두세요."
                .into(),
        );
        vec![]
    };
    Message {
        title,
        body,
        steps,
        open_folder: has_backup,
    }
}

/// 시작하는 작업이 패닉했을 때.
pub fn crashed() -> Message {
    Message {
        title: "예상하지 못한 오류로 멈췄습니다",
        body: vec!["데이터 폴더의 파일은 옮기거나 지우지 마세요. 앱을 닫고 다시 켜 주세요.".into()],
        steps: vec![],
        open_folder: false,
    }
}

pub fn no_data_folder() -> Message {
    Message {
        title: "파일 목록을 열지 못했습니다",
        body: vec!["Windows에서 앱 데이터 폴더의 위치를 알아내지 못했습니다.".into()],
        steps: vec![],
        open_folder: false,
    }
}

/// 백업한 결과 가운데 사용자가 알아야 하는 것.
pub fn backup_outcome(outcome: Outcome) -> Option<Message> {
    let (lost, total, marked) = match outcome {
        Outcome::Made | Outcome::AlreadyMade => return None,
        Outcome::Kept { lost, total } => (lost, total, true),
        Outcome::KeptUnmarked { lost, total } => (lost, total, false),
    };
    let mut body = vec![
        format!(
            "백업에 있던 태그와 메모 {total}개 중 {lost}개가 지금 목록에 없습니다. 이전 백업을 덮어쓰지 않으려고 백업을 멈췄습니다."
        ),
        "백업에서 되살리는 기능은 아직 없습니다. 데이터 폴더의 meta-backup.db를 지우지 마세요."
            .into(),
    ];
    if !marked {
        body.push("백업 파일에 기록하지 못했습니다. 백업 파일이 읽기 전용이거나 다른 프로그램이 쓰고 있는지 확인하세요.".into());
    }
    Some(Message {
        title: "백업이 멈춰 있습니다",
        body,
        steps: vec![],
        open_folder: false,
    })
}

/// 백업은 못 했지만 계속 써도 되는 오류.
pub fn backup_failed(error: &Error) -> Message {
    // 사본에서 멈춰 지금 DB는 확인하지 않았으므로 태그와 메모가 멀쩡하다고 말하지 않는다.
    let (title, body) = match error {
        Error::DamagedBackup => (
            "백업 파일이 손상되었습니다",
            "그래서 백업하지 못했습니다. 아래 순서대로 하면 새로 백업합니다.".into(),
        ),
        Error::ForeignDatabase => (
            "meta-backup.db가 file-tidy의 백업 파일이 아닙니다",
            "그래서 백업하지 못했습니다. 아래 순서대로 하면 새로 백업합니다.".into(),
        ),
        Error::NewerVersion { .. } => (
            "백업을 마치지 못했습니다",
            "더 새로운 버전의 file-tidy가 만든 백업 파일이 있습니다. 최신 버전으로 열어 주세요."
                .into(),
        ),
        _ => (
            "백업을 마치지 못했습니다",
            format!("{} {}", reason(error), retry(error)),
        ),
    };
    let move_copy = matches!(error, Error::DamagedBackup | Error::ForeignDatabase);
    let steps = if move_copy {
        vec![
            OPEN_FOLDER_STEP,
            CLOSE_STEP,
            "meta-backup.db를 다른 폴더로 옮깁니다. 지우지 마세요.",
            "앱을 다시 켭니다.",
        ]
    } else {
        vec![]
    };
    Message {
        title,
        body: vec![body],
        steps,
        open_folder: move_copy,
    }
}

/// 다시 백업하려면 할 일. 다시 켜기만 해서는 풀리지 않는 것은 먼저 풀게 한다.
fn retry(error: &Error) -> &'static str {
    let no_permission = matches!(error, Error::Io(e) if e.kind() == ErrorKind::PermissionDenied);
    match sqlite_code(error) {
        Some(READ_ONLY) => {
            "데이터 폴더와 meta-backup.db의 읽기 전용을 푼 뒤 앱을 다시 켜면 다시 백업합니다."
        }
        Some(PERMISSION | CANT_OPEN) => ASK_PERMISSION,
        _ if no_permission => ASK_PERMISSION,
        _ => "앱을 다시 켜면 다시 백업해 봅니다.",
    }
}

const ASK_PERMISSION: &str = "데이터 폴더와 meta-backup.db를 읽고 쓸 권한이 있는지 확인한 뒤 앱을 다시 켜면 다시 백업해 봅니다.";

pub fn folder_not_opened(folder: &Path) -> String {
    format!(
        "데이터 폴더를 열지 못했습니다. 파일 탐색기에서 직접 여세요: {}",
        folder.display()
    )
}

/// 오류가 난 이유를 한 문장으로.
fn reason(error: &Error) -> String {
    let text = match error {
        Error::Io(e) => match e.kind() {
            ErrorKind::PermissionDenied => "접근 권한이 없습니다.",
            ErrorKind::StorageFull => "디스크에 남은 공간이 없습니다.",
            _ => {
                return match e.raw_os_error() {
                    Some(code) => format!("파일 시스템 오류가 났습니다(오류 번호 {code})."),
                    None => "파일 시스템 오류가 났습니다.".into(),
                };
            }
        },
        Error::Sqlite(_) => match sqlite_code(error) {
            Some(BUSY | LOCKED | PROTOCOL) => "다른 프로그램이 파일을 쓰고 있습니다.",
            Some(PERMISSION) => "접근 권한이 없습니다.",
            Some(NO_MEMORY) => "메모리가 부족합니다.",
            Some(IO) => "파일을 읽거나 쓰지 못했습니다.",
            Some(READ_ONLY) => "파일이 읽기 전용입니다.",
            Some(CANT_OPEN) => "파일을 열 수 없습니다.",
            Some(FULL) => "디스크에 남은 공간이 없습니다.",
            Some(code) => return format!("DB 오류가 났습니다(오류 번호 {code})."),
            None => "DB의 내용을 읽지 못했습니다.",
        },
        _ => return format!("{error}."),
    };
    text.into()
}

// SQLite 문서에 정해진 결과 코드. https://sqlite.org/rescode.html
pub const PERMISSION: i32 = 3;
pub const BUSY: i32 = 5;
pub const LOCKED: i32 = 6;
pub const NO_MEMORY: i32 = 7;
pub const READ_ONLY: i32 = 8;
pub const IO: i32 = 10;
pub const FULL: i32 = 13;
pub const CANT_OPEN: i32 = 14;
pub const PROTOCOL: i32 = 15;

/// 파일의 내용과 상관없는 오류. `backup::daily`가 사본의 손상으로 바꾸지 않는 것과 같다.
pub const NOT_CONTENT: [i32; 9] = [
    PERMISSION, BUSY, LOCKED, NO_MEMORY, READ_ONLY, IO, FULL, CANT_OPEN, PROTOCOL,
];

/// SQLite가 낸 오류면 그 결과 코드.
pub fn sqlite_code(error: &Error) -> Option<i32> {
    let Error::Sqlite(e) = error else { return None };
    // 확장 코드의 아래 8비트가 결과 코드다.
    e.sqlite_extended_error_code().map(|code| code & 0xff)
}

#[cfg(test)]
mod tests {
    use std::io;

    use file_tidy_core::Connection;

    use super::*;

    fn has_korean(text: &str) -> bool {
        text.chars().any(|c| ('가'..='힣').contains(&c))
    }

    fn all_text(m: &Message) -> String {
        format!("{} {} {}", m.title, m.body.join(" "), m.steps.join(" "))
    }

    fn sqlite_error(sql: &str) -> Error {
        let conn = Connection::open_in_memory().unwrap();
        conn.query_row(sql, [], |r| r.get::<_, i64>(0))
            .unwrap_err()
            .into()
    }

    fn every_error() -> Vec<Error> {
        let errors = vec![
            sqlite_error("SELECT * FROM no_such_table"),
            sqlite_error("SELECT 'english'"),
            Error::Sqlite(io::Error::other("english").into()),
            Error::Io(io::Error::from(ErrorKind::PermissionDenied)),
            Error::Io(io::Error::from(ErrorKind::StorageFull)),
            Error::Io(io::Error::from_raw_os_error(5)),
            Error::Io(io::Error::other("english")),
            Error::NewerVersion {
                found: 2,
                supported: 1,
            },
            Error::NotADatabase,
            Error::ForeignDatabase,
            Error::NonUnicodePath,
            Error::NotAbsolute,
            Error::NotADirectory,
            Error::Overlaps("폴더".into()),
            Error::RootNotFound(1),
            Error::Cancelled,
            Error::OnlineOnlyFolder,
            Error::FileNotFound(1),
            Error::InvalidTagName,
            Error::MemoChanged,
            Error::BackupIsDatabase,
            Error::DamagedDatabase,
            Error::DamagedBackup,
            Error::NoBackup,
            Error::HasAnnotations,
        ];
        for error in &errors {
            // core에 오류가 더해지면 여기서 컴파일되지 않는다. 위 목록에도 더한다.
            match error {
                Error::Sqlite(_)
                | Error::Io(_)
                | Error::NewerVersion { .. }
                | Error::NotADatabase
                | Error::ForeignDatabase
                | Error::NonUnicodePath
                | Error::NotAbsolute
                | Error::NotADirectory
                | Error::Overlaps(_)
                | Error::RootNotFound(_)
                | Error::Cancelled
                | Error::OnlineOnlyFolder
                | Error::FileNotFound(_)
                | Error::InvalidTagName
                | Error::MemoChanged
                | Error::BackupIsDatabase
                | Error::DamagedDatabase
                | Error::DamagedBackup
                | Error::NoBackup
                | Error::HasAnnotations => {}
            }
        }
        errors
    }

    #[test]
    fn every_error_has_korean_text() {
        for error in every_error() {
            for has_backup in [true, false] {
                for m in [
                    open_failed(&error, has_backup),
                    check_failed(&error, has_backup),
                    backup_failed(&error),
                ] {
                    assert!(has_korean(m.title), "{error:?}: {m:?}");
                    assert!(!m.body.is_empty(), "{error:?}: {m:?}");
                    assert!(m.body.iter().all(|line| has_korean(line)), "{m:?}");
                    // SQLite와 운영체제의 영어 문구를 그대로 보이지 않는다.
                    let text = all_text(&m);
                    assert!(!text.contains("english"), "{text}");
                    assert!(!text.contains("no_such_table"), "{text}");
                    // 단추를 누르라는 말과 단추는 함께 있어야 한다.
                    if text.contains("[데이터 폴더 열기]") {
                        assert!(m.open_folder, "{m:?}");
                    }
                }
            }
        }
    }

    /// 멀쩡한 DB나 마지막으로 남은 DB를 옮기게 하면 안 된다.
    #[test]
    fn only_a_damaged_db_with_a_backup_is_moved() {
        for error in every_error() {
            let damaged = error.is_damaged_db();
            for has_backup in [true, false] {
                let m = open_failed(&error, has_backup);
                assert_eq!(m.title.contains("손상"), damaged, "{error:?}: {m:?}");
                assert_eq!(!m.steps.is_empty(), damaged && has_backup, "{m:?}");
                let m = check_failed(&error, has_backup);
                assert_eq!(!m.steps.is_empty(), has_backup, "{error:?}: {m:?}");
            }
        }
    }

    #[test]
    fn moving_the_db_keeps_all_three_files() {
        let text = all_text(&open_failed(&Error::DamagedDatabase, true));
        for part in [
            "meta.db,",
            "meta.db-wal",
            "meta.db-shm",
            "모두 함께",
            "지우지 마세요",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    /// 머리말이 깨진 DB도 다른 프로그램의 DB로 보인다.
    #[test]
    fn foreign_db_may_be_damaged_and_is_not_moved() {
        let text = all_text(&open_failed(&Error::ForeignDatabase, true));
        assert!(text.contains("손상되었거나"), "{text}");
        assert!(text.contains("옮기거나 지우지 마세요"), "{text}");
    }

    /// 앱을 닫으면 나머지 순서를 볼 수 없다.
    #[test]
    fn steps_are_noted_before_closing_the_app() {
        for m in [
            open_failed(&Error::DamagedDatabase, true),
            backup_failed(&Error::DamagedBackup),
        ] {
            let close = m.steps.iter().find(|s| s.contains("앱을 닫습니다"));
            assert!(
                close.unwrap().contains("적어 두거나 사진을 찍은 뒤"),
                "{m:?}"
            );
        }
    }

    #[test]
    fn read_only_or_forbidden_backup_is_fixed_first() {
        let read_only = Connection::open_in_memory()
            .unwrap()
            .execute_batch("PRAGMA query_only = 1; CREATE TABLE t (a)")
            .unwrap_err();
        let text = all_text(&backup_failed(&read_only.into()));
        assert!(text.contains("읽기 전용을 푼 뒤"), "{text}");
        let denied = Error::Io(ErrorKind::PermissionDenied.into());
        let text = all_text(&backup_failed(&denied));
        assert!(text.contains("권한이 있는지 확인한 뒤"), "{text}");
    }

    /// 사본에서 멈춰 DB는 확인하지 않았다.
    #[test]
    fn damaged_backup_says_nothing_about_the_db() {
        let m = backup_failed(&Error::DamagedBackup);
        let text = all_text(&m);
        assert!(!text.contains("태그") && !text.contains("메모"), "{text}");
        assert!(text.contains("meta-backup.db를 다른 폴더로"), "{text}");
        assert!(!text.contains("meta.db"), "{text}");
    }

    #[test]
    fn unmarked_copy_is_explained() {
        let (lost, total) = (3, 4);
        let kept = backup_outcome(Outcome::Kept { lost, total }).unwrap();
        let unmarked = backup_outcome(Outcome::KeptUnmarked { lost, total }).unwrap();
        assert!(kept.body[0].contains("4개 중 3개"), "{kept:?}");
        assert_eq!(unmarked.body[..kept.body.len()], kept.body);
        assert!(
            unmarked
                .body
                .last()
                .unwrap()
                .contains("기록하지 못했습니다")
        );
        assert!(!all_text(&kept).contains("기록하지 못했습니다"));
        assert_eq!(backup_outcome(Outcome::Made), None);
        assert_eq!(backup_outcome(Outcome::AlreadyMade), None);
    }
}
