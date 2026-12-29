//! 화면에 보이는 문구. 화면 파일에 고정된 제목과 단추 이름, 검색칸의 설명 말고는 모두
//! 여기에 둔다.

use std::{
    io::{self, ErrorKind},
    path::Path,
};

use file_tidy_core::{
    Error,
    backup::{Comparison, Contents, Outcome},
    organize::{Counts, FolderSize, Placed},
    reconnect::Match,
};
use serde::Serialize;

/// '정리한 내용'이라고 부르는 것. 백업에서는 하나씩 센다.
const TIDIED: &str = "태그, 메모, 앱에서 붙인 이름, 폴더, 노트, 폴더에 넣은 파일";

pub const ALREADY_RUNNING: &str =
    "이 프로그램이 이미 켜져 있습니다. 작업 표시줄에서 창을 선택하세요.";
pub const OPENING: &str = "파일 목록을 여는 중입니다…";
pub const CHECKING_BACKUP: &str = "정리한 내용의 백업을 확인하는 중입니다…";
pub const READY: &str = "여기에 등록한 폴더의 파일은 마지막으로 업데이트한 목록에서 찾습니다. 그 뒤에 바뀐 파일은 [파일 목록 업데이트]를 눌러야 목록에 반영됩니다.";
pub const NO_FOLDERS: &str = "등록하지 않아도 [내 정리]의 폴더와 노트를 쓸 수 있습니다. 내 컴퓨터의 폴더를 등록하면 그 안의 모든 파일을 이름으로 찾을 수 있습니다. 파일은 옮기거나 고치지 않고, 내용도 읽지 않습니다.";
pub const ADDING: &str = "폴더를 추가하는 중입니다…";
pub const REMOVING: &str = "폴더의 등록을 해제하는 중입니다…";
pub const SCANNING: &str = "파일 목록을 업데이트하는 중입니다… 그동안에도 검색할 수 있습니다.";
pub const RESTORING: &str =
    "백업에서 되살리는 중입니다… 취소할 수 없습니다. 끝날 때까지 기다려 주세요.";
pub const REPLACING: &str =
    "지금 상태를 백업으로 저장하는 중입니다… 취소할 수 없습니다. 끝날 때까지 기다려 주세요.";
pub const SAVING_FILE: &str = "백업 파일을 저장하는 중입니다…";
pub const CHECKING_FILE: &str = "백업 파일을 확인하는 중입니다…";
pub const LOADING_FILE: &str =
    "백업 파일을 불러오는 중입니다… 취소할 수 없습니다. 끝날 때까지 기다려 주세요.";
/// 훑은 것을 목록에 반영하는 동안에는 취소되지 않는다. 그때인지 화면은 알 수 없다.
pub const CANCELLING: &str = "취소하는 중입니다. 느린 드라이브에서는 시간이 걸릴 수 있습니다. 이미 목록에 반영하고 있으면 취소되지 않고 업데이트를 마칩니다.";
pub const REMOVE_DETAIL: &str = "원본 파일은 지워지지 않고 태그와 메모도 남습니다. [내 정리]의 폴더에 넣은 파일은 거기에 그대로 있습니다. 같은 위치에서 다시 추가하면 이어서 쓸 수 있습니다.";

// 명령을 거부한 이유.
pub const WORKING: &str = "다른 작업을 하고 있습니다. 끝난 뒤에 다시 해 주세요.";
pub const NOT_READY: &str = "지금은 파일 목록을 쓸 수 없습니다.";

// 검색.
pub const QUERY_TOO_LONG: &str = "검색어는 200자까지 쓸 수 있습니다.";
pub const SLASH: &str = "폴더를 구분할 때는 / 대신 \\(₩)를 쓰세요.";
pub const CAPPED: &str = "1,000개까지만 보여 줍니다. 검색어를 더 입력해 범위를 좁혀 주세요.";
/// 등록한 컴퓨터 폴더를 볼 때.
pub const FOLDER_CAPPED: &str = "많아서 폴더와 파일을 각각 1,000개까지만 보여 줍니다. 찾는 것이 없으면 위의 검색칸에 이름을 입력해 주세요.";
pub const NOT_REGISTERED: &str = "등록을 해제한 폴더입니다. 다시 보려면 [폴더 추가]를 눌러 주세요.";
pub const FILE_GONE: &str = "마지막 업데이트 때 없었음";
/// 정리용 폴더에 넣은 파일의 원본이 지금 그 자리에 없다는 표시.
pub const NO_ORIGINAL: &str = "원본을 찾을 수 없음";
const NO_FILES: &str = "등록한 폴더와 [내 정리]의 폴더에 파일이 없습니다.";
const NO_FILES_YET: &str = "아직 목록에 파일이 없습니다. 업데이트를 마치면 여기에 나옵니다.";

// 태그와 메모 고치기.
pub const SAVED: &str = "저장했습니다.";
pub const TAG_ALREADY: &str = "이미 달려 있는 태그입니다.";
pub const TAG_TOO_LONG: &str = "태그는 100자까지 쓸 수 있습니다.";
const BAD_TAG: &str = "태그를 한 글자 이상 입력하세요. 줄바꿈은 쓸 수 없습니다.";
const EDIT_BUSY: &str = "목록을 고치는 중이거나 다른 프로그램이 쓰고 있어서 저장하지 못했습니다. 잠시 뒤에 다시 해 주세요.";
const MEMO_CHANGED: &str = "저장된 메모가 그사이 바뀌어 덮어쓰지 않았습니다. 쓴 글을 복사해 둔 뒤 다른 항목을 골랐다가 이 파일을 다시 고르세요.";
// 정리한 내용을 고칠 수 없는 이유.
pub const EDIT_CHECKING: &str =
    "백업을 확인한 뒤에 태그, 메모, 이름, 폴더, 노트를 고칠 수 있습니다.";
pub const EDIT_UNDECIDED: &str = "백업을 어떻게 할지 정한 뒤에 태그, 메모, 이름, 폴더, 노트를 고칠 수 있습니다. 위쪽 알림의 [결정하기]를 눌러 주세요.";
pub const EDIT_NO_BACKUP: &str = "백업하지 못해서 태그, 메모, 이름, 폴더, 노트를 고칠 수 없습니다. 위쪽 알림을 확인한 뒤 [다시 백업하기]를 눌러 주세요.";

// 정리용 폴더와 노트.
pub const NAME_TOO_LONG: &str = "이름과 제목은 100자까지 쓸 수 있습니다.";
pub const RENAMED: &str = "이름을 바꿨습니다.";
pub const LABELED: &str = "앱에서 보이는 이름을 바꿨습니다. 원본 파일의 이름은 그대로입니다.";
pub const LABEL_REMOVED: &str = "원래 이름으로 되돌렸습니다.";
pub const FOLDER_DELETED: &str = "폴더를 지웠습니다. 원본 파일은 그대로입니다.";
pub const NOTE_DELETED: &str = "노트를 지웠습니다.";
/// 다른 폴더에 남은 노트. 지웠다고만 하면 내용까지 없어진 것으로 보인다.
pub const NOTE_TAKEN_OUT: &str =
    "이 폴더에서만 노트를 지웠습니다. 다른 폴더에 있는 같은 노트는 그대로입니다.";
/// 항목이 있던 곳으로 다시 옮겼을 때. `copied`, `moved`와 같이 그곳의 이름 뒤에 보인다.
pub const ALREADY_HERE: &str = "이미 여기에 있어서 그대로 두었습니다.";
pub const NOTHING_CHOSEN: &str = "고른 항목이 없습니다. 목록에서 다시 골라 주세요.";
const INTO_ITSELF: &str = "폴더를 자기 자신이나 그 안의 폴더로 옮길 수 없습니다.";
const NO_FOLDER_COPY: &str = "폴더는 복사할 수 없습니다. 옮기려면 [잘라내기]를 쓰세요.";
const ONLY_FOLDERS_AT_TOP: &str =
    "[내 정리] 바로 아래에는 폴더만 둘 수 있습니다. 노트와 파일은 폴더에 넣어 주세요.";
pub const UNLINKED: &str =
    "이 폴더에서 삭제했습니다. 원본 파일과 그 파일에 단 태그, 메모는 그대로입니다.";
/// 한 번 쓴 번호나 옛 번호로 넣으려고 했을 때.
pub const DROP_GONE: &str = "아무것도 넣지 않았습니다. 파일을 다시 끌어다 놓아 주세요.";
const ONLY_FILES: &str =
    "파일만 넣을 수 있습니다. 폴더나 링크는 넣을 수 없어 아무것도 넣지 않았습니다.";
const BAD_PATH: &str = "이름이나 경로를 읽을 수 없는 파일이 있어 아무것도 넣지 않았습니다.";
const DROPPED_MISSING: &str =
    "찾을 수 없는 파일이 있어 아무것도 넣지 않았습니다. 다시 끌어다 놓아 주세요.";
const BAD_NAME: &str = "이름이나 제목을 한 글자 이상 입력하세요. 줄바꿈은 쓸 수 없습니다.";
const FOLDER_GONE: &str = "이 폴더가 목록에 없습니다. 목록에서 다시 골라 주세요.";
const NOTE_GONE: &str = "이 노트가 목록에 없습니다. 쓴 글이 있으면 복사해 두세요.";
const NOTE_CHANGED: &str = "저장된 노트가 그사이 바뀌어 덮어쓰지 않았습니다. 쓴 글을 복사해 둔 뒤 다른 항목을 골랐다가 이 노트를 다시 고르세요.";
/// 창을 닫을 때 [예], [아니요]로 묻는 말.
pub const CLOSE_UNSAVED: &str =
    "저장하지 않은 글이 있습니다. 지금 닫으면 그 글은 사라집니다.\n\n닫을까요?";

