//! 앱의 상태와 시작 순서. 창을 쓰지 않아서 폴더만 있으면 테스트할 수 있다.

use std::{
    fs, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use file_tidy_core::{
    Connection, Error,
    backup::{self, Outcome},
    db,
};
use serde::Serialize;

use crate::message::{self, Message, NOT_CONTENT};

/// 한 번에 하나만 하는 작업.
#[derive(Clone, Copy)]
enum Job {
    /// DB를 열고 백업한다.
    Startup,
}

enum Phase {
    Opening,
    Ready,
    /// DB를 쓸 수 없어 전체 화면 안내만 보인다.
    Blocked(Message),
}

struct Inner {
    phase: Phase,
    job: Option<Job>,
    /// 이번에 켜서 백업한 결과. `KeptUnmarked`면 답을 받을 때까지 태그와 메모를 고치게
    /// 하면 안 되므로 문구로 바꾸지 않고 그대로 둔다.
    backup: Option<Result<Outcome, Message>>,
}

pub struct AppState {
    inner: Mutex<Inner>,
    /// 작업이 쓰는 연결. 작업하는 동안 잠겨 있다.
    writer: Mutex<Option<Connection>>,
    /// 작업하는 동안에도 읽을 수 있는 연결.
    reader: Mutex<Option<Connection>>,
}

/// 화면이 그릴 내용 전부. 화면은 새로고침해도 이것만으로 다시 그린다.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: &'static str,
    /// 곧 바뀌므로 화면이 다시 물어야 하는지.
    busy: bool,
    progress: &'static str,
    notice: Option<Message>,
    problem: Option<Message>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                phase: Phase::Opening,
                job: None,
                backup: None,
            }),
            writer: Mutex::new(None),
            reader: Mutex::new(None),
        }
    }

    pub fn status(&self) -> Status {
        let inner = lock(&self.inner);
        let (phase, progress) = match (&inner.phase, inner.job) {
            (Phase::Opening, _) => ("opening", message::OPENING),
            (Phase::Ready, Some(Job::Startup)) => ("ready", message::CHECKING_BACKUP),
            (Phase::Ready, None) => ("ready", message::READY),
            (Phase::Blocked(_), _) => ("blocked", ""),
        };
        let problem = match &inner.phase {
            Phase::Blocked(m) => Some(m.clone()),
            _ => None,
        };
        let notice = match &inner.backup {
            Some(Ok(outcome)) => message::backup_outcome(*outcome),
            Some(Err(m)) => Some(m.clone()),
            None => None,
        };
        Status {
            phase,
            busy: phase == "opening" || inner.job.is_some(),
            progress,
            notice,
            problem,
        }
    }

    /// `folder`의 DB를 열고 하루에 한 번 백업한다. 오래 걸릴 수 있어 화면 스레드에서
    /// 부르지 않는다.
    pub fn start(&self, folder: &Path) {
        self.run(|| self.open_and_back_up(folder));
    }

    /// DB를 쓰지 못하게 하고 전체 화면 안내를 보인다.
    pub fn block(&self, problem: Message) {
        lock(&self.inner).phase = Phase::Blocked(problem);
    }

    /// 시작하는 작업을 하고, 실패하거나 패닉하면 막는다.
    fn run(&self, work: impl FnOnce() -> Result<(), Message>) {
        let Some(_job) = self.begin(Job::Startup) else {
            return;
        };
        // 여는 중에 패닉해도 화면이 "여는 중"에 머물지 않게 한다.
        let result = catch_unwind(AssertUnwindSafe(work));
        if let Err(problem) = result.unwrap_or_else(|_| Err(message::crashed())) {
            // 연결을 닫으면 SQLite가 -wal을 손상된 DB에 합칠 수 있어 일부러 닫지 않는다.
            // 앱이 끝나면 운영체제가 파일을 놓는다.
            mem::forget(lock(&self.reader).take());
            mem::forget(lock(&self.writer).take());
            self.block(problem);
        }
    }

    /// 다른 작업이 없으면 등록한다. 가드를 버리면 풀린다.
    fn begin(&self, job: Job) -> Option<JobGuard<'_>> {
        let mut inner = lock(&self.inner);
        if inner.job.is_some() {
            return None;
        }
        inner.job = Some(job);
        Some(JobGuard(self))
    }

    fn open_and_back_up(&self, folder: &Path) -> Result<(), Message> {
        let (path, copy) = (folder.join("meta.db"), folder.join("meta-backup.db"));
        let failed = |e: Error| message::open_failed(&e, has_backup(&copy));

        fs::create_dir_all(folder).map_err(|e| failed(e.into()))?;
        // 새 DB를 두 연결이 동시에 만들면 실패할 수 있어 차례로 연다.
        let mut writer = lock(&self.writer);
        let writer = writer.insert(db::open(&path).map_err(failed)?);
        *lock(&self.reader) = Some(db::open(&path).map_err(failed)?);
        lock(&self.inner).phase = Phase::Ready;

        let backup = match backup::daily(writer, &copy) {
            Ok(outcome) => Ok(outcome),
            Err(e) if can_go_on(&e) => Err(message::backup_failed(&e)),
            Err(e) => return Err(message::check_failed(&e, has_backup(&copy))),
        };
        lock(&self.inner).backup = Some(backup);
        Ok(())
    }
}

