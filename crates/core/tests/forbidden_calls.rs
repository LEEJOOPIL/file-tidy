// SPEC-20261226-windows-ci AC-5
// clippy.toml의 금지 항목이 실제로 걸리는지 clippy로 확인한다.
// 항목 하나라도 걸리지 않으면 그 `expect`가 unfulfilled 오류를 낸다.
// clippy.toml에 항목을 추가하면 여기에도 추가한다.

// `never_called`는 컴파일만 하고 실행하지 않는다. 실제 파일을 건드리면 안 되기 때문이다.
#![allow(dead_code)]

use std::{
    fs::{FileTimes, Permissions},
    path::Path,
    time::SystemTime,
};

// 한쪽만 걸려도 통과하는 일이 없도록 expect를 타입마다 붙인다.
#[expect(clippy::disallowed_types)]
type FileProbe = std::fs::File;
#[expect(clippy::disallowed_types)]
type OpenOptionsProbe = std::fs::OpenOptions;

// 호출마다 따로 불러야 오류가 걸리지 않은 호출의 줄을 가리킨다.
macro_rules! forbidden {
    ($call:expr) => {
        #[expect(clippy::disallowed_methods)]
        let _ = $call;
    };
}

// 메서드를 부르려면 타입 이름도 써야 한다. 타입 lint는 위에서 따로 확인한다.
#[allow(clippy::disallowed_types)]
fn never_called(
    path: &Path,
    file: &std::fs::File,
    options: &std::fs::OpenOptions,
    permissions: &Permissions,
    times: FileTimes,
    time: SystemTime,
) {
    // 읽기
    forbidden!(std::fs::read(path));
    forbidden!(std::fs::read_to_string(path));
    forbidden!(std::fs::File::open(path));
    forbidden!(std::fs::File::options());
    forbidden!(std::fs::OpenOptions::new());
    forbidden!(std::fs::OpenOptions::open(options, path));
    // 쓰기와 복사
    forbidden!(std::fs::write(path, ""));
    forbidden!(std::fs::copy(path, path));
    forbidden!(std::fs::hard_link(path, path));
    forbidden!(std::fs::File::create(path));
    forbidden!(std::fs::File::create_new(path));
    forbidden!(std::fs::File::set_len(file, 0));
    // 이동과 삭제
    forbidden!(std::fs::rename(path, path));
    forbidden!(std::fs::remove_file(path));
    forbidden!(std::fs::remove_dir(path));
    forbidden!(std::fs::remove_dir_all(path));
    // 권한과 시각
    forbidden!(std::fs::set_permissions(path, permissions.clone()));
    forbidden!(std::fs::File::set_permissions(file, permissions.clone()));
    forbidden!(std::fs::set_times(path, times));
    forbidden!(std::fs::set_times_nofollow(path, times));
    forbidden!(std::fs::File::set_times(file, times));
    forbidden!(std::fs::File::set_modified(file, time));
}

/// 아래 함수는 Windows에서 파일 핸들을 연다. 폴더에는 써도 되어 `clippy.toml`로 막을 수 없으므로,
/// 끌어다 놓은 파일을 다루는 소스에 없는지 글자로 확인한다. 대신 `platform::find_entry`를 쓴다.
#[test]
fn organize_does_not_open_dropped_files() {
    let source = include_str!("../src/organize.rs");
    for call in [
        "fs::",
        "metadata(",
        "canonicalize(",
        "exists(",
        ".is_file(",
        ".is_dir(",
        ".is_symlink(",
    ] {
        assert!(!source.contains(call), "{call}");
    }
}