// 파일 열기와 폴더에서 보기.
pub const ONLY_WINDOWS: &str = "파일 열기와 폴더에서 보기는 Windows에서만 됩니다.";
pub const LIST_CHANGED: &str = "목록이 바뀌었습니다. 목록에서 다시 골라 주세요.";
pub const FILE_MISSING: &str = "파일을 찾을 수 없습니다. 옮겼거나 지웠거나 드라이브가 빠졌을 수 있습니다. 드라이브를 확인하세요. [내 컴퓨터 폴더]에 등록한 폴더의 파일이면 [파일 목록 업데이트]를 눌러 주세요.";
pub const ONLINE_ONLY: &str = "이 파일은 PC가 아니라 온라인에 있습니다. 열면 OneDrive 같은 프로그램이 인터넷에서 내려받습니다.";
pub const PROGRAM: &str = "프로그램을 실행할 수 있는 파일이나 바로 가기라서 여기서는 열지 않습니다. 필요하면 [폴더에서 보기]로 찾아 직접 여세요.";
/// 문서나 데이터 파일일 수도 있어 프로그램이라고 하지 않는다.
pub const DANGEROUS: &str = "Windows가 위험할 수 있다고 보는 종류의 파일이라서 여기서는 열지 않습니다. 필요하면 [폴더에서 보기]로 찾아 직접 여세요.";
pub const NO_PROGRAM: &str =
    "이 파일을 열 프로그램이 정해져 있지 않습니다. [폴더에서 보기]에서 프로그램을 골라 여세요.";
pub const ENDS_WITH_DOT_OR_SPACE: &str = "파일이나 폴더의 이름이 점이나 공백으로 끝나 Windows가 다른 파일로 착각할 수 있어 열지 않았습니다.";
pub const ODD_PATH: &str =
    "Windows가 파일이 아닌 것이나 다른 파일로 읽을 수 있는 경로라서 열지 않았습니다.";
const PATH_TOO_LONG: &str = "경로가 너무 길어 Windows가 열지 못했습니다.";
const FILE_FORBIDDEN: &str = "이 파일이나 폴더를 열 권한이 없습니다.";

const OPEN_FOLDER_STEP: &str = "[데이터 폴더 열기]를 누릅니다.";
const CLOSE_STEP: &str =
    "닫으면 이 안내가 보이지 않으니 아래 순서를 적어 두거나 사진을 찍은 뒤 이 앱을 닫습니다.";
/// 되살릴 내용이 백업에 있는 것을 확인했을 때만 안내한다.
const MOVE_DB_STEPS: [&str; 4] = [
    OPEN_FOLDER_STEP,
    CLOSE_STEP,
    "meta.db, meta.db-wal, meta.db-shm 중 있는 것을 모두 함께 새 폴더로 옮깁니다. 지우지 마세요.",
    "앱을 다시 켭니다. 위쪽 알림에서 [결정하기]를 눌러 백업으로 되살립니다.",
];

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

/// 마지막으로 한 폴더 작업이나 훑기의 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Told {
    pub text: String,
    /// 문장 뒤에 보일 경로. 글자 방향이 문장에 섞이지 않게 따로 보낸다.
    pub path: Option<String>,
    pub failed: bool,
}

impl Told {
    fn done(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            path: None,
            failed: false,
        }
    }

    pub fn failed(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            path: None,
            failed: true,
        }
    }
}

/// `db::open`이나 데이터 폴더 만들기가 실패했을 때.
pub fn open_failed(error: &Error, has_backup: bool) -> Message {
    if error.is_damaged_db() {
        return move_db(
            "정리한 내용이 든 파일이 손상되었습니다",
            vec![format!(
                "손상된 파일에 더 쓰지 않으려고 멈췄습니다. 이 파일에는 {TIDIED}의 기록이 들어 있습니다. 원본 파일들은 그대로입니다."
            )],
            has_backup,
        );
    }
    let read_only = sqlite_code(error) == Some(READ_ONLY);
    let no_copy = matches!(error, Error::NoCopyBeforeUpgrade(_));
    let (title, body) = match error {
        Error::NoCopyBeforeUpgrade(cause) => (
            "새 버전으로 바꾸기 전에 사본을 남기지 못했습니다",
            format!(
                "{} 정리한 내용은 그대로 있고, 아무것도 바꾸지 않았습니다. {} 데이터 폴더의 파일은 옮기거나 지우지 마세요.",
                reason(cause),
                match cause.may_be_in_use() {
                    true =>
                        "백신이나 암호화 프로그램 같은 다른 프로그램이 파일을 쓰고 있을 수 있으니, 앱을 닫고 잠시 뒤에 다시 켜 주세요. 계속 이 안내가 나오면 데이터 폴더에 파일을 만들 수 있는지 확인해 주세요.",
                    false =>
                        "디스크에 빈 공간이 있는지, 데이터 폴더에 파일을 만들 수 있는지 확인한 뒤 앱을 다시 켜 주세요.",
                }
            ),
        ),
        Error::NewerVersion { .. } => (
            "더 새로운 버전의 목록입니다",
            "이 프로그램의 더 새로운 버전이 만든 목록입니다. 최신 버전으로 열어 주세요.".into(),
        ),
        Error::ForeignDatabase => (
            "파일 목록을 열지 못했습니다",
            "데이터 폴더의 meta.db가 손상되었거나 이 프로그램의 파일이 아니어서 열지 않았습니다. 데이터 폴더의 파일은 옮기거나 지우지 마세요.".into(),
        ),
        _ if read_only => (
            "파일 목록을 열지 못했습니다",
            format!(
                "{} 데이터 폴더와 meta.db가 읽기 전용이면 푼 뒤 앱을 다시 켜 주세요. {NOT_READ_ONLY}",
                reason(error)
            ),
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
        open_folder: read_only || no_copy,
    }
}

/// 켠 뒤에 DB의 내용을 읽거나 쓸 수 없게 되었을 때.
pub fn db_failed(error: &Error, has_backup: bool) -> Message {
    if error.is_damaged_db() {
        return open_failed(error, has_backup);
    }
    // 손상되었다고 확인한 것이 아니므로 DB를 옮기라고 하지 않는다.
    Message {
        title: "파일 목록을 쓰다가 멈췄습니다",
        body: vec![
            format!(
                "정리한 내용이 든 파일에 문제가 있을 수 있어 멈췄습니다. 원본 파일들은 그대로입니다. {}",
                reason(error)
            ),
            "데이터 폴더의 파일은 옮기거나 지우지 마세요. 앱을 닫고 다시 켜 주세요.".into(),
        ],
        steps: vec![],
        open_folder: false,
    }
}

/// `backup::daily`가 계속 써도 된다고 볼 수 없는 오류를 냈을 때.
pub fn check_failed(error: &Error, has_backup: bool) -> Message {
    // 디스크 오류는 파일이 손상되었다는 뜻이 아니므로 DB를 옮기라고 하지 않는다.
    if error.is_damaged_db() || sqlite_code(error) == Some(IO) {
        return db_failed(error, has_backup);
    }
    let mut body = vec![
        format!(
            "정리한 내용({TIDIED})을 확인하다 멈췄습니다. 원본 파일들은 그대로입니다. {}",
            reason(error)
        ),
        "먼저 이 앱을 닫았다가 다시 켜 보세요.".into(),
    ];
    if has_backup {
        body.push("다시 켜도 이 화면이 나오면 아래 순서대로 하세요.".into());
    }
    move_db(
        "정리한 내용이 든 파일이 손상되었을 수 있습니다",
        body,
        has_backup,
    )
}

/// 되살릴 수 있는 백업이 있을 때만 DB를 옮기는 순서를 안내한다. 없으면 그 DB가 정리한
/// 내용을 건질 마지막 파일일 수 있다.
fn move_db(title: &'static str, mut body: Vec<String>, has_backup: bool) -> Message {
    let steps = if has_backup {
        MOVE_DB_STEPS.into()
    } else {
        body.push(
            "되살릴 내용이 든 백업을 확인하지 못했습니다. 데이터 폴더의 파일을 옮기거나 지우지 말고 그대로 두세요."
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
            "백업에 있던 정리한 내용({TIDIED}) {}개 중 {}개가 지금은 없어서, 이전 백업을 덮어쓰지 않으려고 백업을 멈췄습니다. 폴더 하나를 직접 지웠을 때도 이 안내가 나올 수 있습니다.",
            number(total as u64),
            number(lost as u64)
        ),
        "직접 지웠다면 [결정하기]를 누르고 [지금 상태를 백업으로 삼기]를 고르세요. 지우지 않았는데 없어졌다면 [결정하기]에서 되살리는 방법을 확인하세요. 정할 때까지 백업하지 않고, 정리한 내용도 고칠 수 없습니다. 데이터 폴더의 meta-backup.db를 지우지 마세요."
            .into(),
    ];
    if !marked {
        body.push("백업 파일에 기록하지 못했습니다. 백업 파일이 읽기 전용이거나 다른 프로그램이 쓰고 있는지 확인하세요.".into());
    }
    Some(Message {
        title: "백업이 멈춰 있습니다",
        body,
        steps: vec![],
        open_folder: !marked,
    })
}

/// 멈춘 백업을 어떻게 할지 고르는 창에 보일 내용.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// 지금과 백업의 차이.
    about: Vec<String>,
    restore: Way,
    replace: Way,
    later: &'static str,
    /// 이 내용이 나온 때의 지문. 고르면 함께 돌려받아, 그 뒤에 바뀌었는지 본다.
    pub stamp: String,
}

/// 고를 수 있는 일 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Way {
    body: Vec<String>,
    /// 여기서 할 수 없을 때 대신 할 일.
    steps: Vec<&'static str>,
    open_folder: bool,
    /// 고르면 잃는 것. 확인 창에 보인다. 고를 수 없으면 없다.
    confirm: Option<Vec<String>>,
}

