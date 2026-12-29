//! 태그와 메모, 정리용 폴더와 노트의 백업. 모두 DB 하나에만 있으므로 하루에 한 번 사본을
//! 남긴다. 아래에서 '항목'은 태그, 메모, 정리용 폴더, 폴더에 든 파일, 노트 하나하나다.
//! 노트와 파일이 어느 폴더에 있는지는 세지 않으므로, 다른 폴더로 옮긴 것은 잃은 것이 아니다.
//! 여러 폴더에 있어도 하나로 센다. 이전 버전의 프로그램이 만든 사본도 그대로 비교하고 되살릴 수
//! 있다. 버전 1의 사본에는 태그와 메모만 있다.

use std::{
    collections::HashSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Row, TransactionBehavior,
    backup::{Backup, StepResult},
    ffi,
    types::ValueRef,
};

use crate::{Error, Result, db};

/// 다른 프로그램이 잡은 파일을 놓을 때까지 쉬는 시간과 횟수. 모두 2초다. 그동안 쓰기 잠금을
/// 잡고 있고 다른 연결은 5초까지만 기다리므로, 사본을 쓰는 시간을 남겨 둔다.
const PAUSE: Duration = Duration::from_millis(100);
const MAX_PAUSES: u32 = 20;

/// 백업한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Made,
    /// 오늘 만든 사본이 이미 있다.
    AlreadyMade,
    /// 사본의 태그와 메모, 폴더와 노트, 폴더에 든 파일 중 한 묶음이라도 절반이 넘게 지금 DB에
    /// 없어서 사본을 그대로 두었다. 수는 묶음이 아니라 모든 항목의 합계로, `total`개 중
    /// `lost`개가 없다. 그래서 `lost`가 절반이 안 될 수도 있다. 사용자가 `replace`나
    /// `restore`를 고를 때까지 백업이 멈추고, 그동안 `daily`는 처음 센 수로 같은 결과를 낸다.
    Kept {
        lost: usize,
        total: usize,
    },
    /// `Kept`와 같지만 사본이 읽기 전용이거나 잠겨서, 답을 기다린다고 표시하지 못했다.
    /// 다음 `daily`는 처음부터 다시 비교한다. 그 전에 태그나 메모 등을 쓰면 잃은 것이 줄어든
    /// 것으로 보여 사본을 덮어쓸 수 있으므로, 화면은 답을 받을 때까지 편집을 막아야 한다.
    KeptUnmarked {
        lost: usize,
        total: usize,
    },
}

/// 오늘 만든 사본이 없으면 지금 DB의 내용으로 사본을 만들거나 바꾼다.
/// 한 번 `Kept`를 내면 사용자가 답할 때까지 백업하지 않는다.
/// 사본의 내용을 읽을 수 없어 비교하지 못하면 그대로 두고 `DamagedBackup`을 낸다.
/// 사본의 디스크 오류는 `BackupIo`로 낸다. 내용을 읽지 못했다는 그 밖의 오류와 디스크 오류는
/// 지금 DB에서 난 것이다. 잠김이나 권한처럼 내용과 상관없는 나머지 오류는 어느 파일의 것인지
/// 구별하지 않는다.
/// 복사를 마치기 전에 실패하면 이전 사본이 그대로 남는다. 복사한 뒤 날짜를 쓰거나 저널
/// 설정을 되돌리다 실패해도 오류를 내지만, 이때 사본은 이미 온전한 새 내용이다.
pub fn daily(conn: &Connection, copy: &Path) -> Result<Outcome> {
    let (mut to, has_data) = open_copy(conn, copy).map_err(blame_copy)?;
    let today = today(conn)?;
    // 비교하고 검사한 내용이 그대로 복사되도록 한 시점의 DB를 읽는다.
    let from = conn.unchecked_transaction()?;
    if has_data {
        if let Some(kept) = kept(&to).map_err(blame_copy)? {
            return Ok(kept);
        }
        let saved = annotations(&to).map_err(blame_copy)?;
        let losses = losses(&saved, &annotations(&from)?, &left_places(&from)?);
        // 잃은 것은 되도록 빨리 알려야 하므로 오늘 만든 사본이어도 먼저 비교한다.
        if losses.iter().any(|&(lost, total)| lost * 2 > total) {
            let (lost, total) = (losses.iter().map(|l| l.0).sum(), saved.len());
            // 읽기 전용이거나 잠긴 사본이라 표시하지 못해도 잃었다는 것은 알려야 한다.
            // 표시가 없으면 다음 실행에서 다시 비교한다.
            return Ok(match mark_kept(&mut to, lost, total) {
                Ok(()) => Outcome::Kept { lost, total },
                Err(_) => Outcome::KeptUnmarked { lost, total },
            });
        }
        if day(&to).map_err(blame_copy)?.as_ref() == Some(&today) {
            return Ok(Outcome::AlreadyMade);
        }
    }
    // 되살릴 수 없는 내용으로 온전한 사본을 덮어쓰지 않는다.
    check_usable(&from)?;
    // 지금 DB는 바로 위에서 같은 시점의 내용을 검사했다.
    if let Err(e) = write(&from, &mut to, &today).map_err(blame_copy) {
        if matches!(e, Error::BackupIo(_)) {
            // 복사는 두 파일을 함께 다루어 어느 디스크 오류인지 알려 주지 않는다. 기억해 둔
            // 내용을 비우고 지금 DB를 다시 읽어, 읽지 못하면 지금 DB의 오류로 낸다.
            from.execute_batch("PRAGMA shrink_memory")?;
            check_content(&from)?;
        }
        return Err(e);
    }
    Ok(Outcome::Made)
}

