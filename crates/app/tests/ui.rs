// 화면 파일이 문자열을 코드로 실행하거나 밖으로 연결하지 않는지 글자로 확인한다.

use std::{collections::BTreeSet, path::Path};

const FILES: [(&str, &str); 3] = [
    ("app.js", include_str!("../ui/app.js")),
    ("index.html", include_str!("../ui/index.html")),
    ("style.css", include_str!("../ui/style.css")),
];
const APP_JS: &str = FILES[0].1;
const INDEX_HTML: &str = FILES[1].1;
const MAIN: &str = include_str!("../src/main.rs");

/// 새 화면 파일을 더하면 아래 검사에도 넣어야 한다.
#[test]
fn every_file_is_checked() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let found: BTreeSet<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let checked = FILES.map(|(name, _)| name.to_string());
    assert_eq!(found, BTreeSet::from(checked));
}

#[test]
fn no_html_from_strings() {
    let forbidden = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "setHTML",
        "document.write",
        "createContextualFragment",
        "DOMParser",
        "srcdoc",
        "eval(",
        "Function(",
        "javascript:",
        "import(",
    ];
    for (name, content) in FILES {
        for word in forbidden {
            assert!(!content.contains(word), "{name}: {word}");
        }
    }
    // 화면 코드는 app.js에만 있다.
    assert_eq!(INDEX_HTML.matches("<script").count(), 1);
    assert!(INDEX_HTML.contains(r#"<script src="app.js" defer></script>"#));
}

#[test]
fn no_remote_address() {
    for (name, content) in FILES {
        for word in ["://", "\"//", "'//", "url(", "@import"] {
            assert!(!content.contains(word), "{name}: {word}");
        }
    }
}

/// 화면이 부르는 명령과 등록한 명령이 같고, 화면은 명령에 아무 값도 넘기지 않는다.
#[test]
fn called_commands_are_registered() {
    let (_, list) = MAIN.split_once("generate_handler![").unwrap();
    let (list, _) = list.split_once(']').unwrap();
    let registered: BTreeSet<&str> = list
        .split(',')
        .map(|path| path.trim().rsplit("::").next().unwrap())
        .filter(|name| !name.is_empty())
        .collect();

    let called: BTreeSet<&str> = APP_JS
        .split("invoke(")
        .skip(1)
        .map(|rest| {
            let (name, _) = rest
                .strip_prefix('"')
                .and_then(|rest| rest.split_once("\")"))
                .unwrap_or_else(|| panic!("이름만 넘겨야 한다: invoke({rest:.40}"));
            name
        })
        .collect();
    assert!(!called.is_empty());
    assert_eq!(called, registered);
    // 다른 이름으로 부르면 위 검사를 피해 간다.
    assert_eq!(
        APP_JS.matches("invoke").count(),
        1 + APP_JS.matches("invoke(").count()
    );
    assert!(!APP_JS.contains("__TAURI_INTERNALS__"));
}