pub fn choice(found: &Comparison) -> Choice {
    let count = |value: usize| number(value as u64);
    let (saved, lost, now) = (count(found.saved), count(found.lost), count(found.now));
    let made = match &found.day {
        Some(day) => format!("{day}에 만든 백업"),
        None => "백업".into(),
    };
    let about = vec![
        format!("{made}에는 정리한 내용이 모두 {saved}개 있습니다. {TIDIED}을 하나씩 센 수입니다."),
        match found.now {
            0 => "지금은 정리한 내용이 없습니다.".into(),
            _ => format!("지금은 정리한 내용이 {now}개 있습니다."),
        },
        match found.lost {
            0 => "백업에 있는 것 중 지금 없어진 것은 없습니다. 폴더 이름이나 메모, 노트의 내용이 다를 수 있습니다.".into(),
            _ => format!(
                "백업에 있는 것 중 {lost}개가 지금은 없습니다. 직접 지웠거나, 목록이 새로 만들어지면서 없어졌을 수 있습니다. 직접 지웠다면 [지금 상태를 백업으로 삼기]를 고르면 됩니다."
            ),
        },
    ];
    Choice {
        about,
        restore: restore_way(found),
        replace: replace_way(found),
        later: "아무것도 바꾸지 않습니다. 정할 때까지 백업은 멈춰 있습니다. 위쪽 알림의 [결정하기]로 언제든 다시 고를 수 있습니다.",
        stamp: found.stamp.clone(),
    }
}

fn restore_way(found: &Comparison) -> Way {
    let (saved, now) = (number(found.saved as u64), number(found.now as u64));
    let blocked = |body: Vec<String>, steps: &[&'static str]| Way {
        body,
        steps: steps.into(),
        open_folder: !steps.is_empty(),
        confirm: None,
    };
    if found.lost == 0 {
        return blocked(
            vec![
                "없어진 것이 없어서 되살리지 않습니다. 메모나 노트, 폴더 이름을 고쳤다면 백업에는 고치기 전의 것이 있지만, 여기서는 그것만 골라 되살릴 수 없습니다.".into(),
            ],
            &[],
        );
    }
    if found.now > 0 {
        // 지금 있는 것을 지우고 되살리지 않는다. 사용자가 DB를 옮기면 그 파일에 남는다.
        return blocked(
            vec![
                format!(
                    "지금 정리한 내용이 {now}개 있어서 여기서는 되살릴 수 없습니다. 되살리면 지금 있는 것이 없어지기 때문입니다."
                ),
                format!(
                    "그래도 백업한 날의 상태로 돌아가려면 아래 순서대로 하세요. 지금 정리한 내용 {now}개는 앱에서 사라지고 옮겨 둔 파일에만 남습니다."
                ),
            ],
            &MOVE_DB_STEPS,
        );
    }
    Way {
        body: vec![format!(
            "백업에 있는 정리한 내용({TIDIED}) {saved}개를 되살립니다. 등록한 폴더와 파일 목록도 백업한 날의 것으로 바뀝니다."
        )],
        steps: vec![],
        open_folder: false,
        confirm: Some(vec![
            format!("백업에 있는 정리한 내용 {saved}개가 돌아옵니다. 태그와 메모, 폴더와 노트도 백업한 날의 것으로 돌아옵니다. 지금은 정리한 내용이 없으므로 사라지는 것은 없습니다."),
            "등록한 폴더와 파일 목록은 백업한 날의 것으로 바뀝니다. 그 뒤에 등록한 폴더는 목록에서 빠지므로 다시 추가해야 하고, 그 뒤에 등록을 해제한 폴더는 다시 나옵니다. 원본 파일들은 그대로입니다.".into(),
            CANNOT_STOP.into(),
        ]),
    }
}

fn replace_way(found: &Comparison) -> Way {
    let (lost, now) = (number(found.lost as u64), number(found.now as u64));
    let mut body = vec![format!(
        "지금 정리한 내용({TIDIED})을 새 백업으로 저장합니다."
    )];
    let mut confirm = vec!["이전 백업을 지금 상태로 덮어씁니다.".into()];
    if found.lost > 0 {
        body.push(format!(
            "직접 지웠다면 이것을 고르세요. 백업에만 있는 {lost}개는 되살릴 수 없게 됩니다."
        ));
        confirm.push(format!(
            "백업에만 있는 정리한 내용({TIDIED}) {lost}개는 사라지고 다시 되살릴 수 없습니다."
        ));
    }
    if found.lost < found.saved {
        confirm.push(
            "메모나 노트, 폴더 이름을 고쳤다면 백업에 있던 고치기 전의 것도 사라집니다.".into(),
        );
    }
    confirm.push(match found.now {
        0 => "지금은 정리한 내용이 없어서 새 백업에도 없습니다.".into(),
        _ => format!("지금 정리한 내용 {now}개는 그대로입니다."),
    });
    confirm.push(CANNOT_STOP.into());
    Way {
        body,
        steps: vec![],
        open_folder: false,
        confirm: Some(confirm),
    }
}

const CANNOT_STOP: &str = "시작하면 취소할 수 없습니다.";

/// 지금과 백업을 견주지 못해 고를 수 없을 때.
pub fn choice_failed(error: &Error) -> Told {
    Told::failed(format!(
        "백업을 지금 목록과 견주지 못해 고를 수 없습니다. 앱을 닫고 다시 켜 주세요. ({})",
        reason(error)
    ))
}

pub fn nothing_to_choose() -> Told {
    Told::failed(
        "백업의 상태가 바뀌어 아무것도 하지 않았습니다. 위쪽에 알림이 있으면 다시 확인해 주세요.",
    )
}

/// 확인 창에 보인 것과 지금이 다를 때.
pub fn choice_changed() -> Told {
    Told::failed(
        "그사이 목록이나 백업이 바뀌어 아무것도 하지 않았습니다. 위쪽 알림의 [결정하기]를 눌러 달라진 내용을 다시 확인해 주세요.",
    )
}

pub fn restored() -> Told {
    Told::done(
        "백업에서 되살렸습니다. 등록한 폴더가 있으면 [파일 목록 업데이트]를 눌러 목록을 새로 맞추세요.",
    )
}

pub fn restore_failed(error: &Error) -> Told {
    Told::failed(match error {
        Error::HasAnnotations => {
            "지금 태그, 메모, 앱에서 붙인 이름, 폴더, 노트 가운데 하나라도 있어서 되살리지 않았습니다. 지금 있는 것과 백업은 그대로입니다."
                .into()
        }
        // 되살린 다음의 마무리에서 실패했을 수도 있어, 되살리지 못했다고 하지 않는다.
        _ => format!(
            "백업에서 되살리는 작업을 끝까지 마치지 못했습니다. ({})",
            reason(error)
        ),
    })
}

pub fn replaced() -> Told {
    Told::done("지금 상태를 새 백업으로 저장했습니다.")
}

/// 복사한 다음의 마무리에서 실패했을 수도 있어, 저장하지 못했다고 하지 않는다.
pub fn replace_failed(error: &Error) -> Told {
    Told::failed(format!(
        "지금 상태를 백업으로 저장하는 작업을 끝까지 마치지 못했습니다. 지금 목록은 그대로입니다. ({})",
        reason(error)
    ))
}

/// 불러오기 전에 확인할 내용.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FileChoice {
    lines: Vec<String>,
    /// 불러올 때 그대로 돌려받는다.
    pub stamp: String,
}

/// 백업 파일을 저장하거나 고르는 창을 열지 못했을 때.
pub fn file_dialog_failed(error: &io::Error) -> Told {
    Told::failed(match error.kind() {
        ErrorKind::Unsupported => "백업 파일은 Windows에서만 저장하고 불러올 수 있습니다.".into(),
        _ => format!("선택 창을 열지 못했습니다.{}", code_text(error)),
    })
}

pub fn file_saved(file: &Path) -> Told {
    Told::done(format!(
        "백업 파일을 저장했습니다. 원본 파일은 들어 있지 않습니다. 저장한 곳: \u{2068}{}\u{2069}",
        file.to_string_lossy()
    ))
}

pub fn file_not_saved(error: &Error) -> Told {
    Told::failed(format!(
        "백업 파일을 저장하지 못했습니다. 다른 폴더를 골라 다시 해 주세요. 정리한 내용은 그대로입니다. ({})",
        match error {
            Error::DamagedBackup => "저장한 파일을 다시 읽어 확인하지 못했습니다.".into(),
            _ if sqlite_code(error) == Some(READ_ONLY) => "고른 폴더에 쓸 수 없습니다.".into(),
            _ => reason(error),
        }
    ))
}

pub fn file_choice(file: &Path, found: &Contents) -> FileChoice {
    let name = format!(
        "\u{2068}{}\u{2069}",
        file.file_name().unwrap_or_default().to_string_lossy()
    );
    let (saved, now) = (number(found.saved as u64), number(found.now as u64));
    let made = match &found.day {
        Some(day) => format!("{day}에 만든 {name}"),
        None => name,
    };
    let mut lines = vec![format!(
        "{made} 파일입니다. 정리한 내용({TIDIED})이 {saved}개 들어 있습니다."
    )];
    lines.push(match found.now {
        0 => "지금은 정리한 내용이 없으므로 사라지는 것은 없습니다.".into(),
        _ => format!(
            "불러오면 지금 정리한 내용 {now}개는 이 파일의 내용으로 바뀝니다. 합쳐지지 않습니다. 지금 내용은 데이터 폴더에 meta-before-import.db로 먼저 저장하므로(이미 있으면 이름 뒤에 번호가 붙습니다), 나중에 그 파일을 불러와 되돌릴 수 있습니다."
        ),
    });
    lines.push(
        "등록한 폴더와 파일 목록도 백업 파일의 것으로 바뀝니다. 원본 파일들은 그대로입니다.".into(),
    );
    lines.push(CANNOT_STOP.into());
    FileChoice {
        lines,
        stamp: found.stamp.clone(),
    }
}

pub fn file_empty() -> Told {
    Told::failed("이 백업 파일에는 정리한 내용이 없어 불러오지 않았습니다.")
}

pub fn file_loaded() -> Told {
    Told::done(
        "백업 파일을 불러왔습니다. [파일 목록 업데이트]를 눌러 목록을 새로 맞추세요. 원본 파일의 위치가 바뀌었으면 [내 컴퓨터 폴더]에서 옛 폴더의 등록을 해제하고 지금 폴더를 추가하세요. 그러면 같은 파일인지 확인해 이을 수 있습니다.",
    )
}

pub fn file_changed() -> Told {
    Told::failed("그사이 백업 파일이 바뀌어 아무것도 하지 않았습니다. 다시 골라 주세요.")
}