/// 버전이 `version`인 DB의 구조를 바꾸기 전에 `meta-v1.db`처럼 버전을 적은 사본을 남긴다.
/// `daily`의 사본은 새 구조로 바뀌어 이전 버전으로 열 수 없으므로 따로 둔다. 부르는 쪽은 그동안
/// 다른 연결이 쓰지 못하게 쓰기 잠금을 잡고 있어야 한다.
///
/// 이미 있는 사본에는 지금 DB에서 지운 것이 있을 수 있어 덮거나 지우지 않는다. 내용이 같으면 그
/// 사본으로 충분하고, 다르거나 읽을 수 없으면 `meta-v1-2.db`처럼 다음 이름으로 하나 더 만든다.
///
/// 지금 DB의 내용을 검사하다 난 오류는 손상이든 아니든 그대로 낸다. DB를 읽으려고 여는 것과
/// 사본을 쓰는 것이 실패하면 `NoCopyBeforeUpgrade`다.
pub(crate) fn before_upgrade(db: &Path, version: i64) -> Result<()> {
    let failed = |e| Error::NoCopyBeforeUpgrade(Box::new(e));
    // 쓰기 잠금을 잡은 연결은 백업의 원본이 될 수 없어 읽는 연결을 따로 연다. -wal까지 읽는다.
    let (from, _) = db::connect(db, OpenFlags::empty()).map_err(failed)?;
    let stamp = check_usable(&from)?;
    keep(&from, &beside(db, &format!("-v{version}")), stamp).map_err(failed)?;
    Ok(())
}

/// `meta.db` 옆에 두는 파일의 이름을 끝에 붙을 것을 받아 짓는다. `kind`가 `-v1`이고 끝이 `.db`면
/// `meta-v1.db`다.
fn beside(db: &Path, kind: &str) -> impl Fn(&str) -> PathBuf {
    let mut stem = db.file_stem().unwrap_or_default().to_owned();
    stem.push(kind);
    move |suffix| {
        let mut name = stem.clone();
        name.push(suffix);
        db.with_file_name(name)
    }
}

/// `check_usable`로 검사한 `from`의 사본을 새 파일로 남기고 그 경로를 돌려준다. `name`은 끝에 붙을
/// 것을 받아 경로를 짓는다. 이미 있는 파일은 덮거나 지우지 않고, 내용이 같으면 그것으로 충분하다.
// 이 함수가 만드는 임시 파일의 이름만 바꾼다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn keep(from: &Connection, name: &dyn Fn(&str) -> PathBuf, stamp: u64) -> Result<PathBuf> {
    let mut copy = name(".db");
    let mut number = 1;
    loop {
        match fs::symlink_metadata(&copy) {
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
            Ok(_) if peek(&copy).is_ok_and(|(_, _, saved)| saved == stamp) => return Ok(copy),
            Ok(_) => number += 1,
        }
        copy = name(&format!("-{number}.db"));
    }

    // 쓰다 만 파일이 사본으로 보이지 않게, 다 쓰고 검사한 다음에 이름을 바꾼다.
    let temporary = name(".tmp");
    // 백신이나 암호화 프로그램은 방금 만든 파일을 잠깐 잡고 있곤 한다.
    let mut pause = || thread::sleep(PAUSE);
    let mut retry = Retry {
        pauses_left: MAX_PAUSES,
        pause: &mut pause,
    };
    clear(name, &mut retry)?;
    let save = |retry: &mut Retry<'_>| {
        let mut to = Connection::open(&temporary)?;
        write(from, &mut to, &today(from)?)?;
        // Windows에서는 열린 파일의 이름을 바꿀 수 없다.
        to.close().map_err(|(_, e)| e)?;
        if peek(&temporary)?.2 != stamp {
            return Err(Error::DamagedBackup);
        }
        retry.run(|| {
            // 쓰는 사이에 다른 프로그램이 같은 이름의 파일을 만들었으면 덮지 않는다.
            match fs::symlink_metadata(&copy) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(fs::rename(&temporary, &copy)?),
                Err(e) => Err(e.into()),
                Ok(_) => Err(io::Error::from(ErrorKind::AlreadyExists).into()),
            }
        })
    };
    let saved = save(&mut retry);
    if saved.is_err() {
        // 디스크가 가득 찼을 수 있어 자리를 비운다. 지우지 못해도 다음에 다시 지운다.
        let _ = clear(name, &mut retry);
    }
    saved?;
    Ok(copy)
}

/// 쓰다 만 임시 파일을 지운다.
// `name`은 이 모듈이 만드는 임시 파일의 이름만 짓는다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn clear(name: &dyn Fn(&str) -> PathBuf, retry: &mut Retry<'_>) -> Result<()> {
    for suffix in [".tmp", ".tmp-journal", ".tmp-wal", ".tmp-shm"] {
        retry.run(|| match fs::remove_file(name(suffix)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        })?;
    }
    Ok(())
}

/// 사용자가 고른 `folder`에 지금 내용을 `file-tidy-백업-2026-01-31.db`처럼 날짜를 적은 새 파일로
/// 저장하고 그 경로를 돌려준다. 이미 있는 파일은 덮지 않고 다음 이름을 쓴다. 지금 DB의 오류와 저장할
/// 곳의 오류는 `daily`와 똑같이 구별한다.
pub fn export(conn: &Connection, folder: &Path) -> Result<PathBuf> {
    let today = today(conn)?;
    let name = |suffix: &str| folder.join(format!("file-tidy-백업-{today}{suffix}"));
    keep_now(conn, &name)
}

/// 지금 DB의 한 시점을 새 파일로 남긴다.
fn keep_now(conn: &Connection, name: &dyn Fn(&str) -> PathBuf) -> Result<PathBuf> {
    let from = conn.unchecked_transaction()?;
    let stamp = check_usable(&from)?;
    keep(&from, name, stamp).map_err(|e| blame(&from, e))
}

