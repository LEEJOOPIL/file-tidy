use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use file_tidy_core::{
    Error,
    platform::FileIds,
    walk::{Walk, walk},
};
use tempfile::{TempDir, tempdir};
use unicode_normalization::UnicodeNormalization;

// 아래 도우미는 임시 폴더의 파일만 다룬다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn put(path: &Path, content: &[u8]) {
    std::fs::write(path, content).unwrap();
}

#[allow(clippy::disallowed_methods)]
fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    std::fs::read(path)
}

#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn set_modified(path: &Path, time: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

#[cfg(unix)]
#[allow(clippy::disallowed_methods)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

fn mkdir(path: PathBuf) -> PathBuf {
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

fn link_file(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, link).unwrap();
}

/// 폴더 목록이나 파일 내용을 읽지 못하게 하고, 끝나면 되돌린다.
/// `TempDir`보다 뒤에 선언해야 임시 폴더를 지우기 전에 되돌린다.
struct Denied(PathBuf);

impl Denied {
    fn new(path: &Path) -> Self {
        let guard = Self(path.to_path_buf());
        guard.set(true);
        guard
    }

    #[cfg(unix)]
    fn set(&self, denied: bool) {
        let result = set_mode(&self.0, if denied { 0o000 } else { 0o700 });
        assert!(result.is_ok() || std::thread::panicking(), "{result:?}");
    }

    #[cfg(windows)]
    fn set(&self, denied: bool) {
        // S-1-1-0은 Everyone, RD는 폴더 목록·파일 내용 읽기 권한이다.
        let args = if denied {
            ["/deny", "*S-1-1-0:(RD)"]
        } else {
            ["/remove:d", "*S-1-1-0"]
        };
        let output = std::process::Command::new("icacls")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success() || std::thread::panicking(),
            "{output:?}"
        );
    }
}

impl Drop for Denied {
    fn drop(&mut self) {
        self.set(false);
    }
}

fn walk_all(root: &Path) -> Walk {
    walk(root, FileIds::Off, || false).unwrap()
}

/// 찾은 파일의 경로. 순서는 정해져 있지 않으므로 정렬한다.
fn found(walk: &Walk) -> Vec<PathBuf> {
    let mut paths: Vec<_> = walk.files.iter().map(|f| PathBuf::from(&f.path)).collect();
    paths.sort();
    paths
}

fn unseen_paths(walk: &Walk) -> Vec<PathBuf> {
    let mut paths: Vec<_> = walk.unseen.iter().map(|u| u.path.clone()).collect();
    paths.sort();
    paths
}

fn links(walk: &Walk) -> Vec<PathBuf> {
    let mut paths = walk.links.clone();
    paths.sort();
    paths
}

fn assert_all_unseen_are(walk: &Walk, kind: ErrorKind) {
    for unseen in &walk.unseen {
        assert!(
            matches!(&unseen.reason, Error::Io(e) if e.kind() == kind),
            "{unseen:?}"
        );
    }
}

/// 파일 시스템이 이름의 정규화 형태를 바꿀 수 있으므로 디스크에 있는 철자를 돌려준다.
fn on_disk(folder: &Path, name: &str) -> PathBuf {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            let actual = p.file_name().unwrap().to_str().unwrap();
            actual.nfc().eq(name.nfc())
        })
        .unwrap()
}

#[test]
fn finds_nested_and_korean_names() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let nfc = "한글.txt";
    let nfd: String = "문서.txt".nfd().collect();
    assert_ne!(nfd, "문서.txt");

    mkdir(root.join("빈 폴더"));
    mkdir(root.join("계약").join("2026"));
    let outer = on_disk(root, "계약");
    let inner = outer.join("2026");
    let mut expected = Vec::new();
    for (folder, name, content) in [
        (root, "a.txt", "1"),
        (root, "empty", ""),
        (outer.as_path(), nfc, "22"),
        (inner.as_path(), nfd.as_str(), "333"),
        (inner.as_path(), nfc, "4444"),
    ] {
        put(&folder.join(name), content.as_bytes());
        let path = on_disk(folder, name);
        expected.push((
            path.to_str().unwrap().to_owned(),
            path.file_name().unwrap().to_str().unwrap().to_owned(),
            content.len() as i64,
        ));
    }
    expected.sort();

    let walk = walk_all(root);
    let mut actual: Vec<_> = walk
        .files
        .iter()
        .map(|f| (f.path.clone(), f.name.clone(), f.size))
        .collect();
    actual.sort();
    assert_eq!(actual, expected);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

