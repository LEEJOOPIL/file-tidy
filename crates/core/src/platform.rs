//! 운영체제마다 다른 부분. 폴더만 열고 파일은 열지 않는다.

#[cfg(windows)]
use std::os::windows::io::OwnedHandle;
use std::{
    collections::HashMap,
    fs::DirEntry,
    io,
    path::{Path, PathBuf},
};

#[cfg(not(windows))]
use crate::walk::unix_ms;
use crate::{Error, Result};

/// 폴더를 읽을 때 쓸 경로. Windows에서는 `\\?\` 경로로 바꾼다.
/// 그래야 점이나 공백으로 끝나는 이름이 다른 이름으로 바뀌지 않는다.
#[cfg(windows)]
pub(crate) fn io_path(root: &Path) -> io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::{Component, Prefix},
    };
    let full = std::path::absolute(root)?;
    let Some(Component::Prefix(prefix)) = full.components().next() else {
        return Ok(full);
    };
    let (start, skip) = match prefix.kind() {
        Prefix::Disk(_) => (r"\\?\", 0),
        // `\\server\share`의 앞 두 글자를 바꾼다.
        Prefix::UNC(..) => (r"\\?\UNC\", 2),
        _ => return Ok(full),
    };
    let rest = full.as_os_str().encode_wide().skip(skip);
    let wide: Vec<u16> = start.encode_utf16().chain(rest).collect();
    Ok(OsString::from_wide(&wide).into())
}

#[cfg(not(windows))]
pub(crate) fn io_path(root: &Path) -> io::Result<PathBuf> {
    Ok(root.to_path_buf())
}

/// 내용이 이 PC에 없을 수 있다.
const OFFLINE: u32 = 0x1000;
/// 열기만 해도 내려받는다. 폴더 목록에서 얻은 값일 때만 이 뜻이다.
/// 핸들에서 얻은 값이면 확장 특성이 있다는 뜻이다.
const RECALL_ON_OPEN: u32 = 0x4_0000;
/// 읽으면 내려받는다. 폴더면 목록만 읽어도 공급자에게 요청이 갈 수 있다.
const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
#[cfg(windows)]
const DIRECTORY: u32 = 0x10;

/// 온라인 전용 파일인지. `attributes`는 폴더 목록에서 얻은 값이어야 한다.
pub(crate) fn is_online_only(attributes: u32) -> bool {
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// 들어가면 안 되는 폴더인지 본다. `attributes`는 폴더 목록에서 얻은 값이어야 한다.
/// OFFLINE만 있으면 목록은 이 PC에 있으므로 들어간다.
pub(crate) fn check_folder(attributes: u32) -> Result<()> {
    refuse(attributes & (RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS))
}

/// 훑을 폴더 자체를 본다. `attributes`는 핸들에서 얻은 값이다.
pub(crate) fn check_root(attributes: u32) -> Result<()> {
    refuse(attributes & RECALL_ON_DATA_ACCESS)
}

fn refuse(recall: u32) -> Result<()> {
    match recall {
        0 => Ok(()),
        _ => Err(Error::OnlineOnlyFolder),
    }
}

/// 폴더 목록에 들어 있는 속성. Windows가 아니면 0이다.
#[cfg(windows)]
pub(crate) fn listed_attributes(entry: &DirEntry) -> io::Result<u32> {
    use std::os::windows::fs::MetadataExt;
    Ok(entry.metadata()?.file_attributes())
}

#[cfg(not(windows))]
pub(crate) fn listed_attributes(_entry: &DirEntry) -> io::Result<u32> {
    Ok(0)
}

/// 열면 내려받기가 시작될 수 있는 온라인 전용 파일인지. 파일은 열지 않고 폴더 목록에 든
/// 값만 읽는다. 없거나 폴더면 `NotFound`다. Windows가 아니면 있는지만 본다.
pub fn online_only(path: &Path) -> io::Result<bool> {
    let entry = find_entry(path)?;
    if entry.is_folder {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(is_online_only(entry.attributes))
}

/// 폴더 목록에 들어 있는 항목 하나의 정보. 링크면 링크 자체의 것이다.
pub(crate) struct Listed {
    /// Windows에서는 폴더를 가리키는 링크도 폴더다.
    pub is_folder: bool,
    /// 훑기가 링크로 보는 것. Windows에서는 정션도 든다.
    pub is_link: bool,
    /// Windows가 아니면 0이다.
    pub attributes: u32,
    pub size: u64,
    /// 유닉스 시각(밀리초).
    pub modified_ms: i64,
}

/// `path`의 정보를 폴더 목록에서 찾는다. 항목은 열지 않는다. Windows에서
/// `fs::symlink_metadata`는 파일 핸들을 열므로 파일에는 이 함수를 쓴다.
#[cfg(windows)]
pub(crate) fn find_entry(path: &Path) -> io::Result<Listed> {
    // 드라이브만 `io_path`로 바꾸고 나머지는 그대로 붙인다. 전체를 넘기면 점이나 공백으로
    // 끝나는 이름이 다른 이름으로 바뀐다.
    let drive = path.ancestors().last().unwrap_or(path);
    let rest = path.strip_prefix(drive).unwrap_or(path);
    if has_wildcard(&rest.to_string_lossy()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let found = native::find_first(&io_path(drive)?.join(rest))?;
    let attributes = found.dwFileAttributes;
    let time = found.ftLastWriteTime;
    Ok(Listed {
        is_folder: attributes & DIRECTORY != 0,
        // 이 자리의 값은 REPARSE_POINT 속성이 있을 때만 태그다.
        is_link: is_link(attributes, found.dwReserved0),
        attributes,
        size: join_u32(found.nFileSizeHigh, found.nFileSizeLow),
        modified_ms: filetime_ms(join_u32(time.dwHighDateTime, time.dwLowDateTime)),
    })
}

#[cfg(not(windows))]
pub(crate) fn find_entry(path: &Path) -> io::Result<Listed> {
    // 링크가 가리키는 쪽은 보지 않는다. Windows에서도 링크 자체의 값을 읽는다.
    let metadata = std::fs::symlink_metadata(path)?;
    Ok(Listed {
        is_folder: metadata.is_dir(),
        is_link: metadata.is_symlink(),
        attributes: 0,
        size: metadata.len(),
        modified_ms: unix_ms(metadata.modified()?),
    })
}

#[cfg(any(windows, test))]
const REPARSE_POINT: u32 = 0x400;
/// 이름을 대신하는 태그의 비트. 심볼릭 링크와 정션에 있고 클라우드 파일에는 없다.
#[cfg(any(windows, test))]
const NAME_SURROGATE: u32 = 0x2000_0000;

/// 표준 라이브러리의 `is_symlink`와 같은 규칙. 온라인 전용 파일처럼 내용만 다른 곳에 있는
/// 파일은 링크가 아니다.
#[cfg(any(windows, test))]
fn is_link(attributes: u32, reparse_tag: u32) -> bool {
    attributes & REPARSE_POINT != 0 && reparse_tag & NAME_SURROGATE != 0
}

#[cfg(any(windows, test))]
fn join_u32(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// 1601년부터 100나노초 단위로 센 시각을 유닉스 시각(밀리초)으로 바꾼다. `unix_ms`와 같이
/// 밀리초보다 작은 부분은 0 쪽으로 버린다.
#[cfg(any(windows, test))]
fn filetime_ms(filetime: u64) -> i64 {
    const UNIX_EPOCH: i64 = 116_444_736_000_000_000;
    // 표준 라이브러리처럼 부호 있는 수로 읽는다.
    filetime.cast_signed().saturating_sub(UNIX_EPOCH) / 10_000
}

/// 이름을 찾는 Windows 함수가 다른 이름에도 맞는 글자로 읽는 글자가 들어 있는지.
/// `*`와 `?`뿐 아니라 `<`, `>`, `"`도 그렇다. 모두 Windows 파일 이름에는 쓸 수 없다.
#[cfg(any(windows, test))]
fn has_wildcard(path: &str) -> bool {
    path.contains(['*', '?', '<', '>', '"'])
}

/// 훑을 폴더의 속성. Windows가 아니거나 알 수 없으면 0이다.
/// 알 수 없는 이유는 뒤이어 목록을 읽을 때 드러난다.
#[cfg(windows)]
pub(crate) fn root_attributes(io_root: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(io_root).map_or(0, |m| m.file_attributes())
}

#[cfg(not(windows))]
pub(crate) fn root_attributes(_io_root: &Path) -> u32 {
    0
}

/// 드라이브 안에서 파일을 가리키는 번호. 이름을 바꾸거나 같은 드라이브에서 옮겨도 그대로다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId {
    pub volume_serial: i64,
    pub id: [u8; 16],
}

/// 파일 ID를 얻을지. 앱은 `On`으로 훑는다. 실제 PC에서 암호화 프로그램이 경고하거나 막거나
/// 열람 기록을 남기지 않는지는 아직 확인하지 못했고, 사용자가 먼저 켜기로 정했다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileIds {
    #[default]
    Off,
    On,
}

/// 파일 ID가 오래 유지된다고 알려진 파일 시스템인지.
#[cfg(any(windows, test))]
fn supports_tracking(fs_name: &str) -> bool {
    matches!(fs_name, "NTFS" | "ReFS")
}

// FILE_ID_EXTD_DIR_INFO에서 각 값의 위치.
#[cfg(any(windows, test))]
const NAME_LENGTH_AT: usize = 60;
#[cfg(any(windows, test))]
const ID_AT: usize = 72;
#[cfg(any(windows, test))]
const NAME_AT: usize = 88;

/// 폴더 목록 버퍼에서 이름(UTF-16)과 ID를 꺼내 `out`에 더한다. ID가 없는 항목은 뺀다.
/// 형식이 맞지 않으면 `None`이다.
#[cfg(any(windows, test))]
fn parse_ids(buffer: &[u8], out: &mut Vec<(Vec<u16>, [u8; 16])>) -> Option<()> {
    let mut rest = buffer;
    loop {
        // 첫 값은 다음 항목까지의 거리다. 0이면 마지막 항목이다.
        let next = u32_at(rest, 0)?;
        let name_length = u32_at(rest, NAME_LENGTH_AT)?;
        let name_end = NAME_AT.checked_add(name_length)?;
        let (units, []) = rest.get(NAME_AT..name_end)?.as_chunks() else {
            return None;
        };
        let id: [u8; 16] = rest.get(ID_AT..ID_AT + 16)?.try_into().ok()?;
        if id != [0; 16] && id != [0xFF; 16] {
            out.push((units.iter().copied().map(u16::from_le_bytes).collect(), id));
        }
        if next == 0 {
            return Some(());
        }
        // 항상 이 항목 뒤로 나아가므로 반드시 끝난다.
        if next < name_end {
            return None;
        }
        rest = rest.get(next..)?;
    }
}

#[cfg(any(windows, test))]
fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let value = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(value)).ok()
}

/// 파일 ID를 얻을 수 있는 드라이브.
#[cfg(windows)]
pub(crate) struct Volume {
    serial: i64,
    io_root: PathBuf,
}

#[cfg(windows)]
impl Volume {
    /// `io_root`가 있는 드라이브. 이 PC의 NTFS나 ReFS가 아니거나 확인하지 못하면 `None`이다.
    pub(crate) fn of(io_root: &Path) -> Option<Self> {
        use std::path::{Component, Prefix};
        // 네트워크 경로는 `VerbatimUNC`로 나온다.
        let real = std::fs::canonicalize(io_root).ok()?;
        let Some(Component::Prefix(prefix)) = real.components().next() else {
            return None;
        };
        if !matches!(prefix.kind(), Prefix::VerbatimDisk(_)) {
            return None;
        }
        let root = open_folder(io_root, true).ok()?;
        if !supports_tracking(&native::fs_name(&root).ok()?) {
            return None;
        }
        Some(Self {
            serial: native::volume_serial(&root).ok()?,
            io_root: io_root.to_path_buf(),
        })
    }

    /// 폴더 바로 아래 항목의 이름(UTF-16)과 파일 ID. 항목은 열지 않는다.
    pub(crate) fn ids_in(&self, io_folder: &Path) -> io::Result<HashMap<Vec<u16>, FileId>> {
        let folder = open_folder(io_folder, io_folder == self.io_root)?;
        let mut buffer = native::Buffer::new();
        let mut found = Vec::new();
        let mut restart = true;
        while native::read_entries(&folder, restart, &mut buffer)? {
            restart = false;
            parse_ids(buffer.bytes(), &mut found).ok_or(io::ErrorKind::InvalidData)?;
        }
        let volume_serial = self.serial;
        let with_volume = |(name, id)| (name, FileId { volume_serial, id });
        Ok(found.into_iter().map(with_volume).collect())
    }
}

/// Windows가 아니면 파일 ID를 얻지 않으므로 값이 없는 타입이다.
#[cfg(not(windows))]
pub(crate) enum Volume {}

#[cfg(not(windows))]
impl Volume {
    pub(crate) fn of(_io_root: &Path) -> Option<Self> {
        None
    }

    pub(crate) fn ids_in(&self, _io_folder: &Path) -> io::Result<HashMap<Vec<u16>, FileId>> {
        match *self {}
    }
}

/// 목록을 읽을 폴더를 연다. 파일이면 실패한다.
///
/// 폴더 목록 권한은 파일에서는 내용 읽기 권한과 같은 값이다. 파일이 열리지 않도록
/// 경로 끝에 구분자를 붙인다. 구분자로 끝나는 경로는 폴더만 가리킨다.
#[cfg(windows)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "폴더 목록을 읽으려면 폴더 핸들이 필요하다. 파일은 열리지 않는다"
)]
fn open_folder(io_folder: &Path, follow_link: bool) -> io::Result<OwnedHandle> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    };
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
    if !follow_link {
        // 훑는 사이에 폴더가 링크로 바뀌었을 때 바깥에 있는 같은 이름의 ID를 가져오지 않는다.
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    let folder = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(flags)
        .open(io_folder.join(""))?;
    Ok(folder.into())
}