/// 두 파일을 함께 다루다 난 오류. 지금 DB를 읽지 못하면 그 오류를, 아니면 사본의 오류를 낸다.
fn blame(conn: &Connection, e: Error) -> Error {
    match conn
        .execute_batch("PRAGMA shrink_memory")
        .map_err(Error::from)
        .and_then(|()| check_usable(conn))
    {
        Ok(_) => blame_copy(e),
        Err(mine) => mine,
    }
}

/// 사용자가 고른 백업 파일에 든 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    /// 파일을 만든 날.
    pub day: Option<String>,
    pub saved: usize,
    /// 지금 DB에 있는 항목의 수.
    pub now: usize,
    /// 파일의 내용이 그대로인지 `import`가 다시 볼 지문.
    pub stamp: String,
}

/// 불러오기 전에 백업 파일을 확인한다. 두 파일을 바꾸지 않고, 파일 옆에 다른 파일도 만들지 않는다.
pub fn inspect(conn: &Connection, file: &Path) -> Result<Contents> {
    refuse_same_file(conn, file)?;
    let (day, saved, stamp) = peek(file).map_err(blame_copy)?;
    Ok(Contents {
        day,
        saved: saved.len(),
        now: annotations(conn)?.len(),
        stamp: format!("{stamp:016x}"),
    })
}

/// 지금 DB의 내용을 모두 `file`의 것으로 바꾼다. 합치지 않는다. 지금 항목이 하나라도 있으면 먼저 DB
/// 옆에 `meta-before-import.db`처럼 새 파일로 남긴다. `daily`가 만든 사본 `copy`에 지금은 없는 항목이
/// 있으면 그것도 `meta-before-import-backup.db`로 남긴다. 불러온 뒤에는 사본을 새 내용으로 바꾸기
/// 때문이다. 하나라도 남기지 못하면 바꾸지 않는다. `seen`은
/// `inspect`가 준 지문으로, 그 뒤에 파일이 바뀌었으면 아무것도 하지 않고 `false`를 돌려준다.
/// `file`은 읽기만 한다. 번호가 모두 바뀌는 것은 `restore`와 같다. 실패하면 지금 DB는 그대로다.
pub fn import(conn: &mut Connection, file: &Path, seen: &str, copy: &Path) -> Result<bool> {
    refuse_same_file(conn, file)?;
    let db = PathBuf::from(conn.path().ok_or(Error::NonUnicodePath)?);
    let name = beside(&db, "-import");
    let mut pause = || thread::sleep(PAUSE);
    let mut retry = Retry {
        pauses_left: MAX_PAUSES,
        pause: &mut pause,
    };
    clear(&name, &mut retry)?;
    // 고른 파일은 USB에 있을 수 있다. 도중에 빠지거나 바뀌지 않게 데이터 폴더로 먼저 옮겨 적는다.
    let temporary = name(".tmp");
    let done = take_file(conn, file, seen, &temporary).and_then(|same| {
        if !same {
            return Ok(false);
        }
        if !annotations(conn)?.is_empty() {
            keep_now(conn, &beside(&db, "-before-import"))?;
        }
        match compare(conn, copy) {
            // 사본이 아직 없다.
            Err(Error::NoBackup) => {}
            Ok(found) if found.lost == 0 => {}
            Ok(_) => keep_copy(copy, &beside(&db, "-before-import-backup")).map_err(blame_copy)?,
            Err(e) => return Err(e),
        }
        take(conn, &temporary, true).map_err(|e| blame(conn, e))?;
        Ok(true)
    });
    // 지우지 못해도 다음에 불러올 때 다시 지운다.
    let _ = clear(&name, &mut retry);
    done
}

fn keep_copy(copy: &Path, name: &dyn Fn(&str) -> PathBuf) -> Result<()> {
    let from = open_alone(copy)?;
    let stamp = check_usable(&from)?;
    keep(&from, name, stamp)?;
    Ok(())
}

/// `file`의 내용이 `seen`과 같으면 `temporary`에 옮겨 적는다.
fn take_file(conn: &Connection, file: &Path, seen: &str, temporary: &Path) -> Result<bool> {
    let today = today(conn)?;
    let copied = || {
        let from = open_alone(file)?;
        if format!("{:016x}", check_usable(&from)?) != seen {
            return Ok(false);
        }
        let mut to = Connection::open(temporary)?;
        write(&from, &mut to, &today)?;
        to.close().map_err(|(_, e)| e)?;
        Ok(format!("{:016x}", peek(temporary)?.2) == seen)
    };
    copied().map_err(blame_copy)
}

/// 다른 프로그램이 잡고 있는 파일에 잠깐씩 쉬며 다시 해 본다. 쉬는 횟수는 모든 일이 나누어 쓴다.
struct Retry<'a> {
    pauses_left: u32,
    pause: &'a mut dyn FnMut(),
}

impl Retry<'_> {
    fn run(&mut self, work: impl Fn() -> Result<()>) -> Result<()> {
        loop {
            match work() {
                Err(e) if e.may_be_in_use() && self.pauses_left > 0 => {
                    self.pauses_left -= 1;
                    (self.pause)();
                }
                result => return result,
            }
        }
    }
}

/// 지금 DB와 사본에 든 항목의 수를 견준 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// 사본을 만든 날. `2026-01-31`처럼 적는다.
    pub day: Option<String>,
    pub saved: usize,
    /// 사본에 있는 것 중 지금 DB에 없는 것.
    pub lost: usize,
    pub now: usize,
    /// 두 파일에서 읽은 등록 폴더, 파일과 모든 항목의 지문. 같은 실행에서 견준 결과끼리
    /// 이것이 같으면 그사이 어느 쪽도 바뀌지 않았다.
    pub stamp: String,
}

