//! 파일을 Windows에 맡겨도 되는지 판단한다. 파일의 내용을 읽거나 파일을 열지 않는다.
//!
//! 경로는 Windows의 규칙에 따라 글자로만 본다. 그래서 다른 운영체제에서도 테스트할 수 있다.

use std::{io, path::Path};

use crate::message;

/// 열면 실행되거나 다른 것을 가리키는 파일의 확장자. 여기에 없으면 Windows에도 묻는다.
const PROGRAMS: &[&str] = &[
    // 프로그램과 설치 파일
    "exe",
    "com",
    "scr",
    "pif",
    "cpl",
    "msi",
    "msp",
    "mst",
    "msu",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "application",
    "appref-ms",
    "gadget",
    "jar",
    "ppkg",
    // 다른 프로그램 안에서 코드를 실행하는 추가 기능과 데이터베이스
    "xll",
    "vsto",
    "accde",
    "ade",
    "adp",
    "mde",
    // 스크립트
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "vb",
    "vbs",
    "vbe",
    "js",
    "jse",
    "ws",
    "wsf",
    "wsh",
    "wsc",
    "sct",
    "hta",
    "py",
    "pyw",
    "pyz",
    "pyzw",
    "sh",
    // 바로 가기와 설정
    "lnk",
    "url",
    "website",
    "scf",
    "library-ms",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "msc",
    "reg",
    "inf",
    "chm",
    "hlp",
    "theme",
    "diagcab",
    "rdp",
    "wsb",
    // 열면 드라이브로 연결되는 디스크 이미지
    "iso",
    "img",
    "vhd",
    "vhdx",
];

/// 파일을 연결된 프로그램으로 연다. 온라인 전용인데 `confirmed`가 아니면 열지 않고
/// 사용자에게 물을 말을 돌려준다. `is_dangerous`는 점으로 시작하는 확장자를 받는다.
pub fn open(
    path: &str,
    confirmed: bool,
    is_dangerous: impl Fn(&str) -> bool,
    online_only: impl Fn(&Path) -> io::Result<bool>,
    shell: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<Option<&'static str>, String> {
    check_path(path)?;
    // 확장자가 없는 이름을 넘기면 Windows가 `이름.exe` 같은 파일을 먼저 찾을 수 있다.
    let extension = extension(path).ok_or(message::NO_PROGRAM)?;
    if is_program(extension) {
        return Err(message::PROGRAM.into());
    }
    if is_dangerous(&format!(".{extension}")) {
        return Err(message::DANGEROUS.into());
    }
    let online_only = online_only(Path::new(path)).map_err(|e| message::file_failed(&e))?;
    if online_only && !confirmed {
        return Ok(Some(message::ONLINE_ONLY));
    }
    handed_over(path, shell)?;
    Ok(None)
}

/// 파일이 있는 폴더를 열어 그 파일을 고른다. 실행하지 않으므로 프로그램이어도 된다.
pub fn show_in_folder(
    path: &str,
    online_only: impl Fn(&Path) -> io::Result<bool>,
    shell: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    check_path(path)?;
    // 파일이 있는지만 본다. 폴더를 여는 것으로는 내려받지 않는다.
    online_only(Path::new(path)).map_err(|e| message::file_failed(&e))?;
    handed_over(path, shell)
}

fn handed_over(path: &str, shell: impl FnOnce(&Path) -> io::Result<()>) -> Result<(), String> {
    match shell(Path::new(path)) {
        // Windows의 보안 경고에서 사용자가 취소했다.
        Err(e) if message::windows_code(&e) == Some(message::USER_CANCELLED) => Ok(()),
        result => result.map_err(|e| message::shell_failed(&e, path)),
    }
}

