//! 메타데이터 DB. 사용자 결정에 따라 암호화하지 않는다.

use std::{
    fmt::Write,
    fs,
    io::{self, ErrorKind},
    path::Path,
    time::Duration,
};

use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior, config::DbConfig};

use crate::{Error, Result, backup};

/// 이 프로그램이 다루는 스키마 버전(`PRAGMA user_version`).
pub const SCHEMA_VERSION: i64 = 5;

/// 다른 프로그램의 DB와 구별하는 표시(`PRAGMA application_id`). 값은 "FTDY".
const APPLICATION_ID: i64 = 0x4654_4459;

/// SQLite의 가장 작은 페이지 크기. 이보다 작은 DB 파일은 없다.
const MIN_DB_BYTES: u64 = 512;

// 폴더를 빼도 태그와 메모가 남아야 하므로 ON DELETE CASCADE를 쓰지 않는다.
// path·name은 원본 그대로, *_key는 `text::search_key` 결과다.
const SCHEMA_V1: &str = "
CREATE TABLE roots (
    id     INTEGER PRIMARY KEY,
    path   TEXT NOT NULL UNIQUE,
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1))
) STRICT;
CREATE TABLE files (
    id            INTEGER PRIMARY KEY,
    root_id       INTEGER NOT NULL REFERENCES roots (id),
    path          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    name_key      TEXT NOT NULL,
    path_key      TEXT NOT NULL,
    size          INTEGER NOT NULL,
    modified_ms   INTEGER NOT NULL, -- 유닉스 시각(밀리초)
    volume_serial INTEGER,
    file_id       BLOB,             -- Windows 파일 ID는 128비트까지 있다
    missing       INTEGER NOT NULL DEFAULT 0 CHECK (missing IN (0, 1)),
    memo          TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE tags (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE file_tags (
    file_id INTEGER NOT NULL REFERENCES files (id),
    tag_id  INTEGER NOT NULL REFERENCES tags (id),
    PRIMARY KEY (file_id, tag_id)
) STRICT, WITHOUT ROWID;
";

// 앱 안의 정리용 폴더와 노트. 버전 1의 표는 바꾸지 않는다.
// uid는 이름을 바꾸거나 DB를 새로 만든 뒤에도 같은 폴더나 노트인지 알아보려는 것이다.
const SCHEMA_V2: &str = "
CREATE TABLE folders (
    id        INTEGER PRIMARY KEY,
    uid       BLOB NOT NULL UNIQUE DEFAULT (randomblob(16)),
    parent_id INTEGER REFERENCES folders (id), -- 맨 위 폴더는 NULL
    name      TEXT NOT NULL
) STRICT;
CREATE TABLE folder_files (
    folder_id INTEGER NOT NULL REFERENCES folders (id),
    file_id   INTEGER NOT NULL REFERENCES files (id),
    PRIMARY KEY (folder_id, file_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX folder_files_by_file ON folder_files (file_id);
CREATE TABLE notes (
    id        INTEGER PRIMARY KEY,
    uid       BLOB NOT NULL UNIQUE DEFAULT (randomblob(16)),
    folder_id INTEGER NOT NULL REFERENCES folders (id),
    title     TEXT NOT NULL,
    body      TEXT NOT NULL DEFAULT ''
) STRICT;
";

// 노트 하나를 여러 폴더에 둘 수 있게 자리를 따로 적는다. 노트마다 자리가 하나 이상 있어야 하고,
// 이것은 `organize`가 지킨다.
const SCHEMA_V3: &str = "
CREATE TABLE folder_notes (
    folder_id INTEGER NOT NULL REFERENCES folders (id),
    note_id   INTEGER NOT NULL REFERENCES notes (id),
    PRIMARY KEY (folder_id, note_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX folder_notes_by_note ON folder_notes (note_id);
INSERT INTO folder_notes (folder_id, note_id) SELECT folder_id, id FROM notes;
ALTER TABLE notes DROP COLUMN folder_id;
";

// `reconnect`가 물었을 때 사용자가 다른 파일이라고 답한 짝. 다시 묻지 않으려고 적는다.
const SCHEMA_V4: &str = "
CREATE TABLE not_same (
    old_id INTEGER NOT NULL REFERENCES files (id),
    new_id INTEGER NOT NULL REFERENCES files (id),
    PRIMARY KEY (old_id, new_id)
) STRICT, WITHOUT ROWID;
";

// 사용자가 붙인, 앱에서만 보이는 파일 이름. 원본의 이름은 `files`에 그대로 있다.
const SCHEMA_V5: &str = "
CREATE TABLE file_labels (
    file_id  INTEGER PRIMARY KEY REFERENCES files (id),
    name     TEXT NOT NULL,
    name_key TEXT NOT NULL
) STRICT;
";

/// DB를 열고, 없으면 만든다. 이전 버전이면 같은 폴더에 사본을 남긴 다음 새 구조로 바꾼다. 더 새로운 버전이거나 이 프로그램의 DB가 아니면
/// 파일을 바꾸지 않고 오류를 낸다.
pub fn open(path: &Path) -> Result<Connection> {
    // 새 DB의 첫 쪽은 -wal보다 먼저 쓰인다. 다른 프로세스가 만드는 중인 DB를 거부하지
    // 않도록 -wal을 본 파일보다 먼저 본다.
    let wal = metadata_beside(path, "-wal");
    // 보통 방식으로 열면 읽기만 해도 -wal/-shm이 생길 수 있어 immutable로 먼저 확인한다.
    if has_content(path)? {
        let checked = check(&Connection::open_with_flags(
            immutable_uri(path)?,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?);
        // 체크포인트 도중 강제 종료된 DB는 -wal과 함께 봐야만 온전하다.
        // 여기서는 손상으로 보이므로 -wal까지 읽는 아래 connect의 확인에 맡긴다.
        if !(matches!(checked, Err(Error::Sqlite(_))) && has_only_wal(path)) {
            checked?;
        }
    } else {
        // 본 파일이 비었거나 없으면 SQLite는 연결할 때 -wal을 지운다.
        // 태그와 메모가 거기에만 남아 있을 수 있으므로 연결하지 않는다.
        match wal {
            Ok(m) if m.len() > 0 => return Err(Error::DamagedDatabase),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }

    let (mut conn, _) = connect(path, OpenFlags::SQLITE_OPEN_CREATE)?;
    // connect는 스키마를 읽지 않아 스키마가 깨진 DB는 아래에서 거부한다.
    // 이때도 닫으면서 -wal이 DB에 합쳐지지 않게 끝까지 성공할 때까지 체크포인트를 끈다.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "journal_mode", "wal")?;
    // 두 프로세스가 동시에 만들 수 있으므로 쓰기 잠금을 잡은 뒤 버전을 다시 본다.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version = check(&tx)?;
    // 사본을 남기지 못하면 여기서 끝나 DB는 이전 버전 그대로다.
    if (1..SCHEMA_VERSION).contains(&version) {
        backup::before_upgrade(path, version)?;
    }
    if version == 0 {
        tx.execute_batch(SCHEMA_V1)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    }
    // 손상되어 음수가 된 버전은 어떤 표가 있는지 알 수 없어 고치지 않는다.
    if (0..2).contains(&version) {
        tx.execute_batch(SCHEMA_V2)?;
    }
    if (0..3).contains(&version) {
        tx.execute_batch(SCHEMA_V3)?;
    }
    if (0..4).contains(&version) {
        tx.execute_batch(SCHEMA_V4)?;
    }
    if (0..SCHEMA_VERSION).contains(&version) {
        tx.execute_batch(SCHEMA_V5)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    tx.commit()?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok(conn)
}

/// 내용이 있는 파일인지 본다. 없는 파일과 0바이트 파일은 잃을 내용이 없다.
/// 크기를 읽지 못하면 내용이 없다고 보지 않고 오류를 낸다. 옆의 -wal은 보지 않는다.
/// SQLite는 1바이트 파일을 빈 DB로 보고 덮어쓰므로 DB보다 작은 파일은 여기서 거른다.
pub(crate) fn has_content(path: &Path) -> Result<bool> {
    let size = match fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    match size {
        0 => Ok(false),
        1..MIN_DB_BYTES => Err(Error::NotADatabase),
        _ => Ok(true),
    }
}

/// DB 옆에 내용이 있는 -wal만 있고 -journal은 없는지 본다.
fn has_only_wal(path: &Path) -> bool {
    // -journal이 있으면 연결만 해도 SQLite가 그 내용을 거부할 DB에 되돌려 쓸 수 있다.
    metadata_beside(path, "-journal").is_err_and(|e| e.kind() == ErrorKind::NotFound)
        && metadata_beside(path, "-wal").is_ok_and(|m| m.len() > 0)
}

/// DB 이름 뒤에 `suffix`를 붙인 파일의 메타데이터.
fn metadata_beside(path: &Path, suffix: &str) -> io::Result<fs::Metadata> {
    let mut file = path.as_os_str().to_owned();
    file.push(suffix);
    fs::metadata(file)
}

/// 읽고 쓰는 연결을 열어 확인하고 버전과 함께 돌려준다.
pub(crate) fn connect(path: &Path, flags: OpenFlags) -> Result<(Connection, i64)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // 새 버전 번호가 아직 -wal에만 있을 수 있어 연결을 연 뒤에도 확인한다.
    // 거부하고 닫을 때 -wal이 DB에 합쳐지지 않게 그동안 체크포인트를 끈다.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    let version = check(&conn)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok((conn, version))
}

/// 열어도 되는 DB인지 읽기만으로 확인하고 버전을 돌려준다. 0은 빈 DB다.
fn check(conn: &Connection) -> Result<i64> {
    let int = |sql| conn.query_row(sql, [], |r| r.get::<_, i64>(0));
    let version = int("PRAGMA user_version").map_err(|e| match e.sqlite_error_code() {
        Some(ErrorCode::NotADatabase) => Error::NotADatabase,
        _ => Error::Sqlite(e),
    })?;
    if version > SCHEMA_VERSION {
        return Err(Error::NewerVersion {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    let ours = match version {
        0 => int("SELECT count(*) FROM sqlite_master")? == 0,
        _ => int("PRAGMA application_id")? == APPLICATION_ID,
    };
    if ours {
        Ok(version)
    } else {
        Err(Error::ForeignDatabase)
    }
}

/// 잠금, -wal, -shm 없이 읽는 SQLite URI. 구분자까지 모두 `%XX`로 바꿔
/// Windows 경로와 `?`, `#`, `%`가 든 이름도 그대로 전달한다.
fn immutable_uri(path: &Path) -> Result<String> {
    let mut uri = String::from("file:");
    for b in path.to_str().ok_or(Error::NonUnicodePath)?.bytes() {
        write!(uri, "%{b:02X}").expect("String 쓰기는 실패하지 않는다");
    }
    uri.push_str("?immutable=1");
    Ok(uri)
}