/// 답을 기다리는 사본과 지금 DB를 다시 견준다. 두 파일을 바꾸지 않는다. 둘 중 하나라도
/// 온전하지 않으면 오류를 낸다. 어느 쪽의 오류인지는 `daily`와 똑같이 구별한다.
pub fn compare(conn: &Connection, copy: &Path) -> Result<Comparison> {
    refuse_same_file(conn, copy)?;
    let (day, saved, before) = peek(copy).map_err(blame_copy)?;
    let after = check_usable(conn)?;
    let now = annotations(conn)?;
    Ok(Comparison {
        saved: saved.len(),
        lost: losses(&saved, &now, &left_places(conn)?)
            .iter()
            .map(|l| l.0)
            .sum(),
        now: now.len(),
        stamp: format!(
            "{} {before:016x} {after:016x}",
            day.as_deref().unwrap_or("")
        ),
        day,
    })
}

/// 사본에서 되살릴 수 있는 항목의 수. 지금 DB를 열 수 없을 때도 쓴다.
/// 파일을 바꾸거나 만들지 않는다. 온전하다고 확인하지 못하면 오류를 낸다.
pub fn restorable(copy: &Path) -> Result<usize> {
    Ok(peek(copy)?.1.len())
}

/// 사본을 만든 날과 사본의 항목, `check_usable`의 지문. 사본 파일만 읽고, 옆에 다른
/// 파일도 만들지 않는다.
fn peek(copy: &Path) -> Result<(Option<String>, Vec<Annotation>, u64)> {
    let from = open_alone(copy)?;
    let stamp = check_usable(&from)?;
    // 손상된 표시는 `daily`가 읽지 못해 사용자에게 묻지 못한다.
    kept(&from)?;
    Ok((day(&from)?, annotations(&from)?, stamp))
}

/// 사본 파일만 읽는 연결. 옆에 다른 파일을 만들지 않는다.
fn open_alone(copy: &Path) -> Result<Connection> {
    if !db::has_content(copy)? {
        return Err(Error::NoBackup);
    }
    // 어떤 이름이든 그대로 전달되게 구분자까지 모두 `%XX`로 바꾼다.
    let path = copy.to_str().ok_or(Error::NonUnicodePath)?;
    let path: String = path.bytes().map(|b| format!("%{b:02X}")).collect();
    let uri = format!("file:{path}?mode=ro");
    // 이런 파일이 남은 사본은 함께 봐야 온전한데, 함께 열면 SQLite가 사본을 고친다.
    if has_content_beside(copy, "-wal")?
        || has_content_beside(copy, "-journal")? && needs_rollback(&uri)?
    {
        return Err(Error::DamagedBackup);
    }
    let uri = uri + "&immutable=1";
    let (from, version) = db::connect(Path::new(&uri), OpenFlags::SQLITE_OPEN_URI)?;
    if version == 0 {
        return Err(Error::NoBackup);
    }
    Ok(from)
}

fn has_content_beside(copy: &Path, suffix: &str) -> Result<bool> {
    let mut beside = copy.as_os_str().to_owned();
    beside.push(suffix);
    match fs::metadata(beside) {
        Ok(m) => Ok(m.len() > 0),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// 사본 옆의 -journal이 사본을 되돌리는 데 필요한지. 쓰기 전에 강제 종료되면 첫 바이트가
/// 0인 저널이 남는데, SQLite는 이것을 무시하고 지우지도 않는다. 판단은 SQLite에 맡긴다.
/// 읽기 전용이면 필요한 저널을 보고도 되돌리지 않고 오류를 낸다. `nolock`이면 WAL로 설정된
/// 사본이어도 -wal과 -shm을 만들지 않는다.
fn needs_rollback(uri: &str) -> Result<bool> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let conn = Connection::open_with_flags(format!("{uri}&nolock=1"), flags)?;
    let Err(e) = conn.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0)) else {
        return Ok(false);
    };
    match e.sqlite_error_code() {
        Some(ErrorCode::ReadOnly) => Ok(true),
        // 저널을 본 다음에 난 오류다. WAL로 설정된 사본은 `nolock`으로 열지 못하고, 손상된
        // 내용은 다음 검사가 찾는다.
        Some(ErrorCode::CannotOpen | ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            Ok(false)
        }
        _ => Err(e.into()),
    }
}

/// 사본을 다루다 만난 오류를 지금 쓰는 DB의 손상과 구별한다. 손상된 내용은 표가 없거나
/// 글자를 읽을 수 없다는 오류로도 나타나므로, 내용과 상관없는 오류만 그대로 둔다.
fn blame_copy(e: Error) -> Error {
    match e {
        // 머리말이 깨진 사본은 DB 파일로 보이지 않는다.
        Error::NotADatabase | Error::DamagedDatabase => Error::DamagedBackup,
        Error::Sqlite(e) => match e.sqlite_error_code() {
            Some(ErrorCode::SystemIoFailure) => Error::BackupIo(e),
            Some(
                ErrorCode::PermissionDenied
                | ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::OutOfMemory
                | ErrorCode::ReadOnly
                | ErrorCode::DiskFull
                | ErrorCode::CannotOpen
                | ErrorCode::FileLockingProtocolFailed,
            ) => Error::Sqlite(e),
            _ => Error::DamagedBackup,
        },
        e => e,
    }
}

/// 사본을 비교하지 않고 지금 DB의 내용으로 바꾼다. `Kept`를 본 사용자가 고른 경우에만 쓴다.
/// 손상되어 비교할 수 없는 사본도 바꾼다. 실패했을 때 남는 내용은 `daily`와 같다.
pub fn replace(conn: &Connection, copy: &Path) -> Result<()> {
    let (mut to, _) = open_copy(conn, copy)?;
    let today = today(conn)?;
    let from = conn.unchecked_transaction()?;
    check_usable(&from)?;
    write(&from, &mut to, &today)
}