/// 드라이브나 네트워크 공유에서 시작하고, Windows가 다른 것으로 읽을 이름이 없는지 본다.
fn check_path(path: &str) -> Result<(), &'static str> {
    let parts = match path.strip_prefix(r"\\") {
        // 서버, 공유 폴더, 파일. `\\?\`와 `\\.\`는 아래의 이름 검사에서 걸린다.
        Some(rest) => rest.split('\\').collect::<Vec<_>>(),
        None => {
            let (drive, rest) = path.split_once(r":\").ok_or(message::ODD_PATH)?;
            if drive.len() != 1 || !drive.starts_with(|c: char| c.is_ascii_alphabetic()) {
                return Err(message::ODD_PATH);
            }
            rest.split('\\').collect()
        }
    };
    if path.starts_with(r"\\") && parts.len() < 3 {
        return Err(message::ODD_PATH);
    }
    if parts.iter().any(|part| part.ends_with(['.', ' '])) {
        return Err(message::ENDS_WITH_DOT_OR_SPACE);
    }
    match parts.iter().any(|part| is_odd(part)) {
        true => Err(message::ODD_PATH),
        false => Ok(()),
    }
}

/// 경로 한 마디가 비었거나, 쓸 수 없는 글자가 있거나, 장치나 셸 개체를 가리키는지.
fn is_odd(part: &str) -> bool {
    let bad = |c: char| c.is_ascii_control() || r#"<>:"/|?*"#.contains(c);
    // `이름.{CLSID}`는 폴더나 파일이 아니라 그 번호의 셸 개체로 열릴 수 있다.
    let is_object = part
        .rsplit_once('.')
        .is_some_and(|(_, end)| end.starts_with('{') && end.ends_with('}'));
    part.is_empty() || part.contains(bad) || is_object || is_device(part)
}