#[test]
fn walks_deep_folders() {
    let dir = tempdir().unwrap();
    let mut deep = dir.path().to_path_buf();
    deep.extend(std::iter::repeat_n("d", 300));
    let file = mkdir(deep).join("f");
    // Windows의 기존 경로 길이 제한(260자)도 넘는다.
    assert!(file.as_os_str().len() > 260);
    put(&file, b"");

    let walk = walk_all(dir.path());
    assert_eq!(found(&walk), [file]);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

/// 링크가 없는 파일 하나와 바깥 폴더. 링크를 따라가면 `outside`의 파일이 결과에 섞인다.
fn tree_with_outside() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempdir().unwrap();
    let root = mkdir(dir.path().join("root"));
    let outside = mkdir(dir.path().join("outside"));
    put(&outside.join("out.txt"), b"out");
    let file = mkdir(root.join("sub")).join("in.txt");
    put(&file, b"in");
    (dir, root, outside, file)
}

#[test]
fn does_not_follow_symlinks() {
    let (_dir, root, outside, file) = tree_with_outside();
    let (cycle, folder) = (root.join("sub").join("cycle"), root.join("outside"));
    let link = root.join("link.txt");
    link_dir(&root, &cycle);
    link_dir(&outside, &folder);
    link_file(&outside.join("out.txt"), &link);

    let walk = walk_all(&root);
    assert_eq!(found(&walk), [file]);
    assert_eq!(links(&walk), [link, folder, cycle]);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

#[cfg(windows)]
fn junction(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    // 정션이 실제로 대상 폴더로 이어지는지 확인한다.
    assert!(std::fs::read_dir(link).unwrap().next().is_some());
}

#[cfg(windows)]
#[test]
fn does_not_follow_junctions() {
    let (_dir, root, outside, file) = tree_with_outside();
    let (cycle, folder) = (root.join("sub").join("cycle"), root.join("outside"));
    junction(&root, &cycle);
    junction(&outside, &folder);

    let walk = walk_all(&root);
    assert_eq!(found(&walk), [file]);
    assert_eq!(links(&walk), [folder, cycle]);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

/// `\\?\` 경로의 임시 폴더와 같은 폴더의 보통 경로.
/// 점이나 공백으로 끝나는 이름은 `\\?\` 경로로만 만들고 지울 수 있다.
#[cfg(windows)]
fn verbatim_tempdir() -> (TempDir, PathBuf) {
    let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(base).unwrap();
    let plain = dir.path().to_str().unwrap().strip_prefix(r"\\?\").unwrap();
    let plain = PathBuf::from(plain);
    (dir, plain)
}

#[cfg(windows)]
#[test]
fn tells_names_with_trailing_dot_or_space_apart() {
    let (dir, plain) = verbatim_tempdir();
    let names = ["foo", "foo ", "foo."];
    for (i, name) in names.iter().enumerate() {
        let folder = mkdir(dir.path().join(name));
        put(&folder.join(format!("{i}.txt")), b"x");
    }
    for root in [plain.as_path(), dir.path()] {
        let walk = walk_all(root);
        let expected = [0, 1, 2].map(|i| root.join(names[i]).join(format!("{i}.txt")));
        assert_eq!(found(&walk), expected);
        assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
    }
}

/// `bar.`를 보통 경로로 읽으면 옆의 정션 `bar`를 거쳐 바깥으로 나간다.
#[cfg(windows)]
#[test]
fn does_not_leave_through_a_name_with_trailing_dot() {
    let (dir, plain) = verbatim_tempdir();
    let outside = mkdir(plain.join("outside"));
    put(&outside.join("out.txt"), b"out");
    let root = mkdir(plain.join("root"));
    let folder = mkdir(dir.path().join("root").join("bar."));
    put(&folder.join("in.txt"), b"in");
    junction(&outside, &root.join("bar"));

    let walk = walk_all(&root);
    assert_eq!(found(&walk), [root.join("bar.").join("in.txt")]);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

#[test]
fn walks_a_root_that_is_a_link() {
    let (dir, root, _outside, _file) = tree_with_outside();
    let link = dir.path().join("link");
    link_dir(&root, &link);

    let walk = walk_all(&link);
    // 경로는 링크의 대상이 아니라 넘겨받은 폴더 아래로 나온다.
    assert_eq!(found(&walk), [link.join("sub").join("in.txt")]);
    assert!(walk.links.is_empty(), "{:?}", walk.links);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

#[test]
fn records_denied_folder_and_continues() {
    let dir = tempdir().unwrap();
    let mut expected = Vec::new();
    for name in ["a", "m", "z"] {
        let file = mkdir(dir.path().join(name)).join("f.txt");
        put(&file, b"x");
        expected.push(file);
    }
    let denied = dir.path().join("m");
    expected.remove(1);
    let _guard = Denied::new(&denied);
    let err = std::fs::read_dir(&denied).expect_err("거부되어야 한다");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);

    let walk = walk_all(dir.path());
    assert_eq!(found(&walk), expected);
    assert_eq!(unseen_paths(&walk), [denied]);
    assert_all_unseen_are(&walk, ErrorKind::PermissionDenied);
}

/// 목록 정보만 쓰므로 내용을 읽을 수 없는 파일도 나온다.
#[test]
fn lists_a_file_that_cannot_be_read() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("secret.bin");
    put(&file, b"12345");
    let _guard = Denied::new(&file);
    let err = read(&file).expect_err("거부되어야 한다");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);

    let walk = walk_all(dir.path());
    assert_eq!(found(&walk), [file]);
    assert_eq!(walk.files[0].size, 5);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
}

/// 이름은 보이지만 크기와 시각을 알 수 없는 항목.
#[cfg(unix)]
#[test]
fn records_entries_without_metadata() {
    let dir = tempdir().unwrap();
    let seen = dir.path().join("seen.txt");
    put(&seen, b"x");
    let folder = mkdir(dir.path().join("listed"));
    let (file, sub) = (folder.join("f.txt"), mkdir(folder.join("sub")));
    put(&file, b"x");
    let _guard = Denied::new(&folder);
    set_mode(&folder, 0o444).unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    let err = std::fs::symlink_metadata(&file).expect_err("거부되어야 한다");
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);

    let walk = walk_all(dir.path());
    assert_eq!(found(&walk), [seen]);
    assert_eq!(unseen_paths(&walk), [file, sub]);
    assert_all_unseen_are(&walk, ErrorKind::PermissionDenied);
}

#[test]
fn records_missing_root() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing");
    let walk = walk_all(&missing);
    assert!(walk.files.is_empty(), "{:?}", walk.files);
    // `Path`의 비교는 끝의 구분자를 무시한다. 넘겨받은 철자 그대로인지 본다.
    assert_eq!(walk.unseen.len(), 1);
    assert_eq!(walk.unseen[0].path.as_os_str(), missing.as_os_str());
    assert_all_unseen_are(&walk, ErrorKind::NotFound);
}