/// 항목이 없는 DB를 사본의 내용으로 되돌린다. 하나라도 있으면 거부한다.
/// 등록 폴더와 파일 목록도 사본의 것으로 바뀌므로, 사본을 만든 뒤에 등록한 폴더는 다시
/// 등록해야 한다. 파일 번호도 바뀌므로 화면은 목록을 다시 읽어야 한다. 이전 번호로 태그나
/// 메모를 저장하면 다른 파일에 붙을 수 있다. 실패하면 지금 DB는 그대로다.
pub fn restore(conn: &mut Connection, copy: &Path) -> Result<()> {
    take(conn, copy, false)
}

/// 지금 DB를 사본의 내용으로 바꾼다. `over`가 아니면 항목이 하나라도 있을 때 거부한다.
fn take(conn: &mut Connection, copy: &Path, over: bool) -> Result<()> {
    refuse_same_file(conn, copy)?;
    let path = copy.to_str().ok_or(Error::NonUnicodePath)?;
    if !db::has_content(copy)? {
        return Err(Error::NoBackup);
    }
    // ATTACH는 다른 프로그램의 파일도 받아들이므로 따로 열어 먼저 확인한다.
    let (from, version) = db::connect(copy, OpenFlags::empty())?;
    if version == 0 {
        return Err(Error::NoBackup);
    }
    check_usable(&from)?;
    let copy_layout = layout(&from)?;
    drop(from);

    conn.execute("ATTACH ?1 AS copy", [path])?;
    let moved = move_rows(conn, copy_layout, over);
    if moved.is_ok() {
        // 표시를 지우지 못해도 복구는 끝났다. 다음 `daily`가 한 번 더 물을 뿐이다.
        let _ = conn.execute_batch("DROP TABLE IF EXISTS copy.kept");
    }
    // 붙은 채로 두면 이 연결로는 다시 복구할 수 없다.
    let detached = conn.execute_batch("DETACH copy");
    moved?;
    Ok(detached?)
}

fn move_rows(conn: &mut Connection, copy_layout: Layout, over: bool) -> Result<()> {
    // 확인한 뒤에 다른 연결이 태그를 달지 못하게 쓰기 잠금부터 잡는다.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !over && !annotations(&tx)?.is_empty() {
        return Err(Error::HasAnnotations);
    }
    // 참조하는 표를 먼저 비우고 나중에 채운다.
    tx.execute_batch(
        "DELETE FROM main.file_labels;
         DELETE FROM main.not_same;
         DELETE FROM main.folder_notes;
         DELETE FROM main.notes;
         DELETE FROM main.folder_files;
         DELETE FROM main.folders;
         DELETE FROM main.file_tags;
         DELETE FROM main.tags;
         DELETE FROM main.files;
         DELETE FROM main.roots;
         INSERT INTO main.roots SELECT * FROM copy.roots;
         INSERT INTO main.files SELECT * FROM copy.files;
         INSERT INTO main.tags SELECT * FROM copy.tags;
         INSERT INTO main.file_tags SELECT * FROM copy.file_tags;",
    )?;
    let places = match copy_layout {
        Layout::NoFolders => None,
        Layout::OneFolderPerNote => Some("SELECT folder_id, id FROM copy.notes"),
        Layout::NotePlaces | Layout::Refusals | Layout::Labels => {
            Some("SELECT folder_id, note_id FROM copy.folder_notes")
        }
    };
    if let Some(places) = places {
        tx.execute_batch(&format!(
            "INSERT INTO main.folders SELECT * FROM copy.folders;
             INSERT INTO main.folder_files SELECT * FROM copy.folder_files;
             INSERT INTO main.notes (id, uid, title, body)
             SELECT id, uid, title, body FROM copy.notes;
             INSERT INTO main.folder_notes (folder_id, note_id) {places};"
        ))?;
    }
    if copy_layout >= Layout::Refusals {
        tx.execute_batch("INSERT INTO main.not_same SELECT * FROM copy.not_same")?;
    }
    if copy_layout >= Layout::Labels {
        tx.execute_batch("INSERT INTO main.file_labels SELECT * FROM copy.file_labels")?;
    }
    tx.commit()?;
    Ok(())
}

/// 백업할 사본을 열고 내용이 있는지 함께 돌려준다. 없으면 만든다.
fn open_copy(conn: &Connection, copy: &Path) -> Result<(Connection, bool)> {
    refuse_same_file(conn, copy)?;
    db::has_content(copy)?;
    let (to, version) = db::connect(copy, OpenFlags::SQLITE_OPEN_CREATE)?;
    // 첫 백업이 중단된 사본은 여는 동안 0바이트로 돌아가므로 연 다음에 크기를 본다.
    let pages: i64 = to.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    if version == 0 && pages > 0 {
        return Err(Error::ForeignDatabase);
    }
    // 손상되어 음수가 된 버전도 내용이 있는 사본이다.
    Ok((to, version != 0))
}

fn refuse_same_file(conn: &Connection, copy: &Path) -> Result<()> {
    let copy = match fs::canonicalize(copy) {
        Ok(copy) => copy,
        // 아직 없는 사본은 DB와 같은 파일일 수 없다.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if let Some(db) = conn.path()
        && fs::canonicalize(db)? == copy
    {
        return Err(Error::BackupIsDatabase);
    }
    Ok(())
}

/// 이 PC의 시간대로 오늘. `2026-01-31`처럼 적는다. `daily`는 이 날짜로 하루를 나눈다.
pub fn today(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?)
}

/// 항목 하나. 폴더와 노트는 파일과 상관없으므로 `path_key`가 비고 `row`와 `file`이 없다.
struct Annotation {
    /// 파일 행의 번호.
    row: Option<i64>,
    path_key: String,
    /// 드라이브 번호와 파일 ID.
    file: Option<(i64, Vec<u8>)>,
    /// 크기와 수정 시각.
    info: Option<(i64, i64)>,
    item: Item,
}