/// 백업 파일을 확인하거나 불러오지 못했을 때.
pub fn file_not_loaded(error: &Error) -> Told {
    let why = match error {
        Error::NewerVersion { .. } => {
            "더 새로운 버전의 앱에서 만든 백업 파일입니다. 이 PC에도 새 버전을 설치한 뒤 다시 해 주세요.".into()
        }
        Error::BackupIsDatabase => "앱이 지금 쓰고 있는 파일입니다. 다른 파일을 골라 주세요.".into(),
        Error::DamagedBackup | Error::ForeignDatabase | Error::NotADatabase | Error::NoBackup => {
            "이 앱의 백업 파일이 아니거나, 손상되었거나, 다른 프로그램이 잠근 파일입니다. 다른 백업 파일을 골라 주세요.".into()
        }
        _ => format!("잠시 뒤에 다시 해 주세요. ({})", reason(error)),
    };
    Told::failed(format!(
        "백업 파일을 불러오지 못했습니다. 지금 정리한 내용은 그대로입니다. {why}"
    ))
}

/// 백업은 못 했지만 계속 써도 되는 오류.
pub fn backup_failed(error: &Error) -> Message {
    let retry = fix_first(error);
    // 사본에서 멈춰 지금 DB는 확인하지 않았으므로 정리한 내용이 멀쩡하다고 말하지 않는다.
    let (title, body) = match error {
        Error::DamagedBackup => (
            "백업 파일이 손상되었습니다",
            "그래서 백업하지 못했습니다. 아래 순서대로 하면 새로 백업합니다.".into(),
        ),
        Error::ForeignDatabase => (
            "meta-backup.db가 이 프로그램의 백업 파일이 아닙니다",
            "그래서 백업하지 못했습니다. 아래 순서대로 하면 새로 백업합니다.".into(),
        ),
        Error::NewerVersion { .. } => (
            "백업을 마치지 못했습니다",
            "이 프로그램의 더 새로운 버전이 만든 백업 파일이 있습니다. 최신 버전으로 열어 주세요."
                .into(),
        ),
        _ => (
            "백업을 마치지 못했습니다",
            format!("{} {}", reason(error), retry.unwrap_or(RETRY)),
        ),
    };
    let move_copy = matches!(error, Error::DamagedBackup | Error::ForeignDatabase);
    let steps = if move_copy {
        vec![
            OPEN_FOLDER_STEP,
            "meta-backup.db를 다른 폴더로 옮깁니다. 지우지 마세요.",
            "이 알림의 [다시 백업하기]를 누릅니다.",
        ]
    } else {
        vec![]
    };
    Message {
        title,
        body: vec![body],
        steps,
        open_folder: move_copy || retry.is_some(),
    }
}

const RETRY: &str = "잠시 뒤에 [다시 백업하기]를 눌러 주세요.";

/// 다시 해 보기만 해서는 풀리지 않는 백업 오류에서 데이터 폴더를 열어 먼저 할 일.
fn fix_first(error: &Error) -> Option<&'static str> {
    let no_permission = matches!(error, Error::Io(e) if e.kind() == ErrorKind::PermissionDenied);
    match sqlite_code(error) {
        // 머리말이 깨진 파일도 읽기 전용이라는 오류를 낸다.
        Some(READ_ONLY) => Some(
            "데이터 폴더와 meta-backup.db가 읽기 전용이면 읽기 전용을 푼 뒤 [다시 백업하기]를 눌러 주세요. 읽기 전용이 아닌데도 이 안내가 계속 나오면 백업 파일이 손상되었을 수 있습니다. 데이터 폴더의 파일은 옮기거나 지우지 말고 그대로 두세요.",
        ),
        Some(PERMISSION | CANT_OPEN) => Some(ASK_PERMISSION),
        _ if no_permission => Some(ASK_PERMISSION),
        _ => None,
    }
}

const ASK_PERMISSION: &str =
    "데이터 폴더와 meta-backup.db를 읽고 쓸 권한이 있는지 확인한 뒤 [다시 백업하기]를 눌러 주세요.";

/// 머리말이 깨진 DB도 읽기 전용이라는 오류를 낸다.
const NOT_READ_ONLY: &str = "읽기 전용이 아닌데도 이 안내가 계속 나오면 meta.db가 손상되었을 수 있습니다. 데이터 폴더의 파일은 옮기거나 지우지 말고 그대로 두세요.";

pub fn scan_done(cancelled_late: bool) -> Told {
    Told::done(if cancelled_late {
        "취소하기 전에 이미 파일 목록 업데이트를 마쳤습니다."
    } else {
        "파일 목록을 업데이트했습니다."
    })
}

pub fn folder_removed() -> Told {
    Told::done("폴더의 등록을 해제했습니다.")
}

/// 폴더를 고르거나 등록하지 못했을 때.
pub fn add_failed(error: &Error) -> Told {
    match error {
        Error::Overlaps(path) => Told {
            path: Some(path.clone()),
            ..Told::failed("이미 등록한 폴더와 겹칩니다:")
        },
        _ => Told::failed(format!(
            "폴더를 추가하지 못했습니다. ({})",
            place_reason(error)
        )),
    }
}

/// 폴더 선택 창을 띄우지 못했을 때. 고른 폴더나 파일 시스템의 문제가 아니다.
pub fn pick_failed(error: &io::Error) -> Told {
    Told::failed(match error.kind() {
        ErrorKind::Unsupported => "폴더 추가는 Windows에서만 됩니다.".into(),
        _ => format!("폴더 선택 창을 열지 못했습니다.{}", code_text(error)),
    })
}

/// 폴더를 추가하거나 뺀 것은 DB에 반영했지만 바뀐 목록을 읽지 못했을 때.
pub fn reload_failed(error: &Error) -> Told {
    Told::failed(format!(
        "폴더 목록은 바꿨지만 바뀐 목록을 읽지 못했습니다. 앱을 닫고 다시 켜면 보입니다. ({})",
        reason(error)
    ))
}

pub fn remove_failed(error: &Error) -> Told {
    Told::failed(match error {
        Error::RootNotFound(_) => "폴더 목록이 바뀌었습니다. 목록을 다시 확인해 주세요.".into(),
        _ => format!("폴더의 등록을 해제하지 못했습니다. ({})", reason(error)),
    })
}

/// 취소했거나 실패해서 DB에 반영하지 않았을 때.
pub fn scan_failed(error: &Error) -> Told {
    match error {
        Error::Cancelled => {
            Told::done("파일 목록 업데이트를 취소했습니다. 목록은 바뀌지 않았습니다.")
        }
        _ => Told::failed(format!(
            "파일 목록을 업데이트하지 못했습니다. 목록은 바뀌지 않았습니다. ({})",
            reason(error)
        )),
    }
}

/// 켠 뒤의 작업이 패닉했을 때.
pub fn job_crashed() -> Told {
    Told::failed(
        "예상하지 못한 오류로 작업을 마치지 못했습니다. 앱을 닫고 다시 켠 뒤 다시 해 주세요.",
    )
}

/// 폴더와 항목마다 세므로 안쪽 폴더는 두 번 센다. 그래서 정확한 수라고 하지 않는다.
pub fn scan_count(count: u64) -> String {
    format!("항목 약 {}개를 확인했습니다.", number(count))
}

/// 확인하지 못한 곳이 있을 때.
pub fn unseen(count: usize) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "확인하지 못한 곳이 {}곳 있습니다. 이곳의 파일은 이전 목록 그대로 둡니다.",
            number(count as u64)
        )
    })
}

/// 사용자가 직접 확인할 파일이 있을 때. DB에 남지 않아 다음 훑기에서는 나오지 않는다.
pub fn unsure(count: usize) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "파일 {}개는 태그와 메모가 다른 파일의 것일 수 있습니다. 직접 확인해 주세요. 이 목록은 파일 목록을 다시 업데이트하거나 앱을 끄면 사라집니다.",
            number(count as u64)
        )
    })
}

/// 폴더나 파일을 확인하지 못한 이유.
pub fn place_reason(error: &Error) -> String {
    match error {
        Error::OnlineOnlyFolder => "온라인 전용 폴더라서 들어가지 않았습니다.".into(),
        Error::NonUnicodePath => "이름에 유니코드로 나타낼 수 없는 글자가 있습니다.".into(),
        Error::Io(e) if e.kind() == ErrorKind::NotFound => match e.raw_os_error() {
            Some(_) => "찾을 수 없습니다. 드라이브가 연결되어 있는지 확인하세요.".into(),
            // 등록한 폴더가 비어 있다고 훑기가 스스로 낸 오류에는 운영체제의 번호가 없다.
            None => "폴더가 비어 있습니다. 드라이브가 연결되어 있는지 확인하세요.".into(),
        },
        _ => reason(error),
    }
}

pub fn search_failed(error: &Error) -> Told {
    Told::failed(format!("찾지 못했습니다. ({})", reason(error)))
}

/// 번호로 파일의 경로를 찾지 못했을 때.
pub fn lookup_failed(error: &Error) -> Told {
    match error {
        Error::FileNotFound(_) => Told::failed(LIST_CHANGED),
        _ => Told::failed(format!("파일을 열지 못했습니다. ({})", reason(error))),
    }
}

/// 파일의 정보와 태그, 메모를 읽지 못했을 때.
pub fn details_failed(error: &Error) -> Told {
    match error {
        Error::FileNotFound(_) => Told::failed(LIST_CHANGED),
        _ => Told::failed(format!(
            "태그와 메모를 읽지 못했습니다. ({})",
            reason(error)
        )),
    }
}

/// 검색 결과를 좁힐 태그의 목록을 읽지 못했을 때.
pub fn tags_failed(error: &Error) -> Told {
    Told::failed(format!("태그를 읽지 못했습니다. ({})", reason(error)))
}

/// 메모가 한도를 넘었을 때. `length`는 한도와 같이 UTF-16으로 센 길이다.
pub fn memo_too_long(length: usize) -> String {
    format!(
        "메모는 10,000자까지 쓸 수 있어 저장하지 않았습니다. 지금은 {}자입니다.",
        number(length as u64)
    )
}

