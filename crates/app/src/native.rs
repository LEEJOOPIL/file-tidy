//! Windows 함수를 직접 부르는 곳. 앱에서 `unsafe`는 여기에만 둔다.

pub use sys::{is_first_instance, open_folder, show_message};

#[cfg(windows)]
mod sys {
    use std::{io, path::Path, thread};

    use windows::{
        Win32::{
            Foundation::{E_ACCESSDENIED, ERROR_ALREADY_EXISTS, GetLastError},
            System::{
                Com::{
                    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
                    CoUninitialize,
                },
                Threading::CreateMutexW,
            },
            UI::{
                Shell::{
                    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
                },
                WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_SHOWNORMAL},
            },
        },
        core::{HSTRING, PCWSTR, w},
    };

    /// 이 로그인 세션에서 먼저 켜진 앱이 없는지. 확인할 수 없으면 없다고 본다.
    pub fn is_first_instance() -> bool {
        // SAFETY: 이름은 0으로 끝나는 상수이고 보안 속성은 없어도 된다.
        // 핸들은 일부러 닫지 않는다. 프로세스가 끝나면 Windows가 닫는다.
        let mutex =
            unsafe { CreateMutexW(None, false, w!(r"Local\io.github.leejoopil.file-tidy")) };
        // SAFETY: 이 스레드의 마지막 오류를 읽기만 한다. 다른 호출이 바꾸기 전에 읽는다.
        let last_error = unsafe { GetLastError() };
        match mutex {
            Ok(_) => last_error != ERROR_ALREADY_EXISTS,
            // 관리자 권한으로 켠 앱의 이름표는 열 수 없다.
            Err(e) => e.code() != E_ACCESSDENIED,
        }
    }

    /// 창이 없을 때 쓰는 알림. 사용자가 닫을 때까지 기다린다.
    pub fn show_message(text: &str) {
        let text = HSTRING::from(text);
        // SAFETY: 두 문자열은 0으로 끝나고 호출이 끝날 때까지 살아 있다. 부모 창은 없어도 된다.
        unsafe { MessageBoxW(None, &text, w!("file-tidy"), MB_OK | MB_ICONINFORMATION) };
    }

    /// 앱 데이터 폴더를 파일 탐색기로 연다. 정리하는 파일을 여는 데 쓰지 않는다.
    pub fn open_folder(folder: &Path) -> io::Result<()> {
        // 폴더가 없으면 셸이 비슷한 이름의 다른 것을 찾을 수 있다.
        if !folder.is_dir() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let folder = HSTRING::from(folder);
        // 셸이 요구하는 COM 방식을 다른 작업이 쓰는 스레드에 남기지 않는다.
        thread::spawn(move || open_in_shell(&folder))
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("폴더를 여는 스레드가 패닉했다")))
    }

    fn open_in_shell(folder: &HSTRING) -> io::Result<()> {
        // SAFETY: 이 함수만 실행하는 새 스레드라서 COM을 다른 방식으로 켠 적이 없다.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // 메시지 루프가 없는 스레드라서 NOASYNC가 있어야 한다.
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(folder.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info`는 이 함수가 요구하는 구조체이고 크기도 맞다. `lpFile`은 0으로 끝나고
        // 호출이 끝날 때까지 살아 있다. 나머지 포인터는 null이어도 된다.
        let result = unsafe { ShellExecuteExW(&raw mut info) };
        // SAFETY: 위에서 성공한 CoInitializeEx와 짝이고, 이 스레드에 남은 COM 개체가 없다.
        unsafe { CoUninitialize() };
        Ok(result?)
    }
}

// 다른 운영체제에서는 개발하고 테스트할 때만 켠다.
#[cfg(not(windows))]
mod sys {
    use std::{io, path::Path};

    pub fn is_first_instance() -> bool {
        true
    }

    pub fn show_message(text: &str) {
        eprintln!("{text}");
    }

    pub fn open_folder(_folder: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
