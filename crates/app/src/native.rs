//! Windows 함수를 직접 부르는 곳. 앱에서 `unsafe`는 여기에만 둔다.

pub use sys::{is_first_instance, open_folder, pick_folder, show_message};

#[cfg(windows)]
mod sys {
    use std::{
        ffi::OsString,
        io,
        os::windows::ffi::OsStringExt,
        path::{Path, PathBuf},
        thread,
    };

    use tauri::WebviewWindow;
    use windows::{
        Win32::{
            Foundation::{
                E_ACCESSDENIED, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, GetLastError, HWND,
            },
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
                    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                },
                Threading::CreateMutexW,
            },
            UI::{
                Shell::{
                    FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
                    FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SEE_MASK_FLAG_NO_UI,
                    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SIGDN_FILESYSPATH, ShellExecuteExW,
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
        with_com(move || open_in_shell(&folder))
    }

    /// 정리할 폴더를 사용자가 고르게 한다. 취소하면 `None`이다. 사용자가 닫을 때까지
    /// 기다리므로 화면 스레드에서 부르지 않는다.
    pub fn pick_folder(owner: &WebviewWindow) -> io::Result<Option<PathBuf>> {
        // 창 핸들은 포인터라서 다른 스레드로 넘기려면 수로 바꿔야 한다.
        let owner = owner.hwnd().map_err(io::Error::other)?.0 as isize;
        with_com(move || ask_folder(HWND(owner as *mut _)))
    }

    fn ask_folder(owner: HWND) -> io::Result<Option<PathBuf>> {
        // SAFETY: `with_com`이 COM을 켠 스레드다.
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: `dialog`는 살아 있는 개체다.
        unsafe {
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT,
            )
        }?;
        // 앱 창을 소유자로 해야 선택 창이 앱 창 뒤로 숨지 않는다.
        // SAFETY: 위와 같다. 앱 창이 이미 닫혔으면 오류가 난다.
        if let Err(e) = unsafe { dialog.Show(Some(owner)) } {
            return match e.code() == ERROR_CANCELLED.to_hresult() {
                true => Ok(None),
                false => Err(e.into()),
            };
        }
        // SAFETY: 위와 같다.
        let name = unsafe { dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH) }?;
        // SAFETY: 성공했으므로 `name`은 0으로 끝나는 문자열이고, 아래에서 놓기 전까지 살아 있다.
        let path = OsString::from_wide(unsafe { name.as_wide() });
        // SAFETY: 셸이 준 문자열은 받은 쪽이 한 번 놓아야 하고, 뒤에서 다시 쓰지 않는다.
        unsafe { CoTaskMemFree(Some(name.0.cast_const().cast())) };
        Ok(Some(path.into()))
    }

    /// 셸이 요구하는 방식으로 COM을 켠 새 스레드에서 `work`를 하고 끝나기를 기다린다.
    /// 다른 작업이 쓰는 스레드에는 그 방식을 남기지 않는다.
    fn with_com<T: Send + 'static>(
        work: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        thread::spawn(move || {
            // SAFETY: 이 일만 하는 새 스레드라서 COM을 다른 방식으로 켠 적이 없다.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .ok()?;
            let result = work();
            // SAFETY: 위에서 성공한 CoInitializeEx와 짝이다. `work`가 쓴 COM 개체는
            // `work`가 끝나면서 모두 놓았다.
            unsafe { CoUninitialize() };
            result
        })
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("셸을 부르는 스레드가 패닉했다")))
    }

    fn open_in_shell(folder: &HSTRING) -> io::Result<()> {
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
        Ok(unsafe { ShellExecuteExW(&raw mut info) }?)
    }
}

// 다른 운영체제에서는 개발하고 테스트할 때만 켠다.
#[cfg(not(windows))]
mod sys {
    use std::{
        io,
        path::{Path, PathBuf},
    };

    use tauri::WebviewWindow;

    pub fn is_first_instance() -> bool {
        true
    }

    pub fn pick_folder(_owner: &WebviewWindow) -> io::Result<Option<PathBuf>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn show_message(text: &str) {
        eprintln!("{text}");
    }

    pub fn open_folder(_folder: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