/// 같은 항목인지 알아보는 값. 철자, 메모, 폴더 이름, 노트의 내용을 고치거나 폴더, 노트,
/// 파일의 자리를 바꾼 것은 잃은 것이 아니므로 넣지 않는다.
#[derive(PartialEq, Eq, Hash)]
enum Item {
    /// 태그의 키.
    Tag(String),
    Memo,
    /// 앱에서만 보이는 이름.
    Label,
    /// 파일이 정리용 폴더 어딘가에 들어 있다. 파일마다 하나다.
    InFolder,
    Folder(Vec<u8>),
    Note(Vec<u8>),
}

impl Item {
    /// 잃었는지 따로 세는 묶음의 순번. 폴더에 든 파일처럼 수가 많은 항목에 섞으면 태그와 메모를
    /// 모두 잃어도 절반이 안 될 수 있다.
    fn group(&self) -> usize {
        match self {
            Item::Tag(_) | Item::Memo => 0,
            Item::Folder(_) | Item::Note(_) => 1,
            Item::InFolder => 2,
            Item::Label => 3,
        }
    }
}

/// 정리용 폴더와 노트를 저장한 모양. DB의 버전이 정한다.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Layout {
    /// 버전 1. 폴더와 노트의 표가 없다.
    NoFolders,
    /// 버전 2. 노트마다 폴더가 하나다.
    OneFolderPerNote,
    /// 버전 3. 노트가 있는 자리를 `folder_notes`에 적는다.
    NotePlaces,
    /// 버전 4. 다른 파일이라고 답한 짝을 `not_same`에 적는다.
    Refusals,
    /// 버전 5부터. 앱에서만 보이는 파일 이름을 `file_labels`에 적는다.
    Labels,
}

/// 버전에 맞는 표가 없으면 폴더가 없다고 보지 않고 손상으로 다룬다. 손상되어 음수가 된 버전은
/// 지금 버전으로 본다.
fn layout(conn: &Connection) -> Result<Layout> {
    let layout = match conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
        1 => return Ok(Layout::NoFolders),
        2 => Layout::OneFolderPerNote,
        3 => Layout::NotePlaces,
        4 => Layout::Refusals,
        _ => Layout::Labels,
    };
    let mut tables = vec!["folders", "folder_files", "notes"];
    if layout >= Layout::NotePlaces {
        tables.push("folder_notes");
    }
    if layout >= Layout::Refusals {
        tables.push("not_same");
    }
    if layout >= Layout::Labels {
        tables.push("file_labels");
    }
    for table in tables {
        if !has_table(conn, table)? {
            return Err(Error::DamagedDatabase);
        }
    }
    Ok(layout)
}

fn annotations(conn: &Connection) -> Result<Vec<Annotation>> {
    let mut stmt = conn.prepare(
        "SELECT f.path_key, f.volume_serial, f.file_id, t.name_key, f.id, f.size, f.modified_ms
         FROM file_tags ft JOIN files f ON f.id = ft.file_id JOIN tags t ON t.id = ft.tag_id
         UNION ALL SELECT path_key, volume_serial, file_id, NULL, id, size, modified_ms
         FROM files WHERE memo <> ''",
    )?;
    let on_file = |r: &Row<'_>, item| {
        let (volume, id): (Option<_>, Option<_>) = (r.get(1)?, r.get(2)?);
        Ok(Annotation {
            row: Some(r.get(4)?),
            path_key: r.get(0)?,
            file: volume.zip(id),
            info: Some((r.get(5)?, r.get(6)?)),
            item,
        })
    };
    let rows = stmt.query_map([], |r| {
        let tag: Option<_> = r.get(3)?;
        on_file(r, tag.map_or(Item::Memo, Item::Tag))
    })?;
    let mut found = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let layout = layout(conn)?;
    if layout == Layout::NoFolders {
        return Ok(found);
    }

    let mut files_in = |table, item: fn() -> Item| -> Result<()> {
        let mut stmt = conn.prepare(&format!(
            "SELECT path_key, volume_serial, file_id, NULL, id, size, modified_ms FROM files
             WHERE id IN (SELECT file_id FROM {table})"
        ))?;
        for row in stmt.query_map([], |r| on_file(r, item()))? {
            found.push(row?);
        }
        Ok(())
    };
    files_in("folder_files", || Item::InFolder)?;
    if layout >= Layout::Labels {
        files_in("file_labels", || Item::Label)?;
    }
    let mut stmt =
        conn.prepare("SELECT 'folder', uid FROM folders UNION ALL SELECT 'note', uid FROM notes")?;
    let rows = stmt.query_map([], |r| {
        let (kind, uid): (String, _) = (r.get(0)?, r.get(1)?);
        Ok(Annotation {
            row: None,
            path_key: String::new(),
            file: None,
            info: None,
            item: if kind == "folder" {
                Item::Folder(uid)
            } else {
                Item::Note(uid)
            },
        })
    })?;
    for row in rows {
        found.push(row?);
    }
    Ok(found)
}

/// 사라졌고 항목도 하나 없는 파일의 경로. 파일을 새 위치로 이으면 옛 위치가 이렇게 남는다.
fn left_places(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT path_key FROM files WHERE missing = 1 AND memo = ''
         AND id NOT IN (SELECT file_id FROM file_tags)
         AND id NOT IN (SELECT file_id FROM folder_files)
         AND id NOT IN (SELECT file_id FROM file_labels)",
    )?;
    let paths = stmt.query_map([], |r| r.get(0))?;
    Ok(paths.collect::<rusqlite::Result<_>>()?)
}