/// 노트의 본문이 한도를 넘었을 때. 세는 방법은 메모와 같다.
pub fn note_too_long(length: usize) -> String {
    format!(
        "노트는 100,000자까지 쓸 수 있어 저장하지 않았습니다. 지금은 {}자입니다.",
        number(length as u64)
    )
}

/// 정리용 폴더를 지우기 전에 함께 지워지는 것과 남는 것을 알리는 말.
pub fn delete_folder_detail(size: FolderSize) -> Vec<String> {
    let parts: Vec<_> = [
        ("하위 폴더", size.folders),
        ("노트", size.notes),
        ("파일 연결", size.files),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| format!("{name} {}개", number(count.into())))
    .collect();
    let mut lines = Vec::new();
    if !parts.is_empty() {
        lines.push(format!(
            "이 폴더에 든 {}도 함께 지워집니다.",
            parts.join(", ")
        ));
    }
    if size.notes_elsewhere > 0 {
        lines.push(format!(
            "이 폴더에 든 노트 {}개는 다른 폴더에도 있어서 그 폴더에 그대로 남습니다.",
            number(size.notes_elsewhere.into())
        ));
    }
    if lines.is_empty() {
        lines.push("이 폴더는 비어 있습니다.".into());
    }
    lines.push("원본 파일은 지워지지 않고, 그 파일에 단 태그와 메모도 남습니다.".into());
    lines.push("지운 폴더와 노트는 여기서 되돌릴 수 없습니다.".into());
    lines
}

/// 폴더에서 노트를 지우기 전에 알리는 말. `others`는 이 노트가 있는 다른 폴더의 수다.
pub fn delete_note_detail(others: u32) -> Vec<String> {
    if others == 0 {
        return vec![
            "노트의 제목과 본문이 지워집니다. 지운 노트는 여기서 되돌릴 수 없습니다.".into(),
            "아직 저장하지 않은 글도 사라집니다.".into(),
        ];
    }
    vec![
        format!(
            "이 폴더에서만 없어집니다. 다른 폴더 {}곳에 있는 같은 노트는 그대로 남습니다.",
            number(others.into())
        ),
        "아직 저장하지 않은 글은 사라집니다.".into(),
    ]
}

/// 창에 놓은 파일을 정리용 폴더에 넣은 뒤. `added`는 새로 넣은 수, `total`은 놓은 수다.
pub fn linked(added: usize, total: usize) -> String {
    if added == 0 {
        return "이미 모두 들어 있어 새로 넣은 파일이 없습니다.".into();
    }
    let rest = match added < total {
        true => " 나머지는 이미 들어 있습니다.",
        false => "",
    };
    format!(
        "파일 {}개를 넣었습니다.{rest} 원본은 옮기지 않았습니다.",
        number(added as u64)
    )
}

/// '노트 1개와 파일 3개'처럼 0개인 것은 빼고 적는다. 모두 '개'로 끝나므로 뒤에 '를', '는'을
/// 붙일 수 있다.
fn listed(counts: &Counts) -> String {
    let parts: Vec<_> = [
        ("폴더", counts.folders),
        ("노트", counts.notes),
        ("파일", counts.files),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| format!("{name} {}개", number(count as u64)))
    .collect();
    parts.join(if parts.len() == 2 { "와 " } else { ", " })
}

/// 노트와 파일을 다른 폴더에도 둔 뒤.
pub fn copied(placed: &Placed) -> String {
    let (added, already) = (&placed.added, &placed.already);
    if *added == Counts::default() {
        return ALREADY_HERE.into();
    }
    let mut text = format!("{}를 복사했습니다.", listed(added));
    if *already != Counts::default() {
        text += &format!(" {}는 이미 있어서 그대로 두었습니다.", listed(already));
    }
    if added.notes > 0 {
        text += " 같은 노트라서 어느 폴더에서 고쳐도 함께 바뀝니다.";
    }
    if added.files > 0 {
        text += " 원본 파일은 제자리에 있고, 태그와 메모는 어느 폴더에서 고쳐도 함께 바뀝니다.";
    }
    text
}

/// 항목을 다른 곳으로 옮긴 뒤.
pub fn moved(placed: &Placed) -> String {
    let (added, already) = (&placed.added, &placed.already);
    let mut parts = vec![];
    if *added != Counts::default() {
        parts.push(format!("{}를 옮겼습니다.", listed(added)));
    }
    if *already != Counts::default() {
        parts.push(format!(
            "{}는 이미 있어서 원래 폴더에서만 뺐습니다.",
            listed(already)
        ));
    }
    if added.files + already.files > 0 {
        parts.push("원본 파일은 제자리에 있습니다.".into());
    }
    parts.join(" ")
}

/// 복사하거나 옮기지 못한 이유. 여럿을 골랐으면 일부만 되었다고 오해하지 않게 한다.
pub fn nothing_done(moving: bool, items: usize, reason: String) -> String {
    match (items, moving) {
        (..=1, _) => reason,
        (_, true) => format!("아무것도 옮기지 않았습니다. {reason}"),
        (_, false) => format!("아무것도 복사하지 않았습니다. {reason}"),
    }
}

/// 옮겼거나 이름을 바꾼 것 같은 파일의 수. `shown`개만 목록에 있다. 없으면 알리지 않는다.
pub fn moved_files(total: usize, shown: usize) -> Option<String> {
    let first = match total > shown {
        true => format!(" 먼저 {}개를 보여 줍니다.", number(shown as u64)),
        false => String::new(),
    };
    let total = (total > 0).then(|| number(total as u64))?;
    Some(format!(
        "옮겼거나 이름을 바꾼 것 같은 파일이 {total}개 있습니다.{first}"
    ))
}

/// 사라진 파일의 후보가 무엇이 같은지.
pub fn matched(kind: Match) -> &'static str {
    match kind {
        Match::Same => "이름, 크기, 수정한 날짜가 같습니다.",
        Match::Renamed => "이름은 다르지만 크기와 수정한 날짜가 같습니다.",
        Match::NameOnly => "확실하지 않습니다. 이름만 같습니다.",
    }
}

pub fn relinked(files: usize) -> String {
    format!(
        "파일 {}개를 새 위치와 이었습니다. 태그와 메모, 폴더 자리는 그대로입니다.",
        number(files as u64)
    )
}

pub const NOT_SAME: &str = "다른 파일로 기억했습니다. 이 짝은 다시 묻지 않습니다.";

/// 정리용 폴더나 노트를 읽지 못했을 때.
pub fn tidy_failed(error: &Error) -> Told {
    match error {
        Error::FolderNotFound(_) => Told::failed(FOLDER_GONE),
        Error::NoteNotFound(_) => Told::failed(NOTE_GONE),
        Error::RootNotFound(_) => Told::failed(NOT_REGISTERED),
        Error::FileNotFound(_) => Told::failed(LIST_CHANGED),
        _ => Told::failed(format!(
            "폴더와 노트를 읽지 못했습니다. ({})",
            reason(error)
        )),
    }
}

/// 태그, 메모, 정리용 폴더, 노트를 저장하지 못했을 때.
pub fn edit_failed(error: &Error) -> Told {
    match error {
        Error::InvalidTagName => Told::failed(BAD_TAG),
        Error::MemoChanged => Told::failed(MEMO_CHANGED),
        Error::InvalidName => Told::failed(BAD_NAME),
        Error::NoteChanged => Told::failed(NOTE_CHANGED),
        Error::FolderNotFound(_) => Told::failed(FOLDER_GONE),
        Error::NoteNotFound(_) => Told::failed(NOTE_GONE),
        Error::FileNotFound(_) => Told::failed(LIST_CHANGED),
        Error::FolderIntoItself => Told::failed(INTO_ITSELF),
        Error::CannotCopyFolder => Told::failed(NO_FOLDER_COPY),
        Error::OnlyFoldersAtTop => Told::failed(ONLY_FOLDERS_AT_TOP),
        // 아래 세 가지는 끌어다 놓은 파일을 넣을 때만 난다.
        Error::NotAFile => Told::failed(ONLY_FILES),
        Error::NonUnicodePath | Error::NotAbsolute => Told::failed(BAD_PATH),
        Error::Io(e) if e.kind() == ErrorKind::NotFound => Told::failed(DROPPED_MISSING),
        Error::Io(_) => Told::failed(format!(
            "확인하지 못한 파일이 있어 아무것도 넣지 않았습니다. ({})",
            reason(error)
        )),
        _ if matches!(sqlite_code(error), Some(BUSY | LOCKED | PROTOCOL)) => {
            Told::failed(EDIT_BUSY)
        }
        _ => Told::failed(format!(
            "저장하지 못했습니다. 잠시 뒤에 다시 해 주세요. ({})",
            reason(error)
        )),
    }
}

/// 다시 백업해 봤지만 되지 않았을 때. 이유는 위쪽 알림에 있다.
pub fn still_no_backup() -> Told {
    Told::failed("이번에도 백업하지 못했습니다. 위쪽 알림을 확인해 주세요.")
}

/// 백업을 시작하지도 못했을 때.
pub fn retry_failed(error: &Error) -> Told {
    Told::failed(format!("백업하지 못했습니다. ({})", reason(error)))
}

/// 찾은 파일의 수.
pub fn found(total: usize, shown: usize) -> String {
    match total == shown {
        true => format!("파일 {}개", number(total as u64)),
        false => format!(
            "{}개 중 {}개 표시",
            number(total as u64),
            number(shown as u64)
        ),
    }
}

/// 맞는 파일이 없을 때. `query`가 비었으면 등록한 폴더에 파일이 없는 것이다.
pub fn none_found(query: &str, scanning: bool) -> String {
    match query.trim() {
        "" if scanning => NO_FILES_YET.into(),
        "" => NO_FILES.into(),
        // 앞뒤의 글자는 검색어의 글자 방향이 문장에 섞이지 않게 한다.
        query => format!(
            "'\u{2068}{query}\u{2069}'에 맞는 파일이 없습니다. 띄어 쓴 단어가 모두 들어 있는 파일만 나옵니다."
        ),
    }
}

