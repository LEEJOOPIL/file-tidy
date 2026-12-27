use std::{fmt, io};

use rusqlite::ErrorCode;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(io::Error),
    /// 더 새로운 프로그램이 만든 DB.
    NewerVersion {
        found: i64,
        supported: i64,
    },
    /// SQLite 파일이 아니다.
    NotADatabase,
    /// SQLite 파일이지만 이 프로그램의 DB가 아니다.
    ForeignDatabase,
    /// 유니코드로 정확히 나타낼 수 없는 경로.
    NonUnicodePath,
    /// 절대 경로가 아니거나 `..`가 들어 있다.
    NotAbsolute,
    NotADirectory,
    /// 이미 등록된 폴더와 같거나 상위·하위 관계다. 값은 등록된 폴더의 경로.
    Overlaps(String),
    RootNotFound(i64),
    /// 호출한 쪽이 훑기를 취소했다.
    Cancelled,
    /// 온라인 전용 폴더. 목록을 읽으면 내려받기가 시작될 수 있어 들어가지 않았다.
    OnlineOnlyFolder,
    FileNotFound(i64),
    /// 비어 있거나 한 줄로 보일 수 없는 태그 이름.
    InvalidTagName,
    /// 화면이 읽은 뒤에 메모가 바뀌어, 덮어쓰지 않으려고 저장하지 않았다.
    MemoChanged,
    /// 정리용 폴더에 넣을 수 없는 것. 폴더나 링크다.
    NotAFile,
    /// 없는 정리용 폴더.
    FolderNotFound(i64),
    NoteNotFound(i64),
    /// 정리용 폴더를 자기 자신이나 그 하위 폴더로 옮기려 했다.
    FolderIntoItself,
    /// 정리용 폴더는 옮길 수만 있고 복사할 수 없다.
    CannotCopyFolder,
    /// 맨 위에는 폴더만 둘 수 있는데 노트나 파일을 옮기려 했다.
    OnlyFoldersAtTop,
    /// 비어 있거나 한 줄로 보일 수 없는 정리용 폴더 이름이나 노트 제목.
    InvalidName,
    /// 화면이 읽은 뒤에 노트가 바뀌어, 덮어쓰지 않으려고 저장하지 않았다.
    NoteChanged,
    /// 백업 사본으로 지금 쓰는 DB를 가리켰다.
    BackupIsDatabase,
    /// 내용이 손상된 DB나 사본. 손상된 내용으로 성한 쪽을 덮어쓰지 않았다.
    DamagedDatabase,
    /// `backup::daily`가 사본의 내용을 읽거나 쓸 수 없었다. 표가 없거나 글자가 깨진 것도
    /// 든다. 지금 쓰는 DB의 손상이 아니고, 그 DB가 멀쩡하다는 뜻도 아니다.
    DamagedBackup,
    /// `backup::daily`나 `backup::compare`가 사본을 읽거나 쓰다 디스크 오류를 만났다. 지금 쓰는
    /// DB의 오류가 아니다.
    BackupIo(rusqlite::Error),
    NoBackup,
    /// `db::open`이 이전 버전의 DB에 새 표를 더하기 전에 사본을 남기지 못해, DB를 바꾸지 않았다.
    /// 값은 사본을 남기지 못한 이유다.
    NoCopyBeforeUpgrade(Box<Error>),
    /// 지금 DB에 태그나 메모, 정리용 폴더가 있어, 덮어쓰지 않으려고 복구하지 않았다.
    HasAnnotations,
}

impl Error {
    /// DB 파일이 손상되었다는 뜻인지. `DamagedBackup`은 들지 않는다.
    ///
    /// `db::open`, `backup::daily`, `backup::compare`가 낸 오류에만 쓴다. `backup::replace`와
    /// `backup::restore`의 오류는 사본의 손상일 수도 있는데 어느 파일의 것인지 알려 주지 않는다.
    pub fn is_damaged_db(&self) -> bool {
        match self {
            Error::DamagedDatabase | Error::NotADatabase => true,
            Error::Sqlite(e) => matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            ),
            _ => false,
        }
    }
}