/// `Item::group`마다, `saved` 중에서 같은 파일의 같은 항목이 `now`에 없는 것의 수와 전체 수.
/// DB를 새로 만들면 같은 번호가 다른 파일에 붙으므로 행 번호만으로는 비교하지 않는다.
/// `reconnect::link`로 이은 파일은 번호가 그대로이고 떠난 자리가 `left`에 남아 있어, 둘이 모두
/// 맞으면 잃은 것이 아니다. 사본을 만든 뒤에 처음 얻은 파일 ID를 따라 옮긴 파일은 사본에 ID가
/// 없으므로, 번호와 함께 크기와 시각까지 같은지 본다.
fn losses(saved: &[Annotation], now: &[Annotation], left: &HashSet<String>) -> [(usize, usize); 4] {
    let paths: HashSet<_> = now.iter().map(|a| (&a.path_key, &a.item)).collect();
    let files: HashSet<_> = now
        .iter()
        .filter_map(|a| Some((a.file.as_ref()?, &a.item)))
        .collect();
    let rows: HashSet<_> = now.iter().filter_map(|a| Some((a.row?, &a.item))).collect();
    let followed: HashSet<_> = now
        .iter()
        .filter(|a| a.file.is_some())
        .map(|a| (a.row, a.info, &a.item))
        .collect();
    let mut losses = [(0, 0); 4];
    for a in saved {
        let relinked = |row| left.contains(&a.path_key) && rows.contains(&(row, &a.item));
        let same_file = |file| files.contains(&(file, &a.item));
        let remains = paths.contains(&(&a.path_key, &a.item))
            || a.file.as_ref().is_some_and(same_file)
            || a.row.is_some_and(relinked)
            || (a.file.is_none() && followed.contains(&(a.row, a.info, &a.item)));
        let (lost, total) = &mut losses[a.item.group()];
        *lost += usize::from(!remains);
        *total += 1;
    }
    losses
}

/// 사본을 만든 날. 날짜를 쓰기 전에 중단되었으면 없다.
fn day(copy: &Connection) -> Result<Option<String>> {
    if !has_table(copy, "backup")? {
        return Ok(None);
    }
    let day = copy.query_row("SELECT day FROM backup", [], |r| r.get(0));
    Ok(day.optional()?)
}

/// 사용자의 답을 기다리는 사본이면 그때 낸 `Kept`.
fn kept(copy: &Connection) -> Result<Option<Outcome>> {
    if !has_table(copy, "kept")? {
        return Ok(None);
    }
    let kept = copy.query_row("SELECT lost, total FROM kept", [], |r| {
        // 손상되어 음수가 된 수는 여기서 오류가 된다.
        let (lost, total): (u32, u32) = (r.get(0)?, r.get(1)?);
        Ok(Outcome::Kept {
            lost: lost as usize,
            total: total as usize,
        })
    });
    Ok(kept.optional()?)
}

/// 답을 기다린다고 사본에 표시한다. 표시가 없으면 답하기 전에 같은 파일에 새로 쓴 메모가
/// 원래 메모를 고친 것으로 보여 사본을 덮어쓴다.
fn mark_kept(copy: &mut Connection, lost: usize, total: usize) -> Result<()> {
    let tx = copy.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS kept (lost INTEGER NOT NULL, total INTEGER NOT NULL) STRICT",
    )?;
    let counts = [lost as i64, total as i64];
    tx.execute("INSERT INTO kept (lost, total) VALUES (?1, ?2)", counts)?;
    tx.commit()?;
    Ok(())
}

fn has_table(copy: &Connection, name: &str) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?1)";
    Ok(copy.query_row(sql, [name], |r| r.get(0))?)
}

/// `check_usable`로 검사한 `from`의 내용을 사본에 쓴다.
fn write(from: &Connection, to: &mut Connection, today: &str) -> Result<()> {
    // 사본에 바로 쓰지만 한 트랜잭션이라, 실패하거나 강제 종료되면 이전 내용으로 돌아간다.
    if Backup::new(from, to)?.step(-1)? != StepResult::Done {
        let busy = ffi::Error::new(ffi::SQLITE_BUSY);
        return Err(rusqlite::Error::SqliteFailure(busy, None).into());
    }
    let tx = to.transaction()?;
    // 사용자가 사본을 DB 자리에 옮겨 쓰면 DB에도 이 표들이 있다.
    tx.execute_batch(
        "DROP TABLE IF EXISTS kept;
         CREATE TABLE IF NOT EXISTS backup (day TEXT NOT NULL) STRICT;
         DELETE FROM backup;",
    )?;
    tx.execute("INSERT INTO backup (day) VALUES (?1)", [today])?;
    tx.commit()?;
    // DB의 WAL 설정까지 복사된다. 사본은 파일 하나로 끝나야 하므로 되돌린다.
    to.pragma_update(None, "journal_mode", "delete")?;
    Ok(())
}