/// `nul.txt`처럼 확장자가 붙어도 파일이 아니라 장치를 가리키는 이름.
fn is_device(part: &str) -> bool {
    let name = part.split('.').next().unwrap_or(part);
    let name = name.trim_end_matches(' ').to_ascii_uppercase();
    let numbered = |rest: &str| {
        let mut chars = rest.chars();
        matches!(chars.next(), Some('1'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
    };
    matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"]
        .iter()
        .any(|device| name.strip_prefix(device).is_some_and(numbered))
}

/// 점을 뺀 확장자. Windows는 공백이 든 것을 확장자로 보지 않는다.
fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit('\\').next()?;
    let (_, extension) = name.rsplit_once('.')?;
    (!extension.is_empty() && !extension.contains(' ')).then_some(extension)
}

fn is_program(extension: &str) -> bool {
    // Windows에서 같은 글자로 볼 수 있는 `ſ`와 `K`까지 바꾸려고 두 번 바꾼다.
    let extension = extension.to_uppercase().to_lowercase();
    PROGRAMS.contains(&extension.as_str())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// 막지 않으면 열리는 조건에서, 결과와 Windows에 넘긴 경로.
    fn open_plain(path: &str) -> (Result<Option<&'static str>, String>, Option<String>) {
        let opened = RefCell::new(None);
        let result = open(path, true, |_| false, |_| Ok(false), record(&opened));
        (result, opened.into_inner())
    }

    fn show_plain(path: &str) -> (Result<(), String>, Option<String>) {
        let shown = RefCell::new(None);
        let result = show_in_folder(path, |_| Ok(false), record(&shown));
        (result, shown.into_inner())
    }

    fn record(to: &RefCell<Option<String>>) -> impl FnOnce(&Path) -> io::Result<()> {
        |path| {
            *to.borrow_mut() = Some(path.to_str().unwrap().into());
            Ok(())
        }
    }

    fn assert_refused(path: &str, reason: &str) {
        assert_eq!(open_plain(path), (Err(reason.into()), None), "{path:?}");
        assert_eq!(show_plain(path), (Err(reason.into()), None), "{path:?}");
    }

    #[test]
    fn plain_paths_are_passed_as_they_are() {
        for path in [
            r"C:\a.pdf",
            r"d:\문서\2026년 계약서 (최종) [1]~.hwp",
            r"C:\문서 v1.2\보고서.최종.docx",
            r"\\서버\공유\계약\a.xlsx",
            r"C:\ 앞에 공백\%TEMP%\-a,b;c.txt",
            r"C:\console\com10\lpt\nulls.txt",
            r"C:\.설정\.gitignore",
            r"C:\{a}\b.{c}d.txt",
            "C:\\거꾸로 \u{202e}txt.pdf",
        ] {
            assert_eq!(open_plain(path), (Ok(None), Some(path.into())), "{path}");
            assert_eq!(show_plain(path), (Ok(()), Some(path.into())), "{path}");
        }
        // 긴 경로도 막지 않고 저장된 그대로 넘긴다.
        let long = format!(r"C:\{}\a.pdf", "가".repeat(300));
        assert_eq!(open_plain(&long), (Ok(None), Some(long.clone())));
    }

    #[test]
    fn programs_are_refused() {
        for extension in PROGRAMS {
            for name in [
                format!("a.{extension}"),
                format!("a.pdf.{}", extension.to_uppercase()),
            ] {
                let path = format!(r"C:\문서\{name}");
                let refused = Err(message::PROGRAM.into());
                assert_eq!(open_plain(&path), (refused, None), "{path}");
                // 폴더에서 보기는 실행하지 않는다.
                assert_eq!(show_plain(&path), (Ok(()), Some(path.clone())));
            }
        }
        for name in ["exe", "a.exe.pdf", "bat.txt", "a.jsx"] {
            let ask = |path: &str| open_plain(path).0;
            assert_ne!(
                ask(&format!(r"C:\{name}")),
                Err(message::PROGRAM.into()),
                "{name}"
            );
        }
        assert!(is_program("j\u{17f}"));
        assert!(is_program("ln\u{212a}"));
    }

    #[test]
    fn windows_can_add_more_programs() {
        let asked = RefCell::new(Vec::new());
        let is_dangerous = |extension: &str| {
            asked.borrow_mut().push(extension.to_string());
            true
        };
        let never = |_: &Path| -> io::Result<()> { panic!("열었다") };
        let result = open(r"C:\a.b.새것", true, is_dangerous, |_| Ok(false), never);
        // 프로그램인지는 모르므로 프로그램이라고 하지 않는다.
        assert_eq!(result, Err(message::DANGEROUS.into()));
        assert_eq!(asked.into_inner(), [".새것"]);
    }

    /// 위의 검사는 `PROGRAMS`를 돌아서, 거기서 하나를 지워도 실패하지 않는다. 빠지면 안 되는
    /// 것을 따로 적는다.
    #[test]
    fn well_known_programs_stay_in_the_list() {
        for extension in [
            "exe", "com", "scr", "pif", "cpl", "msi", "msp", "msix", "appx", "jar", "bat", "cmd",
            "ps1", "vb", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "py", "lnk", "url", "scf",
            "msc", "reg", "inf", "chm", "hlp", "theme", "xll", "vsto", "accde", "ade", "adp",
            "mde", "ppkg", "diagcab", "rdp", "wsb", "iso", "img", "vhd", "vhdx",
        ] {
            assert!(is_program(extension), "{extension}");
        }
        // 매크로가 든 문서는 그 프로그램이 실행하기 전에 묻는다.
        for extension in ["docm", "xlsm", "pptm", "docx", "hwp", "pdf", "zip", "html"] {
            assert!(!is_program(extension), "{extension}");
        }
    }

    /// `계약서`를 넘기면 Windows가 옆에 있는 `계약서.exe`를 실행할 수 있다.
    #[test]
    fn name_without_an_extension_is_refused() {
        for name in ["계약서", "보고서 v1.2 최종", "a.exe b"] {
            let path = format!(r"C:\문서.d\{name}");
            let refused = Err(message::NO_PROGRAM.into());
            assert_eq!(open_plain(&path), (refused, None), "{path}");
            assert_eq!(show_plain(&path), (Ok(()), Some(path.clone())));
        }
    }

    #[test]
    fn trailing_dot_or_space_is_refused() {
        for path in [
            r"C:\a.pdf.",
            r"C:\a.pdf ",
            r"C:\a.exe. .",
            r"C:\폴더.\a.pdf",
            r"C:\폴더 \안쪽\a.pdf",
            r"C:\문서\..\a.pdf",
            r"C:\.\a.pdf",
            r"\\서버\공유 \a.pdf",
            r"\\.\C:\a.pdf",
        ] {
            assert_refused(path, message::ENDS_WITH_DOT_OR_SPACE);
        }
    }

    #[test]
    fn paths_windows_may_read_differently_are_refused() {
        for path in [
            // 절대 경로가 아니다.
            "",
            "a.pdf",
            r"문서\a.pdf",
            r"\a.pdf",
            r"C:a.pdf",
            r"CC:\a.pdf",
            r"가:\a.pdf",
            r"1:\a.pdf",
            r"shell:\a.pdf",
            "/Users/a.pdf",
            "http://example.com/a.pdf",
            "https:\\\\example.com\\a.pdf",
            "file:///C:/a.pdf",
            "ms-settings:display",
            // 폴더, 드라이브, 서버만 있다.
            r"C:\",
            r"C:\문서\",
            r"\\서버\a.pdf",
            r"\\서버\공유\",
            r"\\\공유\a.pdf",
            // `\\?\`, 구분자, 대체 스트림, 이름에 쓸 수 없는 글자.
            r"\\?\C:\a.pdf",
            r"\\?\UNC\서버\공유\a.pdf",
            r"C:\\a.pdf",
            r"C:\문서/a.pdf",
            r"C:\a.pdf:숨은.exe",
            r"C:\a.pdf::$DATA",
            r"C:\폴더:b\a.pdf",
            r"C:\*.pdf",
            r"C:\a?.pdf",
            "C:\\\"a\".pdf",
            r"C:\a<b>.pdf",
            r"C:\a|b.pdf",
            "C:\\a\0.pdf",
            "C:\\a\n.pdf",
            // 장치.
            r"C:\NUL",
            r"C:\nul.pdf",
            r"C:\Con .txt.pdf",
            r"C:\aux\a.pdf",
            r"C:\COM1.pdf",
            r"C:\lpt9.pdf",
            r"C:\com².pdf",
            r"C:\conin$.pdf",
            // 셸 개체.
            r"C:\a.pdf.{3050f4d8-98b5-11cf-bb82-00aa00bdce0b}",
            r"C:\폴더.{21EC2020-3AEA-1069-A2DD-08002B30309D}\a.pdf",
        ] {
            assert_refused(path, message::ODD_PATH);
        }
    }

    #[test]
    fn online_only_needs_confirmation() {
        let path = r"C:\OneDrive\a.pdf";
        let checked = Cell::new(0);
        let opened = RefCell::new(None);
        let ask = |confirmed, online| {
            let online_only = |_: &Path| {
                checked.set(checked.get() + 1);
                Ok(online)
            };
            open(path, confirmed, |_| false, online_only, record(&opened))
        };
        assert_eq!(ask(false, true), Ok(Some(message::ONLINE_ONLY)));
        assert_eq!(opened.take(), None);
        for (confirmed, online) in [(true, true), (true, false), (false, false)] {
            assert_eq!(ask(confirmed, online), Ok(None));
            assert_eq!(opened.take().as_deref(), Some(path));
        }
        // 확인을 받았어도 매번 다시 본다.
        assert_eq!(checked.get(), 4);
        // 폴더에서 보기는 내려받지 않으므로 묻지 않는다.
        assert_eq!(show_in_folder(path, |_| Ok(true), record(&opened)), Ok(()));
        assert_eq!(opened.take().as_deref(), Some(path));
    }

    /// 확인을 받았어도 실행하는 파일은 묻지 않고 거부한다.
    #[test]
    fn online_only_program_is_refused_first() {
        for confirmed in [false, true] {
            let looked = |_: &Path| -> io::Result<bool> { panic!("온라인 전용인지 봤다") };
            let result = open(r"C:\a.lnk", confirmed, |_| false, looked, |_| Ok(()));
            assert_eq!(result, Err(message::PROGRAM.into()));
        }
    }

    #[test]
    fn missing_file_is_not_opened() {
        let path = r"C:\a.pdf";
        let missing = |_: &Path| Err(io::ErrorKind::NotFound.into());
        let never = |_: &Path| -> io::Result<()> { panic!("열었다") };
        let expected = message::FILE_MISSING.to_string();
        assert_eq!(
            open(path, true, |_| false, missing, never),
            Err(expected.clone())
        );
        assert_eq!(show_in_folder(path, missing, never), Err(expected));
    }

    #[test]
    fn windows_errors_are_told_but_a_cancel_is_not() {
        let fail = |code| {
            open(
                r"C:\a.pdf",
                false,
                |_| false,
                |_| Ok(false),
                move |_| Err(io::Error::from_raw_os_error(code)),
            )
        };
        assert_eq!(fail(message::USER_CANCELLED), Ok(None));
        assert_eq!(fail(1155), Err(message::NO_PROGRAM.into()));
    }
}