/// 고른 태그로 좁힌 결과가 없을 때.
pub fn none_tagged(query: &str) -> String {
    match query.trim() {
        "" => "고른 태그가 모두 달린 파일이 없습니다.".into(),
        query => {
            format!("'\u{2068}{query}\u{2069}'에 맞으면서 고른 태그가 모두 달린 파일이 없습니다.")
        }
    }
}

pub fn more(count: usize) -> String {
    format!("{count}개 더 보기")
}

/// 1,024배마다 단위를 바꾼 크기. 10보다 작으면 소수점 아래 한 자리까지 보인다.
pub fn size(bytes: i64) -> String {
    let bytes = u64::try_from(bytes).unwrap_or(0);
    if bytes < 1024 {
        return format!("{bytes}바이트");
    }
    let mut unit = 1024;
    let mut names = ["KB", "MB", "GB", "TB"].into_iter();
    let mut name = names.next().unwrap_or_default();
    for larger in names {
        // 반올림해서 1,024가 되면 다음 단위로 보인다.
        if bytes < unit * 1024 - unit / 2 {
            break;
        }
        (unit, name) = (unit * 1024, larger);
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(unit / 2)) / u128::from(unit);
    match tenths < 100 {
        true => format!("{}.{}{name}", tenths / 10, tenths % 10),
        false => format!("{}{name}", number((bytes + unit / 2) / unit)),
    }
}

// Windows의 오류 번호.
pub const USER_CANCELLED: i32 = 1223;
const ACCESS_DENIED: i32 = 5;
const NO_ASSOCIATION: i32 = 1155;
/// 파일, 폴더, 드라이브, 서버를 찾을 수 없다는 오류.
const NOT_THERE: [i32; 9] = [2, 3, 15, 21, 53, 64, 67, 1203, 1231];

/// 확장된 길이가 아닌 Windows 경로의 한도. 끝에 붙는 0까지 센다.
const MAX_PATH: usize = 260;

/// Windows의 오류 번호. COM이 `0x8007`을 앞에 붙인 것이면 뗀다.
pub fn windows_code(error: &io::Error) -> Option<i32> {
    let code = error.raw_os_error()?;
    let is_wrapped = code.cast_unsigned() >> 16 == 0x8007;
    Some(if is_wrapped { code & 0xffff } else { code })
}

fn code_text(error: &io::Error) -> String {
    match windows_code(error) {
        // COM의 나머지 오류는 음수라서 16진수로 적어야 찾아볼 수 있다.
        Some(code) if code < 0 => format!(" (Windows 오류 번호 {code:#x})"),
        Some(code) => format!(" (Windows 오류 번호 {code})"),
        None => String::new(),
    }
}

/// 파일이 있는지 보거나 여는 데 실패했을 때.
pub fn file_failed(error: &io::Error) -> String {
    let (kind, code) = (error.kind(), windows_code(error));
    let is = |known: i32| code == Some(known);
    if is(NO_ASSOCIATION) {
        NO_PROGRAM.into()
    } else if is(ACCESS_DENIED) || kind == ErrorKind::PermissionDenied {
        FILE_FORBIDDEN.into()
    } else if NOT_THERE.into_iter().any(is) || kind == ErrorKind::NotFound {
        FILE_MISSING.into()
    } else {
        format!("파일을 열지 못했습니다.{}", code_text(error))
    }
}

/// Windows가 `path`를 열지 못했을 때. 이 앞에서 파일이 있는 것은 확인했다.
pub fn shell_failed(error: &io::Error, path: &str) -> String {
    let text = file_failed(error);
    // 긴 경로는 Windows가 여러 가지 오류로 거부한다.
    let is_known = text == NO_PROGRAM || text == FILE_FORBIDDEN;
    match !is_known && path.encode_utf16().count() >= MAX_PATH {
        true => PATH_TOO_LONG.into(),
        false => text,
    }
}

/// 세 자리마다 쉼표를 넣은 수.
pub fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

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
            Some(READ_ONLY) => "데이터 폴더의 파일에 쓸 수 없습니다.",
            Some(CANT_OPEN) => "파일을 열 수 없습니다.",
            Some(FULL) => "디스크에 남은 공간이 없습니다.",
            Some(code) => return format!("DB 오류가 났습니다(오류 번호 {code})."),
            None => "DB의 내용을 읽지 못했습니다.",
        },
        Error::BackupIo(_) => "백업 파일을 읽거나 쓰지 못했습니다.",
        Error::NoCopyBeforeUpgrade(cause) => return reason(cause),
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

