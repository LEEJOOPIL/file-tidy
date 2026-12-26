use std::{io::ErrorKind, path::Path};

use file_tidy_core::platform::online_only;
use tempfile::tempdir;

// 임시 폴더에만 쓴다. 사용자 파일이 아니므로 허용한다.
#[allow(clippy::disallowed_methods)]
fn put(path: &Path) {
    std::fs::write(path, b"x").unwrap();
}

fn error_kind(path: &Path) -> ErrorKind {
    online_only(path).expect_err("오류여야 한다").kind()
}

#[test]
fn local_file_is_not_online_only() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("한글 [1] 100%.txt");
    put(&path);
    assert!(!online_only(&path).unwrap());
}

#[test]
fn online_only_reports_a_missing_file() {
    let dir = tempdir().unwrap();
    for path in ["없음.txt", "없는 폴더/a.txt"] {
        let path = dir.path().join(path);
        assert_eq!(error_kind(&path), ErrorKind::NotFound, "{path:?}");
    }
}

#[test]
fn folder_is_not_a_file() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("폴더");
    std::fs::create_dir(&folder).unwrap();
    assert_eq!(error_kind(&folder), ErrorKind::NotFound);
}

/// 내용을 읽을 권한이 없는 파일도 확인할 수 있어야 한다. 파일을 열지 않는다는 뜻이다.
#[cfg(unix)]
#[test]
fn unreadable_file_is_not_opened() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.txt");
    put(&path);
    #[allow(clippy::disallowed_methods)]
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(!online_only(&path).unwrap());
}

/// 와일드카드에 맞는 다른 파일이 있어도 그 파일의 값을 돌려주면 안 된다.
#[cfg(windows)]
#[test]
fn wildcards_are_refused() {
    let dir = tempdir().unwrap();
    put(&dir.path().join("abc.txt"));
    for name in ["*", "a*", "ab?.txt", "a<", "ab>.txt", "abc\"txt", "a\0"] {
        let path = dir.path().join(name);
        assert_eq!(error_kind(&path), ErrorKind::InvalidInput, "{name:?}");
    }
}

/// 이름 끝의 점이나 공백을 떼고 다른 파일을 찾으면 안 된다.
#[cfg(windows)]
#[test]
fn trailing_dot_or_space_is_another_name() {
    let dir = tempdir().unwrap();
    put(&dir.path().join("a"));
    std::fs::create_dir(dir.path().join("b")).unwrap();
    put(&dir.path().join("b").join("c"));
    for name in ["a.", "a ", r"b.\c"] {
        let path = dir.path().join(name);
        assert_eq!(error_kind(&path), ErrorKind::NotFound, "{name:?}");
    }
}

/// `OFFLINE` 속성은 내려받기 프로그램 없이도 켤 수 있어 실제 파일로 확인할 수 있다.
#[cfg(windows)]
#[test]
fn offline_file_is_online_only() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.txt");
    put(&path);
    let status = std::process::Command::new("attrib")
        .arg("+O")
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(online_only(&path).unwrap());
}