#[cfg(windows)]
#[test]
fn records_non_unicode_names() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let dir = tempdir().unwrap();
    // 짝이 없는 서로게이트. NTFS는 허용하지만 유니코드 문자열로는 나타낼 수 없다.
    let bad = |first: char| {
        dir.path()
            .join(OsString::from_wide(&[first as u16, 0xD800]))
    };
    let (file, folder) = (bad('a'), mkdir(bad('b')));
    put(&file, b"x");
    put(&folder.join("inside.txt"), b"x");
    let seen = dir.path().join("seen.txt");
    put(&seen, b"x");

    let walk = walk_all(dir.path());
    assert_eq!(found(&walk), [seen]);
    // 폴더 안의 파일은 따로 남기지 않는다. 폴더 아래 전체를 확인하지 못했다는 뜻이다.
    assert_eq!(unseen_paths(&walk), [file, folder]);
    for unseen in &walk.unseen {
        assert!(matches!(unseen.reason, Error::NonUnicodePath), "{unseen:?}");
    }
}

#[test]
fn stops_when_cancelled() {
    let dir = tempdir().unwrap();
    let mut entries = 0;
    for folder in ["a", "b"] {
        let folder = mkdir(dir.path().join(folder));
        entries += 1;
        for file in ["1", "2", "3"] {
            put(&folder.join(file), b"x");
            entries += 1;
        }
    }

    let mut total = 0;
    let full = walk(dir.path(), FileIds::Off, || {
        total += 1;
        false
    })
    .unwrap();
    assert_eq!(full.files.len(), 6);
    assert!(total >= entries, "{total} < {entries}");

    for k in 1..=total {
        let mut calls = 0;
        let result = walk(dir.path(), FileIds::Off, || {
            calls += 1;
            calls == k
        });
        assert!(matches!(result, Err(Error::Cancelled)), "{k}: {result:?}");
        assert_eq!(calls, k);
    }
}