impl Error {
    /// 백신이나 암호화 프로그램처럼 다른 프로그램이 파일을 잡고 있어서 났을 수 있는지.
    /// Windows의 접근 거부(5), 공유 위반(32), 잠금 위반(33)이다. 권한이 없을 때도 5가 난다.
    pub fn may_be_in_use(&self) -> bool {
        matches!(self, Error::Io(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "DB 오류: {e}"),
            Error::Io(e) => write!(f, "파일 시스템 오류: {e}"),
            Error::NewerVersion { found, supported } => {
                write!(f, "더 새로운 버전의 DB입니다(DB {found}, 지원 {supported})")
            }
            Error::NotADatabase => write!(f, "DB 파일이 아닙니다"),
            Error::ForeignDatabase => write!(f, "이 프로그램의 DB가 아닙니다"),
            Error::NonUnicodePath => write!(f, "유니코드로 나타낼 수 없는 경로입니다"),
            Error::NotAbsolute => write!(f, "`..`가 없는 절대 경로가 필요합니다"),
            Error::NotADirectory => write!(f, "폴더가 아닙니다"),
            Error::Overlaps(path) => write!(f, "이미 등록된 폴더와 겹칩니다: {path}"),
            Error::RootNotFound(id) => write!(f, "등록된 폴더를 찾을 수 없습니다: {id}"),
            Error::Cancelled => write!(f, "훑기를 취소했습니다"),
            Error::OnlineOnlyFolder => write!(f, "온라인 전용 폴더라서 들어가지 않았습니다"),
            Error::FileNotFound(id) => write!(f, "목록에서 파일을 찾을 수 없습니다: {id}"),
            Error::InvalidTagName => write!(
                f,
                "태그 이름이 비어 있거나 줄바꿈 같은 제어 문자가 들어 있습니다"
            ),
            Error::MemoChanged => {
                write!(f, "다른 곳에서 메모를 먼저 고쳐서 저장하지 않았습니다")
            }
            Error::NotAFile => write!(f, "폴더나 링크는 정리용 폴더에 넣을 수 없습니다"),
            Error::FolderNotFound(id) => write!(f, "정리용 폴더를 찾을 수 없습니다: {id}"),
            Error::NoteNotFound(id) => write!(f, "노트를 찾을 수 없습니다: {id}"),
            Error::FolderIntoItself => {
                write!(f, "폴더를 자기 자신이나 하위 폴더로 옮길 수 없습니다")
            }
            Error::CannotCopyFolder => write!(f, "정리용 폴더는 복사할 수 없습니다"),
            Error::OnlyFoldersAtTop => write!(f, "맨 위에는 폴더만 둘 수 있습니다"),
            Error::InvalidName => write!(
                f,
                "이름이나 제목이 비어 있거나 줄바꿈 같은 제어 문자가 들어 있습니다"
            ),
            Error::NoteChanged => {
                write!(f, "다른 곳에서 노트를 먼저 고쳐서 저장하지 않았습니다")
            }
            Error::BackupIsDatabase => {
                write!(f, "지금 쓰는 DB를 백업 사본으로 쓸 수 없습니다")
            }
            Error::DamagedDatabase => write!(f, "DB가 손상되었습니다"),
            Error::DamagedBackup => write!(f, "백업 사본이 손상되었습니다"),
            Error::BackupIo(e) => write!(f, "백업 사본의 디스크 오류: {e}"),
            Error::NoBackup => write!(f, "백업 사본이 없습니다"),
            Error::NoCopyBeforeUpgrade(e) => {
                write!(f, "새 버전으로 바꾸기 전에 사본을 남기지 못했습니다: {e}")
            }
            Error::HasAnnotations => {
                write!(
                    f,
                    "지금 DB에 태그나 메모, 정리용 폴더가 있어 복구하지 않았습니다"
                )
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Sqlite(e) | Error::BackupIo(e) => Some(e),
            Error::Io(e) => Some(e),
            Error::NoCopyBeforeUpgrade(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}