/// Windows API 호출. `unsafe`는 여기에만 둔다.
#[cfg(windows)]
#[allow(unsafe_code)]
mod native {
    use std::{
        io,
        mem::{offset_of, size_of},
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, OwnedHandle},
        },
        path::Path,
        ptr::null_mut,
    };

    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_EXTD_DIR_INFO,
            FILE_ID_INFO, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, FileIdInfo,
            FindClose, FindFirstFileW, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
            WIN32_FIND_DATAW,
        },
    };

    // 위에서 숫자로 적은 값이 Windows의 정의와 같은지 컴파일할 때 확인한다.
    const _: () = {
        assert!(offset_of!(FILE_ID_EXTD_DIR_INFO, NextEntryOffset) == 0);
        assert!(offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength) == super::NAME_LENGTH_AT);
        assert!(offset_of!(FILE_ID_EXTD_DIR_INFO, FileId) == super::ID_AT);
        assert!(offset_of!(FILE_ID_EXTD_DIR_INFO, FileName) == super::NAME_AT);
        assert!(align_of::<FILE_ID_EXTD_DIR_INFO>() <= align_of::<Buffer>());
        assert!(FILE_ATTRIBUTE_DIRECTORY == super::DIRECTORY);
        assert!(FILE_ATTRIBUTE_REPARSE_POINT == super::REPARSE_POINT);
        assert!(FILE_ATTRIBUTE_OFFLINE == super::OFFLINE);
        assert!(FILE_ATTRIBUTE_RECALL_ON_OPEN == super::RECALL_ON_OPEN);
        assert!(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS == super::RECALL_ON_DATA_ACCESS);
    };

    const BUFFER_SIZE: usize = 64 * 1024;

    #[repr(C, align(8))]
    pub struct Buffer([u8; BUFFER_SIZE]);

    impl Buffer {
        pub fn new() -> Box<Self> {
            Box::new(Self([0; BUFFER_SIZE]))
        }

        pub fn bytes(&self) -> &[u8] {
            &self.0
        }
    }

    /// 상위 폴더의 목록에서 `io_path`를 찾는다. 항목은 열지 않는다.
    pub fn find_first(io_path: &Path) -> io::Result<WIN32_FIND_DATAW> {
        let mut name: Vec<u16> = io_path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        name.push(0);
        let mut found = WIN32_FIND_DATAW::default();
        // SAFETY: `name`은 0으로 끝나고 중간에 0이 없다. `found`는 이 함수가 요구하는
        // 구조체이고 이 호출만 쓴다.
        let search = unsafe { FindFirstFileW(name.as_ptr(), &raw mut found) };
        if search == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: 바로 위에서 얻은 유효한 검색 핸들이고, 여기서 한 번만 닫는다.
        // 닫지 못해도 읽은 값은 그대로다.
        unsafe { FindClose(search) };
        Ok(found)
    }

    /// 폴더 항목을 `buffer`에 채운다. 남은 항목이 없으면 `false`다.
    pub fn read_entries(
        folder: &OwnedHandle,
        restart: bool,
        buffer: &mut Buffer,
    ) -> io::Result<bool> {
        let class = if restart {
            FileIdExtdDirectoryRestartInfo
        } else {
            FileIdExtdDirectoryInfo
        };
        // SAFETY: 핸들은 `folder`가 살아 있는 동안 유효하다. `buffer`는 이 호출만 쓰는
        // 메모리이고, 8바이트로 정렬되어 있으며, 함께 넘긴 크기만큼 쓸 수 있다.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                folder.as_raw_handle(),
                class,
                buffer.0.as_mut_ptr().cast(),
                BUFFER_SIZE as u32,
            )
        };
        if ok != 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
            return Ok(false);
        }
        Err(error)
    }

    pub fn volume_serial(handle: &OwnedHandle) -> io::Result<i64> {
        let mut info = FILE_ID_INFO::default();
        // SAFETY: 핸들은 `handle`이 살아 있는 동안 유효하다. `info`는 `FileIdInfo`가
        // 요구하는 구조체이고 크기도 그 구조체의 크기다.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle.as_raw_handle(),
                FileIdInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SQLite의 정수는 부호가 있다. 비트를 그대로 옮긴다.
        Ok(info.VolumeSerialNumber.cast_signed())
    }

    /// 파일 시스템의 이름. 예: `NTFS`
    pub fn fs_name(handle: &OwnedHandle) -> io::Result<String> {
        let mut name = [0u16; 261];
        // SAFETY: 핸들은 `handle`이 살아 있는 동안 유효하다. `name`은 함께 넘긴 길이만큼
        // 쓸 수 있다. 나머지 포인터는 null이어도 되고, 그 값은 돌려받지 않는다.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                handle.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                name.as_mut_ptr(),
                name.len() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Ok(String::from_utf16_lossy(&name[..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUFFER: usize = 512;

    fn put_u32(buffer: &mut [u8], at: usize, value: usize) {
        let value = u32::try_from(value).unwrap();
        buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// `at`에 항목 하나를 쓴다. `next`는 다음 항목까지의 거리다.
    fn put_entry(buffer: &mut [u8], at: usize, next: usize, name: &str, id: [u8; 16]) {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        put_u32(buffer, at, next);
        put_u32(buffer, at + NAME_LENGTH_AT, name.len());
        buffer[at + ID_AT..][..16].copy_from_slice(&id);
        buffer[at + NAME_AT..][..name.len()].copy_from_slice(&name);
    }

    fn parsed(buffer: &[u8]) -> Option<Vec<(String, [u8; 16])>> {
        let mut out = Vec::new();
        parse_ids(buffer, &mut out)?;
        let text = |(name, id): (Vec<u16>, _)| (String::from_utf16(&name).unwrap(), id);
        Some(out.into_iter().map(text).collect())
    }

    #[test]
    fn parses_every_entry() {
        let mut buffer = vec![0xEE; BUFFER];
        put_entry(&mut buffer, 0, 96, "a", [1; 16]);
        // ID가 모두 0이거나 모두 0xFF면 파일 시스템이 ID를 주지 않은 것이다.
        put_entry(&mut buffer, 96, 96, "zero", [0; 16]);
        put_entry(&mut buffer, 192, 96, "ones", [0xFF; 16]);
        put_entry(&mut buffer, 288, 0, "한글.txt", [2; 16]);
        let expected = [("a", [1; 16]), ("한글.txt", [2; 16])];
        assert_eq!(
            parsed(&buffer).unwrap(),
            expected.map(|(n, id)| (n.to_owned(), id))
        );
    }

    #[test]
    fn keeps_what_out_already_holds() {
        let mut buffer = vec![0; BUFFER];
        put_entry(&mut buffer, 0, 0, "b", [2; 16]);
        let mut out = vec![(vec![1], [1; 16])];
        parse_ids(&buffer, &mut out).unwrap();
        assert_eq!(out, [(vec![1], [1; 16]), (vec![u16::from(b'b')], [2; 16])]);
    }

    #[test]
    fn refuses_entries_past_the_end() {
        let mut buffer = vec![0; BUFFER];
        put_entry(&mut buffer, 0, 0, "ab", [1; 16]);
        // 이름의 마지막 글자까지 들어 있어야 한다.
        assert!(parsed(&buffer[..NAME_AT + 4]).is_some());
        for len in 0..NAME_AT + 4 {
            assert!(parsed(&buffer[..len]).is_none(), "{len}");
        }
        // 둘째 항목이 잘린 경우.
        put_entry(&mut buffer, 0, 96, "ab", [1; 16]);
        put_entry(&mut buffer, 96, 0, "cd", [2; 16]);
        assert_eq!(parsed(&buffer[..96 + NAME_AT + 4]).unwrap().len(), 2);
        assert!(parsed(&buffer[..96 + NAME_AT + 3]).is_none());
    }

    #[test]
    fn refuses_bad_lengths_and_offsets() {
        let entry = |next, name_length| {
            let mut buffer = vec![0; BUFFER];
            put_entry(&mut buffer, 0, next, "ab", [1; 16]);
            put_u32(&mut buffer, NAME_LENGTH_AT, name_length);
            parsed(&buffer)
        };
        let max = u32::MAX as usize;
        assert!(entry(0, 4).is_some());
        // 이름 길이가 홀수이거나 버퍼를 넘는다.
        for name_length in [1, 3, BUFFER - NAME_AT + 2, max - 1, max] {
            assert!(entry(0, name_length).is_none(), "{name_length}");
        }
        // 다음 항목이 이 항목과 겹치거나 버퍼 밖이다. 제자리에 머무는 일도 여기서 막힌다.
        for next in [1, 8, NAME_AT, NAME_AT + 3, BUFFER, BUFFER + 8, max] {
            assert!(entry(next, 4).is_none(), "{next}");
        }
    }

    #[test]
    fn only_ntfs_and_refs() {
        for name in ["NTFS", "ReFS"] {
            assert!(supports_tracking(name), "{name}");
        }
        for name in ["", "FAT32", "exFAT", "NTFS2", "CDFS", "UDF"] {
            assert!(!supports_tracking(name), "{name}");
        }
    }

    #[test]
    fn file_ids_are_off_by_default() {
        assert_eq!(FileIds::default(), FileIds::Off);
    }

    #[test]
    fn wildcards_are_found_anywhere() {
        for c in ['*', '?', '<', '>', '"'] {
            for path in [format!("{c}"), format!("a{c}.txt"), format!(r"a{c}\b.txt")] {
                assert!(has_wildcard(&path), "{path}");
            }
        }
        for path in ["", r"폴더\계약서 [1] (사본)~1.txt", "a.", "a "] {
            assert!(!has_wildcard(path), "{path}");
        }
    }

    #[test]
    fn only_tags_that_stand_for_a_name_are_links() {
        // 심볼릭 링크, 정션, 클라우드 파일 둘, 압축된 파일, 앱 실행 별칭.
        for (tag, expected) in [
            (0xA000_000C, true),
            (0xA000_0003, true),
            (0x9000_001A, false),
            (0x9000_601A, false),
            (0x8000_0017, false),
            (0x8000_001B, false),
        ] {
            assert_eq!(is_link(REPARSE_POINT | 0x20, tag), expected, "{tag:#x}");
            // 속성이 없으면 태그 자리의 값은 뜻이 없다.
            assert!(!is_link(0x20, tag), "{tag:#x}");
        }
    }

    #[test]
    fn filetime_is_cut_to_milliseconds_toward_zero() {
        let epoch = 116_444_736_000_000_000;
        for (filetime, expected) in [
            (epoch, 0),
            (epoch + 9_999, 0),
            (epoch + 10_000, 1),
            (epoch - 9_999, 0),
            (epoch - 10_000, -1),
            (0, -11_644_473_600_000),
            // 2023-11-14 22:13:20.1239(UTC).
            (epoch + 17_000_000_001_239_000, 1_700_000_000_123),
        ] {
            assert_eq!(filetime_ms(filetime), expected, "{filetime}");
        }
        assert_eq!(join_u32(1, 2), 0x1_0000_0002);
        assert_eq!(join_u32(u32::MAX, u32::MAX), u64::MAX);
    }

    #[test]
    fn online_only_bits() {
        // READONLY, HIDDEN, DIRECTORY, ARCHIVE, REPARSE_POINT, PINNED
        let others = 0x1 | 0x2 | 0x10 | 0x20 | 0x400 | 0x8_0000;
        for (bits, file, folder, root) in [
            (0, false, true, true),
            (OFFLINE, true, true, true),
            (RECALL_ON_OPEN, true, false, true),
            (RECALL_ON_DATA_ACCESS, true, false, false),
            (OFFLINE | RECALL_ON_DATA_ACCESS, true, false, false),
        ] {
            for bits in [bits, bits | others] {
                assert_eq!(is_online_only(bits), file, "{bits:#x}");
                for (result, enters) in [(check_folder(bits), folder), (check_root(bits), root)] {
                    match result {
                        Ok(()) => assert!(enters, "{bits:#x}"),
                        Err(Error::OnlineOnlyFolder) => assert!(!enters, "{bits:#x}"),
                        Err(e) => panic!("{bits:#x}: {e:?}"),
                    }
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn io_path_is_verbatim() {
        for (root, expected) in [
            (r"C:\a\b", r"\\?\C:\a\b"),
            (r"C:\", r"\\?\C:\"),
            ("C:/a/b", r"\\?\C:\a\b"),
            (r"\\server\share\a", r"\\?\UNC\server\share\a"),
            // 이미 `\\?\`이거나 장치 경로면 그대로 둔다.
            (r"\\?\C:\a.", r"\\?\C:\a."),
            (r"\\?\UNC\server\share\a", r"\\?\UNC\server\share\a"),
            (r"\\.\C:\a", r"\\.\C:\a"),
        ] {
            let actual = io_path(Path::new(root)).unwrap();
            assert_eq!(actual.as_os_str(), expected, "{root}");
        }
        assert!(io_path(Path::new("")).is_err());
    }

    // 임시 폴더에만 쓴다. 사용자 파일이 아니므로 허용한다.
    #[allow(clippy::disallowed_methods)]
    fn put(path: &Path) {
        std::fs::write(path, b"x").unwrap();
    }

    fn names(volume: &Volume, folder: &Path) -> Vec<String> {
        let ids = volume.ids_in(folder).unwrap();
        let mut names: Vec<_> = ids.keys().map(|n| String::from_utf16_lossy(n)).collect();
        names.retain(|n| n != "." && n != "..");
        names.sort();
        names
    }

    #[test]
    fn open_folder_refuses_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = io_path(dir.path()).unwrap();
        let file = root.join("f.txt");
        put(&file);
        for follow_link in [true, false] {
            open_folder(&root, follow_link).unwrap();
            let result = open_folder(&file, follow_link);
            assert!(result.is_err(), "{follow_link}: {result:?}");
        }
    }

    #[test]
    fn lists_ids_only_in_the_folder_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = io_path(dir.path()).unwrap();
        let (inside, outside) = (root.join("inside"), root.join("outside"));
        for folder in [&inside, &outside] {
            std::fs::create_dir(folder).unwrap();
        }
        // 버퍼 하나에 다 들어가지 않을 만큼 만든다.
        let mut expected: Vec<_> = (0..300).map(|i| format!("{i:0200}")).collect();
        for name in &expected {
            put(&inside.join(name));
        }
        expected.sort();
        put(&outside.join("out.txt"));
        let link = root.join("link");
        std::os::windows::fs::symlink_dir(dir.path().join("outside"), &link).unwrap();

        let volume = Volume::of(&root).unwrap();
        assert_eq!(names(&volume, &inside), expected);
        assert_eq!(names(&volume, &outside), ["out.txt"]);
        // 폴더가 링크로 바뀌었다면 바깥의 ID는 나오지 않아야 한다.
        if let Ok(ids) = volume.ids_in(&link) {
            let name: Vec<u16> = "out.txt".encode_utf16().collect();
            assert!(!ids.contains_key(&name), "{ids:?}");
        }
        // 훑을 폴더 자체가 링크면 따라간다.
        assert_eq!(names(&Volume::of(&link).unwrap(), &link), ["out.txt"]);
    }
}