#[test]
fn converts_modified_time() {
    let dir = tempdir().unwrap();
    let epoch = SystemTime::UNIX_EPOCH;
    // 밀리초보다 작은 부분은 0 쪽으로 버린다.
    let part = Duration::from_micros(900);
    for (time, expected) in [
        (
            epoch + Duration::from_millis(1_700_000_000_123) + part,
            1_700_000_000_123,
        ),
        (epoch - Duration::from_millis(1500), -1500),
        (epoch - Duration::from_millis(1500) - part, -1500),
    ] {
        let file = dir.path().join("f");
        put(&file, b"x");
        set_modified(&file, time);
        // 파일 시스템이 시각을 그대로 저장했는지 먼저 확인한다.
        let stored = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(stored, time);

        let walk = walk_all(dir.path());
        assert_eq!(walk.files.len(), 1);
        assert_eq!(walk.files[0].modified_ms, expected);
    }
}

/// 상대 경로마다 (파일 내용, 수정 시각). 폴더는 내용이 없다.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Option<Vec<u8>>, SystemTime)> {
    let mut entries = BTreeMap::new();
    let mut paths = vec![root.to_path_buf()];
    while let Some(path) = paths.pop() {
        let metadata = std::fs::metadata(&path).unwrap();
        let content = if metadata.is_dir() {
            paths.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            None
        } else {
            Some(read(&path).unwrap())
        };
        let relative = path.strip_prefix(root).unwrap().to_path_buf();
        entries.insert(relative, (content, metadata.modified().unwrap()));
    }
    entries
}

