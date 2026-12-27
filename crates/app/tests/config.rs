// SPEC-20261226-idle-measure AC-3
// 화면에 권한과 외부 주소를 열어 주는 설정이 없는지 확인한다.

use std::path::Path;

use serde_json::{Value, json};

const CONFIG: &str = include_str!("../tauri.conf.json");

// SPEC의 Plan 2에 정해 둔 값에, 화면이 명령을 부를 때 쓰는 Tauri 내부 주소만 더했다.
// WebView가 가로채는 주소라서 네트워크로 나가지 않는다.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn config() -> Value {
    serde_json::from_str(CONFIG).unwrap()
}

#[test]
fn csp_is_the_agreed_one() {
    assert_eq!(config()["app"]["security"]["csp"], CSP);
}

// 빈 배열이면 Tauri가 capabilities 폴더의 파일을 모두 켠다. 폴더도 없어야 한다.
#[test]
fn no_capability_is_granted() {
    assert_eq!(config()["app"]["security"]["capabilities"], json!([]));
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("capabilities")
            .exists()
    );
}

// 화면은 이 앱이 등록한 명령만 부른다. 플러그인 명령은 쓰지 않는다.
#[test]
fn page_calls_commands_without_plugins() {
    assert_eq!(config()["app"]["withGlobalTauri"], true);
    assert_eq!(config().get("plugins"), None);
}

#[test]
fn page_is_local_only() {
    assert_eq!(config()["build"]["devUrl"], Value::Null);
    assert_eq!(config()["build"]["frontendDist"], "ui");
    assert!(!CONFIG.replace("http://ipc.localhost", "").contains("://"));
}

// SPEC-20261227-windows-installer AC-6
// 이름이 정해지면 설정의 `productName`만 바꾼다. 화면과 문구에 이름이 있으면 옛 이름이 남는다.
#[test]
fn app_name_is_only_in_the_config() {
    let config = config();
    let name = config["productName"].as_str().unwrap();
    assert!(!name.is_empty());
    // 화면이 창에 보내는 두 신호는 보이지 않는 값이라 이름이 아니다.
    let script = include_str!("../ui/app.js")
        .replace("file-tidy-ready", "")
        .replace("file-tidy-csp-off", "");
    for (file, text) in [
        ("index.html", include_str!("../ui/index.html")),
        ("app.js", &script),
        ("message.rs", include_str!("../src/message.rs")),
    ] {
        assert!(!text.contains(name), "{file}");
    }
}

// SPEC-20261227-windows-installer AC-6
// 데이터 폴더의 위치와 중복 실행 확인이 이 값으로 정해진다. 바꾸면 쓰던 태그와 메모가 보이지
// 않는다.
#[test]
fn identifier_is_fixed() {
    let identifier = "io.github.leejoopil.file-tidy";
    assert_eq!(config()["identifier"], identifier);
    let mutex = format!(r#"w!(r"Local\{identifier}")"#);
    assert!(include_str!("../src/native.rs").contains(&mutex));
}