/// 되살린 뒤 앱이 쓸 수 있는 내용인지 확인하고, 읽은 내용의 지문을 돌려준다.
fn check_usable(conn: &Connection) -> Result<u64> {
    check_content(conn)?;
    // 없는 행을 가리키는 행이 있으면 되살릴 때 거부된다.
    let broken = "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)";
    if conn.query_row(broken, [], |r| r.get(0))? {
        return Err(Error::DamagedDatabase);
    }
    // SQLite는 깨진 글자를 손상으로 보지 않으므로 앱이 읽는 글자를 모두 읽어 본다. 읽지
    // 못하면 이 DB로는 계속 쓸 수 없어 손상된 것으로 다룬다.
    let mut stamp = DefaultHasher::new();
    let mut queries = vec![
        "SELECT id, path, active FROM roots",
        "SELECT id, path, name, name_key, path_key, memo FROM files",
        "SELECT id, name, name_key FROM tags",
        "SELECT file_id, tag_id FROM file_tags",
    ];
    let layout = layout(conn)?;
    if layout != Layout::NoFolders {
        queries.extend([
            "SELECT id, uid, parent_id, name FROM folders",
            "SELECT folder_id, file_id FROM folder_files",
        ]);
    }
    match layout {
        Layout::NoFolders => {}
        Layout::OneFolderPerNote => {
            queries.push("SELECT id, uid, folder_id, title, body FROM notes");
        }
        Layout::NotePlaces | Layout::Refusals | Layout::Labels => {
            // 자리가 없는 노트는 어느 폴더에서도 보이지 않으므로, 없는 폴더를 가리키는 노트처럼
            // 다룬다.
            let homeless = "SELECT EXISTS (SELECT 1 FROM notes
                            WHERE id NOT IN (SELECT note_id FROM folder_notes))";
            if conn.query_row(homeless, [], |r| r.get(0))? {
                return Err(Error::DamagedDatabase);
            }
            queries.extend([
                "SELECT id, uid, title, body FROM notes",
                "SELECT folder_id, note_id FROM folder_notes",
            ]);
        }
    }
    if layout >= Layout::Refusals {
        queries.push("SELECT old_id, new_id FROM not_same");
    }
    if layout >= Layout::Labels {
        queries.push("SELECT file_id, name, name_key FROM file_labels");
    }
    for sql in queries {
        sql.hash(&mut stamp);
        let mut stmt = conn.prepare(sql)?;
        let columns = stmt.column_count();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            for i in 0..columns {
                match row.get_ref(i)? {
                    ValueRef::Integer(value) => value.hash(&mut stamp),
                    // STRICT 표이므로 글자가 있을 열에는 나오지 않는다.
                    ValueRef::Blob(value) => value.hash(&mut stamp),
                    ValueRef::Null => "NULL".hash(&mut stamp),
                    value => value
                        .as_str()
                        .map_err(|_| Error::DamagedDatabase)?
                        .hash(&mut stamp),
                }
            }
        }
    }
    Ok(stamp.finish())
}

fn check_content(conn: &Connection) -> Result<()> {
    match conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)) {
        Ok(result) if result == "ok" => Ok(()),
        Err(e) if e.sqlite_error_code() != Some(ErrorCode::DatabaseCorrupt) => Err(e.into()),
        _ => Err(Error::DamagedDatabase),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// `code`로 `failures`번 실패한 다음 성공하는 일을 해 보고, 결과와 쉰 횟수를 돌려준다.
    fn paused(retry_limit: u32, code: i32, failures: u32) -> (bool, u32) {
        let (tries, mut pauses) = (Cell::new(0), 0);
        let mut pause = || pauses += 1;
        let mut retry = Retry {
            pauses_left: retry_limit,
            pause: &mut pause,
        };
        let result = retry.run(|| {
            tries.set(tries.get() + 1);
            match tries.get() > failures {
                true => Ok(()),
                false => Err(io::Error::from_raw_os_error(code).into()),
            }
        });
        if let Err(e) = &result {
            assert!(matches!(e, Error::Io(e) if e.raw_os_error() == Some(code)));
        }
        // 쉴 때마다 한 번 더 한다.
        assert_eq!(tries.get(), pauses + 1);
        (result.is_ok(), pauses)
    }

    #[test]
    fn only_files_in_use_are_tried_again() {
        for code in [5, 32, 33] {
            assert_eq!(paused(4, code, 0), (true, 0), "{code}");
            assert_eq!(paused(4, code, 4), (true, 4), "{code}");
            assert_eq!(paused(4, code, 5), (false, 4), "{code}");
            assert_eq!(paused(0, code, 1), (false, 0), "{code}");
        }
        // 없는 파일, 없는 폴더, 가득 찬 디스크.
        for code in [2, 3, 112] {
            assert_eq!(paused(4, code, 1), (false, 0), "{code}");
        }
    }

    /// 파일마다 따로 세면 쓰기 잠금을 너무 오래 잡는다.
    #[test]
    fn pauses_are_shared_by_all_the_work() {
        let mut pauses = 0;
        let mut pause = || pauses += 1;
        let mut retry = Retry {
            pauses_left: 3,
            pause: &mut pause,
        };
        for _ in 0..4 {
            let result = retry.run(|| Err(io::Error::from_raw_os_error(32).into()));
            assert!(result.is_err());
        }
        assert_eq!(pauses, 3);
        // 다른 연결은 쓰기 잠금을 5초까지 기다린다.
        assert!(PAUSE * MAX_PAUSES <= Duration::from_secs(2));
    }

    /// 실제로 잡힌 파일의 오류로도 다시 하는지 본다. 시간이 아니라 쉰 횟수로 놓아준다.
    #[cfg(windows)]
    #[test]
    #[allow(clippy::disallowed_methods, clippy::disallowed_types)]
    fn held_file_is_moved_and_deleted_once_released() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        fs::write(&old, "a").unwrap();
        let after_release = |path: &Path, work: &dyn Fn() -> io::Result<()>| {
            // 읽기(1)와 쓰기(2)만 함께 쓰게 하고 삭제(4)는 막는다.
            let mut options = fs::OpenOptions::new();
            options.read(true).share_mode(1 | 2);
            let mut held = Some(options.open(path).unwrap());
            let mut pauses = 0;
            let mut pause = || {
                pauses += 1;
                if pauses == 3 {
                    drop(held.take());
                }
                thread::sleep(PAUSE);
            };
            let mut retry = Retry {
                pauses_left: MAX_PAUSES,
                pause: &mut pause,
            };
            retry.run(|| Ok(work()?)).unwrap();
            assert!(pauses >= 3, "{pauses}");
        };
        after_release(&old, &|| fs::rename(&old, &new));
        assert!(!old.exists() && new.exists());
        after_release(&new, &|| fs::remove_file(&new));
        assert!(!new.exists());
    }
}