/// 표시만 한 것이라 실제로 내려받을 파일은 아니다.
#[cfg(windows)]
#[test]
fn marks_offline_files() {
    use std::os::windows::fs::MetadataExt;
    let dir = tempdir().unwrap();
    let (local, offline) = (dir.path().join("local.txt"), dir.path().join("offline.txt"));
    put(&local, b"1");
    put(&offline, b"22");
    let before = snapshot(dir.path());
    let output = std::process::Command::new("attrib")
        .arg("+O")
        .arg(&offline)
        .output()
        .unwrap();
    // attrib는 실패해도 0으로 끝날 수 있어 속성도 확인한다.
    assert!(output.status.success(), "{output:?}");
    let attributes = std::fs::metadata(&offline).unwrap().file_attributes();
    assert_ne!(attributes & 0x1000, 0, "{output:?}");

    let walk = walk_all(dir.path());
    let mut marks: Vec<_> = walk
        .files
        .iter()
        .map(|f| (PathBuf::from(&f.path), f.online_only))
        .collect();
    marks.sort();
    assert_eq!(marks, [(local, false), (offline, true)]);
    assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn leaves_files_unchanged() {
    let dir = tempdir().unwrap();
    let sub = mkdir(dir.path().join("하위"));
    put(&dir.path().join("a.bin"), &[0, 255, 7]);
    put(&dir.path().join("empty"), b"");
    put(&sub.join("한글.txt"), "내용".as_bytes());
    let before = snapshot(dir.path());
    assert_eq!(before.len(), 5);

    for ids in [FileIds::Off, FileIds::On] {
        let walk = walk(dir.path(), ids, || false).unwrap();
        assert_eq!(walk.files.len(), 3);
        // 끄면 어디서나, 켜도 Windows가 아니면 모두 `None`이다.
        let expected = cfg!(windows) && ids == FileIds::On;
        for file in &walk.files {
            assert_eq!(file.file_id.is_some(), expected, "{ids:?}: {file:?}");
        }
        assert_eq!(snapshot(dir.path()), before);
    }
}

#[cfg(windows)]
mod file_ids {
    use file_tidy_core::platform::FileId;

    use super::*;

    /// 켜고 훑어 파일마다 ID를 돌려준다.
    fn ids(root: &Path) -> BTreeMap<PathBuf, Option<FileId>> {
        let walk = walk(root, FileIds::On, || false).unwrap();
        assert!(walk.unseen.is_empty(), "{:?}", walk.unseen);
        walk.files
            .iter()
            .map(|f| (PathBuf::from(&f.path), f.file_id))
            .collect()
    }

    // 임시 폴더의 파일만 옮긴다. 사용자 파일이 아니므로 허용한다.
    #[allow(clippy::disallowed_methods)]
    fn rename(from: &Path, to: &Path) {
        std::fs::rename(from, to).unwrap();
    }

    /// Windows에 들어 있는 도구가 알려 주는 ID. 안내문은 언어마다 달라 숫자만 찾는다.
    fn fsutil_id(path: &Path) -> u128 {
        let output = std::process::Command::new("fsutil")
            .args(["file", "queryFileID"])
            .arg(path)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stdout);
        let (_, hex) = text.split_once("0x").unwrap();
        let end = hex.find(|c: char| !c.is_ascii_hexdigit());
        u128::from_str_radix(&hex[..end.unwrap_or(hex.len())], 16).unwrap()
    }

    #[test]
    fn file_id_survives_rename_and_move() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let (old, other) = (root.join("old.txt"), root.join("other.txt"));
        put(&old, b"1");
        put(&other, b"1");
        let before = ids(root);
        let id = before[&old].unwrap();
        let other_id = before[&other].unwrap();
        assert_ne!(id.id, other_id.id);
        assert_eq!(id.volume_serial, other_id.volume_serial);
        assert_eq!(u128::from_le_bytes(id.id), fsutil_id(&old));

        let renamed = root.join("새 이름.txt");
        rename(&old, &renamed);
        assert_eq!(ids(root)[&renamed], Some(id));

        let moved = mkdir(root.join("하위")).join("moved.txt");
        rename(&renamed, &moved);
        let after = ids(root);
        assert_eq!(after[&moved], Some(id));
        assert_eq!(after[&other], Some(other_id));
    }

    #[test]
    fn gives_ids_on_long_paths() {
        let dir = tempdir().unwrap();
        let mut deep = dir.path().to_path_buf();
        deep.extend(std::iter::repeat_n("d", 300));
        let file = mkdir(deep).join("f");
        assert!(file.as_os_str().len() > 260);
        put(&file, b"");
        assert!(ids(dir.path())[&file].is_some());
    }

    #[test]
    fn gives_each_similar_name_its_own_id() {
        let (dir, plain) = verbatim_tempdir();
        for folder in ["foo", "foo ", "foo."] {
            put(&mkdir(dir.path().join(folder)).join("same.txt"), b"x");
        }
        let ids: Vec<_> = ids(&plain).into_values().map(Option::unwrap).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
    }

    /// 파일을 열지 않으므로 읽을 수 없는 파일의 ID도 나온다.
    #[test]
    fn gives_id_of_a_file_that_cannot_be_read() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("secret.bin");
        put(&file, b"12345");
        let _guard = Denied::new(&file);
        let err = read(&file).expect_err("거부되어야 한다");
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        assert!(ids(dir.path())[&file].is_some());
    }

    /// 네트워크 경로에서는 켜도 ID를 얻지 않고 파일만 찾는다.
    #[test]
    fn network_paths_have_no_ids() {
        let (dir, plain) = verbatim_tempdir();
        put(&dir.path().join("f.txt"), b"x");
        let plain = plain.to_str().unwrap();
        let (drive, rest) = plain.split_once(':').unwrap();
        let share = PathBuf::from(format!(r"\\localhost\{drive}${rest}"));
        assert_eq!(ids(&share), BTreeMap::from([(share.join("f.txt"), None)]));
    }
}