/// 파일의 내용과 상관없는 오류. `backup::daily`가 어느 파일의 것인지 구별하지 않고 그대로
/// 내는 것과 같다. 디스크 오류(`IO`)는 구별해서 내므로 여기에 없다. 지금 DB의 것이면
/// DB를 읽지 못한 것이다.
pub const NOT_CONTENT: [i32; 8] = [
    PERMISSION, BUSY, LOCKED, NO_MEMORY, READ_ONLY, FULL, CANT_OPEN, PROTOCOL,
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
            Error::NotAFile,
            Error::FolderNotFound(1),
            Error::NoteNotFound(1),
            Error::FolderIntoItself,
            Error::CannotCopyFolder,
            Error::OnlyFoldersAtTop,
            Error::InvalidName,
            Error::NoteChanged,
            Error::BackupIsDatabase,
            Error::DamagedDatabase,
            Error::DamagedBackup,
            Error::BackupIo(io::Error::other("english").into()),
            Error::NoBackup,
            Error::NoCopyBeforeUpgrade(Box::new(Error::Io(io::Error::other("english")))),
            Error::NoCopyBeforeUpgrade(Box::new(Error::DamagedBackup)),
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
                | Error::NotAFile
                | Error::FolderNotFound(_)
                | Error::NoteNotFound(_)
                | Error::FolderIntoItself
                | Error::CannotCopyFolder
                | Error::OnlyFoldersAtTop
                | Error::InvalidName
                | Error::NoteChanged
                | Error::BackupIsDatabase
                | Error::DamagedDatabase
                | Error::DamagedBackup
                | Error::BackupIo(_)
                | Error::NoBackup
                | Error::NoCopyBeforeUpgrade(_)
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
                // 디스크 오류는 손상이 아니라 잠깐 읽지 못한 것일 수 있다.
                let moves = has_backup && sqlite_code(&error) != Some(IO);
                assert_eq!(!m.steps.is_empty(), moves, "{error:?}: {m:?}");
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

    /// 왜 멈췄는지와, 정리한 내용은 그대로라는 것을 알 수 있어야 한다.
    #[test]
    fn missing_copy_before_an_upgrade_is_explained() {
        let full = Error::Io(ErrorKind::StorageFull.into());
        let m = open_failed(&Error::NoCopyBeforeUpgrade(Box::new(full)), true);
        let text = all_text(&m);
        for part in [
            "사본을 남기지 못했습니다",
            "디스크에 남은 공간이 없습니다",
            "바꾸지 않았습니다",
            "다시 켜 주세요",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(m.open_folder);
        assert!(!text.contains("다른 프로그램"), "{text}");

        // 접근 거부, 공유 위반, 잠금 위반.
        for code in [5, 32, 33] {
            let held = Error::Io(io::Error::from_raw_os_error(code));
            let m = open_failed(&Error::NoCopyBeforeUpgrade(Box::new(held)), true);
            let text = all_text(&m);
            for part in [
                "다른 프로그램이 파일을 쓰고 있을 수 있으니",
                "잠시 뒤에 다시 켜 주세요",
                "바꾸지 않았습니다",
            ] {
                assert!(text.contains(part), "{part}: {text}");
            }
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
        let m = open_failed(&Error::DamagedDatabase, true);
        let close = m.steps.iter().find(|s| s.contains("앱을 닫습니다"));
        assert!(
            close.unwrap().contains("적어 두거나 사진을 찍은 뒤"),
            "{m:?}"
        );
    }

    /// 백업 파일을 옮긴 뒤에는 앱을 다시 켜지 않고 알림의 단추로 다시 백업한다.
    #[test]
    fn moved_copy_is_backed_up_again_without_closing_the_app() {
        for error in [Error::DamagedBackup, Error::ForeignDatabase] {
            let m = backup_failed(&error);
            assert!(m.steps.last().unwrap().contains("[다시 백업하기]"), "{m:?}");
            let text = all_text(&m);
            assert!(!text.contains("닫") && !text.contains("다시 켭"), "{text}");
        }
    }

    fn read_only() -> Error {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA query_only = 1; CREATE TABLE t (a)")
            .unwrap_err()
            .into()
    }

    #[test]
    fn read_only_or_forbidden_backup_is_fixed_first() {
        let m = backup_failed(&read_only());
        assert!(all_text(&m).contains("읽기 전용을 푼 뒤"), "{m:?}");
        assert!(m.open_folder);
        let m = backup_failed(&Error::Io(ErrorKind::PermissionDenied.into()));
        assert!(all_text(&m).contains("권한이 있는지 확인한 뒤"), "{m:?}");
        assert!(m.open_folder);
        // 폴더를 열어도 할 일이 없으면 단추를 내지 않는다.
        assert!(!backup_failed(&Error::Io(ErrorKind::StorageFull.into())).open_folder);
        let (lost, total) = (3, 4);
        let unmarked = backup_outcome(Outcome::KeptUnmarked { lost, total });
        assert!(unmarked.unwrap().open_folder);
        let kept = backup_outcome(Outcome::Kept { lost, total });
        assert!(!kept.unwrap().open_folder);
    }

    /// 머리말이 깨져도 읽기 전용이라는 오류가 난다. 읽기 전용이라고 단정하지 않는다.
    #[test]
    fn read_only_error_may_be_damage_and_nothing_is_moved() {
        for m in [open_failed(&read_only(), true), backup_failed(&read_only())] {
            let text = all_text(&m);
            assert!(!text.contains("읽기 전용입니다"), "{text}");
            assert!(text.contains("읽기 전용이 아닌데도"), "{text}");
            assert!(text.contains("손상되었을 수"), "{text}");
            assert!(text.contains("옮기거나 지우지 말고"), "{text}");
            assert!(m.steps.is_empty() && m.open_folder, "{m:?}");
        }
    }

    #[test]
    fn every_job_error_has_korean_text() {
        for error in every_error() {
            for told in [
                add_failed(&error),
                remove_failed(&error),
                scan_failed(&error),
                reload_failed(&error),
                search_failed(&error),
                lookup_failed(&error),
                details_failed(&error),
                edit_failed(&error),
                tidy_failed(&error),
                tags_failed(&error),
                retry_failed(&error),
                choice_failed(&error),
                restore_failed(&error),
                replace_failed(&error),
                Told::failed(place_reason(&error)),
            ] {
                assert!(has_korean(&told.text), "{error:?}: {told:?}");
                assert!(!told.text.contains("english"), "{told:?}");
                assert!(!told.text.contains("no_such_table"), "{told:?}");
            }
        }
        assert!(!scan_failed(&Error::Cancelled).failed);
        // DB에는 이미 반영했으므로 추가하거나 빼지 못했다고 하지 않는다.
        for error in every_error() {
            let text = reload_failed(&error).text;
            assert!(text.starts_with("폴더 목록은 바꿨지만"), "{text}");
        }
    }

    #[test]
    fn failed_picker_is_not_a_file_system_error() {
        let told = pick_failed(&io::Error::from_raw_os_error(0x8007_0008_u32.cast_signed()));
        assert_eq!(
            told.text,
            "폴더 선택 창을 열지 못했습니다. (Windows 오류 번호 8)"
        );
        let told = pick_failed(&io::Error::from_raw_os_error(0x8000_4005_u32.cast_signed()));
        assert!(told.text.ends_with("0x80004005)"), "{told:?}");
        let told = pick_failed(&io::Error::other("english"));
        assert_eq!(told.text, "폴더 선택 창을 열지 못했습니다.");
        assert!(told.failed);
        let told = pick_failed(&ErrorKind::Unsupported.into());
        assert!(told.text.contains("Windows에서만"), "{told:?}");
    }

    #[test]
    fn missing_file_is_explained() {
        for code in NOT_THERE {
            let wrapped = code | 0x8007_0000_u32.cast_signed();
            for code in [code, wrapped] {
                let error = io::Error::from_raw_os_error(code);
                assert_eq!(file_failed(&error), FILE_MISSING, "{code}");
            }
        }
        assert_eq!(file_failed(&ErrorKind::NotFound.into()), FILE_MISSING);
        for part in ["찾을 수 없습니다", "드라이브", "[파일 목록 업데이트]"] {
            assert!(FILE_MISSING.contains(part), "{part}");
        }
        assert_eq!(lookup_failed(&Error::FileNotFound(1)).text, LIST_CHANGED);
    }

    #[test]
    fn why_windows_did_not_open_is_explained() {
        let short = r"C:\a.pdf";
        // 끝에 붙는 0까지 260자가 한도다. UTF-16으로 센다.
        let fits = format!(r"C:\{}.pdf", "가".repeat(252));
        let long = format!(r"C:\{}.pdf", "가".repeat(253));
        assert_eq!(fits.encode_utf16().count(), MAX_PATH - 1);
        let failed = |code, path| shell_failed(&io::Error::from_raw_os_error(code), path);
        for (code, text) in [
            (ACCESS_DENIED, FILE_FORBIDDEN),
            (NO_ASSOCIATION, NO_PROGRAM),
        ] {
            for path in [short, &fits, &long] {
                assert_eq!(failed(code, path), text);
            }
        }
        assert_eq!(failed(2, short), FILE_MISSING);
        assert_eq!(
            failed(32, short),
            "파일을 열지 못했습니다. (Windows 오류 번호 32)"
        );
        for code in [2, 32] {
            assert_ne!(failed(code, &fits), PATH_TOO_LONG);
            assert_eq!(failed(code, &long), PATH_TOO_LONG);
        }
    }

    #[test]
    fn sizes_are_easy_to_read() {
        for (bytes, text) in [
            (-1, "0바이트"),
            (0, "0바이트"),
            (1023, "1023바이트"),
            (1024, "1.0KB"),
            (1536, "1.5KB"),
            (10_188, "9.9KB"),
            (10_189, "10KB"),
            (1_048_063, "1,023KB"),
            (1_048_064, "1.0MB"),
            (5 << 30, "5.0GB"),
            (3 << 50, "3,072TB"),
            (i64::MAX, "8,388,608TB"),
        ] {
            assert_eq!(size(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn found_files_are_counted() {
        assert_eq!(found(1_234, 1_234), "파일 1,234개");
        assert_eq!(found(1_234, 100), "1,234개 중 100개 표시");
        assert!(none_found(" 계약 ", false).starts_with("'\u{2068}계약\u{2069}'에"));
        assert_eq!(none_found(" ", false), NO_FILES);
        assert_eq!(none_found("", true), NO_FILES_YET);
        assert!(none_tagged(" 계약 ").starts_with("'\u{2068}계약\u{2069}'에"));
        assert!(none_tagged(" ").starts_with("고른 태그가 모두"));
    }

    /// 메모, 폴더, 노트도 태그와 똑같이 막히므로 이유에 모두 적는다.
    #[test]
    fn edit_refusals_name_everything_that_is_blocked() {
        for text in [EDIT_CHECKING, EDIT_UNDECIDED, EDIT_NO_BACKUP] {
            assert!(
                text.contains("태그, 메모, 이름, 폴더, 노트를 고칠 수"),
                "{text}"
            );
        }
        let changed = edit_failed(&Error::MemoChanged).text;
        assert!(changed.contains("덮어쓰지 않았습니다"), "{changed}");
        assert!(changed.contains("복사"), "{changed}");
    }

    /// 켠 뒤의 오류도 손상되었다고 확인했고 백업이 있을 때만 DB를 옮기게 한다.
    #[test]
    fn db_is_moved_while_running_only_when_damaged() {
        for error in every_error() {
            for has_backup in [true, false] {
                let m = db_failed(&error, has_backup);
                let moves = error.is_damaged_db() && has_backup;
                assert_eq!(!m.steps.is_empty(), moves, "{error:?}: {m:?}");
                if !moves {
                    assert!(all_text(&m).contains("옮기거나 지우지"), "{m:?}");
                }
            }
        }
    }

    #[test]
    fn empty_folder_is_told_apart_from_a_missing_one() {
        let empty = io::Error::new(ErrorKind::NotFound, "비었다");
        assert!(place_reason(&empty.into()).contains("비어 있습니다"));
        // 유닉스와 Windows에서 모두 2번이 없는 파일이다.
        let missing = io::Error::from_raw_os_error(2);
        assert!(place_reason(&missing.into()).contains("찾을 수 없습니다"));
    }

    #[test]
    fn counts_have_commas_and_zero_says_nothing() {
        for (value, text) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1,000"),
            (12_345, "12,345"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(number(value), text);
        }
        assert_eq!((unseen(0), unsure(0)), (None, None));
        assert!(unseen(1).unwrap().contains(" 1곳"));
        assert!(unsure(1_000).unwrap().contains(" 1,000개"));
    }

    #[test]
    fn deleting_a_folder_tells_what_goes_and_what_stays() {
        let detail = |folders, files, notes| {
            delete_folder_detail(FolderSize {
                folders,
                files,
                notes,
                notes_elsewhere: 0,
            })
        };
        assert_eq!(
            detail(1_234, 3, 2)[0],
            "이 폴더에 든 하위 폴더 1,234개, 노트 2개, 파일 연결 3개도 함께 지워집니다."
        );
        assert_eq!(
            detail(0, 0, 1)[0],
            "이 폴더에 든 노트 1개도 함께 지워집니다."
        );
        assert_eq!(detail(0, 0, 0)[0], "이 폴더는 비어 있습니다.");
        for lines in [detail(1, 1, 1), detail(0, 0, 0)] {
            let text = lines.join(" ");
            for part in ["원본 파일은 지워지지 않고", "태그와 메모도 남습니다"]
            {
                assert!(text.contains(part), "{part}: {text}");
            }
        }
        let changed = edit_failed(&Error::NoteChanged).text;
        assert!(changed.contains("덮어쓰지 않았습니다"), "{changed}");
        assert!(changed.contains("복사"), "{changed}");
    }

    /// 다른 폴더에도 있는 노트는 지워진다고 하지 않는다.
    #[test]
    fn notes_that_stay_elsewhere_are_told_apart() {
        let detail = |notes, notes_elsewhere| {
            delete_folder_detail(FolderSize {
                folders: 0,
                files: 0,
                notes,
                notes_elsewhere,
            })
        };
        let stays = "이 폴더에 든 노트 1,234개는 다른 폴더에도 있어서 그 폴더에 그대로 남습니다.";
        assert_eq!(detail(0, 1_234)[0], stays);
        let both = detail(2, 1_234);
        assert_eq!(both[0], "이 폴더에 든 노트 2개도 함께 지워집니다.");
        assert_eq!(both[1], stays);
        for lines in [detail(0, 1), detail(2, 1)] {
            assert!(!lines.concat().contains("비어"), "{lines:?}");
        }

        let (last, shared) = (delete_note_detail(0), delete_note_detail(2));
        assert!(last[0].contains("제목과 본문이 지워집니다"), "{last:?}");
        assert!(last[0].contains("되돌릴 수 없습니다"), "{last:?}");
        assert!(shared[0].contains("이 폴더에서만"), "{shared:?}");
        assert!(shared[0].contains("다른 폴더 2곳"), "{shared:?}");
        assert!(!shared.concat().contains("지워집니다"), "{shared:?}");
        for lines in [last, shared] {
            assert!(lines[1].contains("저장하지 않은 글"), "{lines:?}");
        }
        assert!(NOTE_TAKEN_OUT.contains("다른 폴더에 있는 같은 노트는 그대로"));
    }

    /// 단추 이름이 [삭제]여도 원본을 지웠다고 오해하지 않게 한다.
    #[test]
    fn taking_a_file_out_says_the_original_stays() {
        assert!(UNLINKED.contains("이 폴더에서 삭제"), "{UNLINKED}");
        assert!(UNLINKED.contains("원본 파일"), "{UNLINKED}");
        assert!(UNLINKED.ends_with("그대로입니다."), "{UNLINKED}");
    }

    /// 새로 넣은 수만 말하고, 넣지 못했으면 아무것도 넣지 않았다고 한다.
    #[test]
    fn dropped_files_are_told_as_they_are() {
        let all = linked(1_234, 1_234);
        assert!(all.starts_with("파일 1,234개를 넣었습니다."), "{all}");
        assert!(all.contains("원본은 옮기지 않았습니다"), "{all}");
        let some = linked(2, 5);
        assert!(some.starts_with("파일 2개를 넣었습니다."), "{some}");
        assert!(some.contains("나머지는 이미"), "{some}");
        let none = linked(0, 5);
        assert!(!none.contains("넣었습니다"), "{none}");
        assert!(none.contains("이미"), "{none}");

        for error in [
            Error::NotAFile,
            Error::NonUnicodePath,
            Error::NotAbsolute,
            Error::Io(ErrorKind::NotFound.into()),
            Error::Io(ErrorKind::PermissionDenied.into()),
        ] {
            let told = edit_failed(&error).text;
            assert!(told.contains("아무것도 넣지 않았습니다."), "{told}");
        }
        let folder = edit_failed(&Error::NotAFile).text;
        assert!(folder.starts_with("파일만 넣을 수 있습니다."), "{folder}");
    }

    /// 새로 들어간 것과 이미 있던 것을 섞지 않고, 파일이 있으면 원본은 제자리라고 한다.
    #[test]
    fn placed_items_are_told_as_they_are() {
        let counts = |folders, notes, files| Counts {
            folders,
            notes,
            files,
        };
        let placed = |added, already| Placed { added, already };
        let none = counts(0, 0, 0);
        for (added, text) in [
            (counts(1, 0, 0), "폴더 1개를 옮겼습니다."),
            (counts(1, 2, 0), "폴더 1개와 노트 2개를 옮겼습니다."),
            (
                counts(0, 1, 3),
                "노트 1개와 파일 3개를 옮겼습니다. 원본 파일은 제자리에 있습니다.",
            ),
            (
                counts(1, 2, 1_234),
                "폴더 1개, 노트 2개, 파일 1,234개를 옮겼습니다. 원본 파일은 제자리에 있습니다.",
            ),
        ] {
            assert_eq!(moved(&placed(added, none)), text);
        }
        assert_eq!(
            moved(&placed(counts(0, 1, 0), counts(0, 0, 2))),
            "노트 1개를 옮겼습니다. 파일 2개는 이미 있어서 원래 폴더에서만 뺐습니다. \
             원본 파일은 제자리에 있습니다."
        );
        assert_eq!(
            moved(&placed(none, counts(0, 1, 0))),
            "노트 1개는 이미 있어서 원래 폴더에서만 뺐습니다."
        );

        let note = copied(&placed(counts(0, 1, 0), none));
        assert!(note.starts_with("노트 1개를 복사했습니다."), "{note}");
        assert!(note.contains("같은 노트라서"), "{note}");
        assert!(!note.contains("원본"), "{note}");
        let file = copied(&placed(counts(0, 0, 2), counts(0, 1, 0)));
        assert!(
            file.starts_with("파일 2개를 복사했습니다. 노트 1개는 이미 있어서 그대로 두었습니다."),
            "{file}"
        );
        assert!(file.contains("원본 파일은 제자리에"), "{file}");
        assert!(!file.contains("같은 노트"), "{file}");
        assert_eq!(copied(&placed(none, counts(0, 1, 2))), ALREADY_HERE);

        // 이유가 서로 다르다. 여럿이면 하나도 하지 않았다고 먼저 말한다.
        let reasons = [
            Error::FolderIntoItself,
            Error::CannotCopyFolder,
            Error::OnlyFoldersAtTop,
        ]
        .map(|error| edit_failed(&error).text);
        assert!(reasons[0].contains("자기 자신"), "{reasons:?}");
        assert!(reasons[1].contains("복사할 수 없습니다"), "{reasons:?}");
        assert!(reasons[2].contains("폴더만"), "{reasons:?}");
        assert_eq!(nothing_done(true, 1, "이유".into()), "이유");
        let several = nothing_done(true, 2, "이유".into());
        assert_eq!(several, "아무것도 옮기지 않았습니다. 이유");
        let several = nothing_done(false, 2, "이유".into());
        assert_eq!(several, "아무것도 복사하지 않았습니다. 이유");
    }

    /// 원본 폴더를 등록하지 않아도 쓸 수 있으므로 등록부터 하라고 하지 않는다.
    #[test]
    fn registering_a_folder_is_optional() {
        assert!(NO_FOLDERS.contains("등록하지 않아도"), "{NO_FOLDERS}");
        assert!(!NO_FOLDERS.contains("고르세요"), "{NO_FOLDERS}");
        // 태그나 메모가 없어도 폴더가 있으면 되살리지 않는다.
        let refused = restore_failed(&Error::HasAnnotations).text;
        for part in ["태그", "메모", "폴더", "노트"] {
            assert!(refused.contains(part), "{part}: {refused}");
        }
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

    fn compared(saved: usize, lost: usize, now: usize) -> Choice {
        choice(&Comparison {
            day: Some("2026-12-20".into()),
            saved,
            lost,
            now,
            stamp: String::new(),
        })
    }

    /// 지금 있는 태그와 메모를 지우면서 되살리게 하지 않는다. 막으면 이유와 할 일을 알린다.
    #[test]
    fn restore_is_offered_only_when_nothing_is_lost() {
        let empty = compared(1_234, 1_234, 0).restore;
        assert!(empty.body.concat().contains("1,234개를 되살립니다"));
        assert!(empty.steps.is_empty() && !empty.open_folder);
        let confirm = empty.confirm.unwrap().join(" ");
        for part in [
            "1,234개가 돌아옵니다",
            "폴더와 노트도 백업한 날의 것으로 돌아옵니다",
            "사라지는 것은 없습니다",
            "등록한 폴더는 목록에서 빠지므로",
            "취소할 수 없습니다",
        ] {
            assert!(confirm.contains(part), "{part}: {confirm}");
        }

        let busy = compared(4, 3, 2).restore;
        assert_eq!(busy.confirm, None);
        let text = busy.body.join(" ");
        assert!(text.contains("2개 있어서 여기서는 되살릴 수 없"), "{text}");
        assert!(text.contains("옮겨 둔 파일에만 남습니다"), "{text}");
        assert_eq!(busy.steps, MOVE_DB_STEPS);
        assert!(busy.open_folder);

        let same = compared(4, 0, 4);
        assert_eq!(same.restore.confirm, None);
        assert!(same.restore.steps.is_empty() && !same.restore.open_folder);
        // 메모나 노트의 내용, 폴더의 이름만 다른 것은 잃은 것으로 세지 않으므로, 모두 있다고
        // 하지 않는다.
        let text = same.restore.body.concat();
        assert!(text.contains("없어진 것이 없어서"), "{text}");
        assert!(text.contains("고치기 전의 것이 있지만"), "{text}");
        let about = same.about.concat();
        assert!(about.contains("내용이 다를 수 있습니다"), "{about}");
        for text in [&text, &about] {
            assert!(!text.contains("모두 지금 목록에"), "{text}");
        }
    }

    /// 복사는 됐는데 마무리만 실패했을 수도 있다.
    #[test]
    fn failed_change_does_not_say_nothing_was_done() {
        let error = Error::DamagedBackup;
        for text in [restore_failed(&error).text, replace_failed(&error).text] {
            assert!(text.contains("끝까지 마치지 못했습니다"), "{text}");
            assert!(text.contains(&reason(&error)), "{text}");
        }
    }

    #[test]
    fn replace_tells_what_is_lost() {
        let choice = compared(4, 3, 2);
        assert!(choice.replace.body.concat().contains("3개는 되살릴 수 없"));
        let confirm = choice.replace.confirm.unwrap().join(" ");
        for part in [
            "3개는 사라지고 다시 되살릴 수 없습니다",
            "고치기 전의 것도 사라집니다",
            "2개는 그대로입니다",
            "취소할 수 없습니다",
        ] {
            assert!(confirm.contains(part), "{part}: {confirm}");
        }
        let none = compared(4, 0, 4).replace.confirm.unwrap().join(" ");
        assert!(!none.contains("되살릴 수 없습니다"), "{none}");
        let all = compared(4, 4, 0).replace.confirm.unwrap().join(" ");
        assert!(all.contains("새 백업에도 없습니다"), "{all}");
        assert!(!all.contains("고치기 전"), "{all}");
    }

    /// 사용자가 스스로 지웠을 수도 있으므로 잃었다고 단정하지 않는다.
    #[test]
    fn difference_does_not_say_why() {
        let about = compared(4, 3, 1).about.join(" ");
        for part in ["2026-12-20", "4개", "3개", "1개", "직접 지웠거나"] {
            assert!(about.contains(part), "{part}: {about}");
        }
        let (lost, total) = (3, 4);
        let banner = all_text(&backup_outcome(Outcome::Kept { lost, total }).unwrap());
        assert!(banner.contains("직접 지웠을 때도"), "{banner}");
        assert!(banner.contains("[결정하기]"), "{banner}");
        for text in [&about, &banner] {
            assert!(!text.contains("기능은 아직 없습니다"), "{text}");
            assert!(!text.contains("손상"), "{text}");
            // 무엇을 센 수인지, 직접 지웠다면 무엇을 고르면 되는지 함께 알린다.
            assert!(text.contains(TIDIED), "{text}");
            assert!(text.contains("[지금 상태를 백업으로 삼기]"), "{text}");
            // 묶음마다 따로 보므로 합계로는 절반이 안 될 수 있다.
            assert!(!text.contains("절반"), "{text}");
        }
        let unknown = choice(&Comparison {
            day: None,
            saved: 4,
            lost: 3,
            now: 1,
            stamp: String::new(),
        });
        assert!(unknown.about[0].starts_with("백업에는"), "{unknown:?}");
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