struct JobGuard<'a>(&'a AppState);

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        lock(&self.0.inner).job = None;
    }
}

/// 잠근 채 패닉한 스레드가 있어도 계속 쓴다. 여기 있는 값은 한 번에 통째로 바꾼다.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 내용이 있는 백업 파일이 있는지. 백업하지 못하면 빈 파일만 남기도 한다.
fn has_backup(copy: &Path) -> bool {
    fs::metadata(copy).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// `backup::daily`의 오류 가운데 DB의 손상이 아니라서 계속 써도 되는 것.
/// 여기에 없는 오류는 지금 DB의 내용을 읽지 못했다는 뜻일 수 있다.
fn can_go_on(error: &Error) -> bool {
    match error {
        Error::DamagedBackup
        | Error::Io(_)
        | Error::ForeignDatabase
        | Error::NewerVersion { .. } => true,
        _ => message::sqlite_code(error).is_some_and(|code| NOT_CONTENT.contains(&code)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use file_tidy_core::annotate::set_memo;
    use tempfile::TempDir;

    use super::*;
    use crate::message::{
        BUSY, CANT_OPEN, FULL, IO, LOCKED, NO_MEMORY, PERMISSION, PROTOCOL, READ_ONLY,
    };

    // 아래 도우미는 임시 폴더의 DB 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
    #[allow(clippy::disallowed_methods)]
    fn bytes(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    #[allow(clippy::disallowed_methods)]
    fn put(path: &Path, content: &[u8]) {
        std::fs::write(path, content).unwrap();
    }

    #[allow(clippy::disallowed_methods)]
    fn set_read_only(path: &Path, read_only: bool) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    struct Data(TempDir);

    impl Data {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        /// 메모가 네 개인 DB와 그 백업이 있는 상태.
        fn with_backup() -> Self {
            let data = Self::new();
            let conn = data.open();
            conn.execute("INSERT INTO roots (id, path) VALUES (1, 'r')", [])
                .unwrap();
            for id in 1..=4 {
                conn.execute(
                    "INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms)
                     VALUES (?1, 1, ?1, ?1, ?1, ?1, 1, 1)",
                    [id],
                )
                .unwrap();
                set_memo(&conn, id, "", "메모").unwrap();
            }
            assert_eq!(backup::daily(&conn, &data.copy()).unwrap(), Outcome::Made);
            conn.close().unwrap();
            data
        }

        /// 실제 앱처럼 아직 없는 폴더를 쓴다.
        fn folder(&self) -> PathBuf {
            self.0.path().join("앱 데이터").join("file-tidy")
        }

        fn db(&self) -> PathBuf {
            self.folder().join("meta.db")
        }

        fn copy(&self) -> PathBuf {
            self.folder().join("meta-backup.db")
        }

        fn open(&self) -> Connection {
            fs::create_dir_all(self.folder()).unwrap();
            db::open(&self.db()).unwrap()
        }

        fn start(&self) -> AppState {
            let state = AppState::new();
            state.start(&self.folder());
            assert!(!state.status().busy);
            state
        }

        /// 첫 쪽만 남기고 망가뜨린다. 이런 파일도 열 수는 있다.
        fn damage_after_first_page(path: &Path) {
            let mut content = bytes(path);
            content[4096..].fill(0xAA);
            put(path, &content);
        }
    }

    fn problem(state: &AppState) -> Message {
        let status = state.status();
        assert_eq!(status.phase, "blocked");
        assert_eq!(status.progress, "");
        status.problem.unwrap()
    }

    fn notice(state: &AppState) -> Option<Message> {
        let status = state.status();
        assert_eq!(status.phase, "ready");
        assert_eq!(status.progress, message::READY);
        assert_eq!(status.problem, None);
        status.notice
    }

    fn stored(state: &AppState) -> Option<Outcome> {
        match &lock(&state.inner).backup {
            Some(Ok(outcome)) => Some(*outcome),
            _ => None,
        }
    }

    #[test]
    fn first_start_makes_db_and_copy() {
        let data = Data::new();
        assert_eq!(AppState::new().status().phase, "opening");
        assert!(AppState::new().status().busy);

        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(stored(&state), Some(Outcome::Made));
        assert!(has_backup(&data.copy()));
        for conn in [&state.writer, &state.reader] {
            let conn = lock(conn);
            let version: i64 = conn
                .as_ref()
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, db::SCHEMA_VERSION);
        }
        // 두 연결은 같은 DB를 본다.
        lock(&state.writer)
            .as_ref()
            .unwrap()
            .execute("INSERT INTO roots (path) VALUES ('r')", [])
            .unwrap();
        let roots: i64 = lock(&state.reader)
            .as_ref()
            .unwrap()
            .query_row("SELECT count(*) FROM roots", [], |r| r.get(0))
            .unwrap();
        assert_eq!(roots, 1);
        drop(state);

        let state = data.start();
        assert_eq!(notice(&state), None);
        assert_eq!(stored(&state), Some(Outcome::AlreadyMade));
    }

    #[test]
    fn damaged_db_blocks_everything_and_keeps_bytes() {
        // 열 때 드러나는 손상과, 열린 뒤 백업하다 드러나는 손상.
        for damage in [
            (|path| put(path, &[0xAA; 8192])) as fn(&Path),
            Data::damage_after_first_page,
        ] {
            let data = Data::with_backup();
            damage(&data.db());
            let before = (bytes(&data.db()), bytes(&data.copy()));

            let state = data.start();
            let shown = problem(&state);
            assert_eq!(shown, message::open_failed(&Error::DamagedDatabase, true));
            assert!(!shown.steps.is_empty());
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before);
            // 앱을 끄거나 다시 켜도 그대로다.
            drop(state);
            assert_eq!(problem(&data.start()), shown);
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before);
        }
    }

    /// 백업이 없으면 손상된 DB가 태그와 메모를 건질 마지막 파일이다.
    #[test]
    fn damaged_db_without_a_backup_is_not_moved() {
        let data = Data::with_backup();
        // 백업하지 못하고 남은 빈 파일도 백업이 아니다.
        put(&data.copy(), b"");
        Data::damage_after_first_page(&data.db());
        for _ in 0..2 {
            let shown = problem(&data.start());
            assert_eq!(shown, message::open_failed(&Error::DamagedDatabase, false));
            assert!(shown.steps.is_empty() && !shown.open_folder);
        }
    }

    /// 안내한 순서대로 하면 백업에 태그와 메모가 있다고 알린다.
    #[test]
    fn moving_the_damaged_db_reports_what_the_backup_has() {
        let old = Data::with_backup();
        Data::damage_after_first_page(&old.db());
        problem(&old.start());
        // 막힌 연결은 테스트가 끝날 때까지 열려 있어 Windows에서는 DB를 옮길 수 없다.
        // 옮긴 뒤와 똑같이 백업만 있는 폴더를 만든다.
        let data = Data::new();
        fs::create_dir_all(data.folder()).unwrap();
        put(&data.copy(), &bytes(&old.copy()));
        let state = data.start();
        assert_eq!(stored(&state), Some(Outcome::Kept { lost: 4, total: 4 }));
    }

    #[test]
    fn db_that_cannot_be_opened_is_not_called_damaged() {
        let data = Data::with_backup();
        data.open()
            .pragma_update(None, "user_version", db::SCHEMA_VERSION + 1)
            .unwrap();
        let shown = problem(&data.start());
        assert!(shown.title.contains("새로운 버전"), "{shown:?}");

        // 폴더를 만들 자리에 파일이 있다.
        let data = Data::new();
        put(&data.0.path().join("앱 데이터"), b"");
        let shown = problem(&data.start());
        assert!(shown.steps.is_empty(), "{shown:?}");
        assert!(!shown.title.contains("손상"), "{shown:?}");
    }

    #[test]
    fn kept_is_reported_every_start() {
        let data = Data::with_backup();
        let conn = data.open();
        for id in 1..=3 {
            set_memo(&conn, id, "메모", "").unwrap();
        }
        conn.close().unwrap();
        let kept = Outcome::Kept { lost: 3, total: 4 };
        for _ in 0..3 {
            let state = data.start();
            assert_eq!(stored(&state), Some(kept));
            assert_eq!(notice(&state), message::backup_outcome(kept));
            assert!(notice(&state).is_some());
        }
    }

    #[test]
    fn kept_unmarked_is_reported() {
        let data = Data::with_backup();
        let conn = data.open();
        conn.execute("UPDATE files SET memo = ''", []).unwrap();
        conn.close().unwrap();
        let before = bytes(&data.copy());
        set_read_only(&data.copy(), true);
        let state = data.start();
        // Windows에서는 읽기 전용 파일이 있으면 임시 폴더를 지울 수 없다.
        set_read_only(&data.copy(), false);

        let unmarked = Outcome::KeptUnmarked { lost: 4, total: 4 };
        assert_eq!(stored(&state), Some(unmarked));
        assert_eq!(notice(&state), message::backup_outcome(unmarked));
        assert_eq!(bytes(&data.copy()), before);
    }

    #[test]
    fn damaged_copy_is_kept() {
        let data = Data::with_backup();
        Data::damage_after_first_page(&data.copy());
        let before = bytes(&data.copy());
        let state = data.start();
        let expected = message::backup_failed(&Error::DamagedBackup);
        assert_eq!(notice(&state), Some(expected));
        assert_eq!(bytes(&data.copy()), before);
    }

    /// 손상되었지만 SQLite가 손상이라고 알려 주지 않는 내용.
    const BROKEN: [&str; 3] = [
        "UPDATE files SET path_key = CAST(x'ff' AS TEXT) WHERE id = 1",
        "DROP TABLE file_tags",
        "ALTER TABLE files DROP COLUMN volume_serial",
    ];

    /// 사본만 읽을 수 없는데 멀쩡한 DB를 옮기라고 하면 안 된다.
    #[test]
    fn unreadable_copy_does_not_block_the_db() {
        for sql in BROKEN
            .into_iter()
            .chain(["CREATE TABLE kept (lost, total); INSERT INTO kept VALUES ('a', 'b')"])
        {
            let data = Data::with_backup();
            let copy = Connection::open(data.copy()).unwrap();
            copy.execute_batch(sql).unwrap();
            copy.close().unwrap();
            let before = (bytes(&data.db()), bytes(&data.copy()));
            let state = data.start();
            let expected = message::backup_failed(&Error::DamagedBackup);
            assert_eq!(notice(&state), Some(expected), "{sql}");
            assert_eq!((bytes(&data.db()), bytes(&data.copy())), before, "{sql}");
        }
    }

    /// 손상되었다고 알려 주지 않는 오류도 계속 쓰게 두지 않는다.
    #[test]
    fn unknown_backup_error_blocks() {
        for sql in BROKEN {
            let data = Data::with_backup();
            let conn = data.open();
            conn.execute_batch(sql).unwrap();
            conn.close().unwrap();
            let before = bytes(&data.copy());
            let shown = problem(&data.start());
            assert!(shown.title.contains("손상되었을 수"), "{sql}: {shown:?}");
            assert_eq!(bytes(&data.copy()), before, "{sql}");
        }
    }

    /// 강제 종료된 뒤라 -wal이 남은 손상된 DB. 연결을 닫으면 -wal이 DB에 합쳐진다.
    #[test]
    fn blocked_db_keeps_its_wal() {
        let source = Data::with_backup();
        let conn = source.open();
        conn.execute("INSERT INTO roots (id, path) VALUES (2, 's')", [])
            .unwrap();
        let data = Data::new();
        fs::create_dir_all(data.folder()).unwrap();
        for name in ["meta.db", "meta.db-wal", "meta-backup.db"] {
            put(
                &data.folder().join(name),
                &bytes(&source.folder().join(name)),
            );
        }
        Data::damage_after_first_page(&data.db());
        let wal = data.folder().join("meta.db-wal");
        let files = || [data.db(), wal.clone(), data.copy()].map(|path| bytes(&path));
        let before = files();
        assert!(!before[1].is_empty());

        let state = data.start();
        problem(&state);
        assert_eq!(files(), before);
        drop(state);
        assert_eq!(files(), before);
    }

    #[test]
    fn page_keeps_asking_during_the_backup() {
        let state = AppState::new();
        state.run(|| {
            lock(&state.inner).phase = Phase::Ready;
            let status = state.status();
            assert_eq!((status.phase, status.busy), ("ready", true));
            assert_eq!(status.progress, message::CHECKING_BACKUP);
            Ok(())
        });
        assert_eq!(notice(&state), None);
        assert!(!state.status().busy);
    }

    #[test]
    fn only_known_backup_errors_let_the_user_go_on() {
        let data = Data::new();
        let conn = data.open();
        let fail = |sql: &str| Error::from(conn.execute_batch(sql).unwrap_err());

        let locked = {
            let other = data.open();
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            conn.busy_timeout(std::time::Duration::ZERO).unwrap();
            fail("BEGIN IMMEDIATE")
        };
        let cant_open = Connection::open(data.folder().join("없음/a.db")).unwrap_err();
        let full = fail(
            "PRAGMA max_page_count = 1;
             CREATE TABLE big (a);
             INSERT INTO big VALUES (zeroblob(1000000));",
        );
        let read_only = fail("PRAGMA query_only = 1; CREATE TABLE t (a)");
        for (error, code) in [
            (locked, BUSY),
            (cant_open.into(), CANT_OPEN),
            (full, FULL),
            (read_only, READ_ONLY),
            (Error::Sqlite(std::io::Error::other("").into()), IO),
        ] {
            assert_eq!(message::sqlite_code(&error), Some(code), "{error:?}");
            assert!(can_go_on(&error), "{error:?}");
        }
        // 테스트에서 일으키기 어려운 오류는 목록에 있는지만 본다.
        for code in [PERMISSION, LOCKED, NO_MEMORY, PROTOCOL] {
            assert!(NOT_CONTENT.contains(&code), "{code}");
        }
        for error in [
            Error::DamagedBackup,
            Error::Io(std::io::Error::other("")),
            Error::ForeignDatabase,
            Error::NewerVersion {
                found: 2,
                supported: 1,
            },
        ] {
            assert!(can_go_on(&error), "{error:?}");
        }
        let wrong_type = conn.query_row("SELECT 'a'", [], |r| r.get::<_, i64>(0));
        for error in [
            Error::DamagedDatabase,
            Error::NotADatabase,
            Error::BackupIsDatabase,
            fail("SELECT * FROM no_such_table"),
            wrong_type.unwrap_err().into(),
        ] {
            assert!(!can_go_on(&error), "{error:?}");
        }
    }

    #[test]
    fn panic_while_opening_is_shown_and_released() {
        let state = AppState::new();
        state.run(|| {
            assert!(state.begin(Job::Startup).is_none());
            let _writer = lock(&state.writer);
            let _inner = lock(&state.inner);
            panic!("테스트가 낸 패닉");
        });
        assert_eq!(problem(&state), message::crashed());
        assert!(!state.status().busy);
        assert!(lock(&state.writer).is_none());
    }

    #[test]
    fn panicked_job_is_released() {
        let state = AppState::new();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _job = state.begin(Job::Startup).unwrap();
            assert!(state.begin(Job::Startup).is_none());
            panic!("테스트가 낸 패닉");
        }));
        assert!(result.is_err());
        assert!(state.begin(Job::Startup).is_some());
    }

    /// 화면이 읽는 이름이 바뀌면 app.js도 함께 고쳐야 한다.
    #[test]
    fn status_has_the_fields_the_page_reads() {
        let state = AppState::new();
        state.block(message::crashed());
        let status = serde_json::to_value(state.status()).unwrap();
        assert_eq!(
            status,
            serde_json::json!({
                "phase": "blocked",
                "busy": false,
                "progress": "",
                "notice": null,
                "problem": {
                    "title": message::crashed().title,
                    "body": message::crashed().body,
                    "steps": [],
                    "openFolder": false,
                },
            })
        );
    }
}
