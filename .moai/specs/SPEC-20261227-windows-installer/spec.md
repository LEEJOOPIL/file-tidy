---
id: SPEC-20261227-windows-installer
title: "Windows 설치 프로그램"
status: approved
revision: 3
created: 2026-12-27
approval: {by: user, at: 2026-12-27, basis: "승인 질문에 '응, 계획서 승인하고 바로 구현해'라고 답함", digest: "sha256:0d6a27a2965959a40d59c28680fb67f39b35153ae8238eef2109bd2275aeeb96"}
---

# Windows 설치 프로그램

> 태그와 메모 편집까지 들어간 `29247d0`을 기준으로 썼고 2026-12-27에 사용자가 승인했다. 그 코드가 main에 머지된 뒤에 구현한다.

## Intent

최소 버전을 PC에 설치해 써 보고 고쳐 나가려고 한다. 관리자 권한 없이 설치하고, 새 버전을 덮어 설치하고, 제거할 수 있는 Windows 설치 파일 하나를 만든다.

가장 중요한 것은 태그와 메모다. 둘은 데이터 폴더 `%LOCALAPPDATA%\io.github.leejoopil.file-tidy`에만 있고 백업도 같은 폴더에 있다. Tauri의 기본 제거 화면에는 이 폴더를 통째로 지우는 선택 항목이 있다. 새 버전을 설치할 때도 이전 버전의 제거 화면이 나올 수 있으므로, 첫 설치 파일부터 이 폴더를 지우지 못하게 한다.

앱 이름은 아직 정하지 않았다. 임시 이름 `file-tidy`를 한 곳에만 두어 나중에 이름만 바꾸면 되게 한다.

## Docs

구현할 때 실제 화면에 맞춰 문구를 확인한다.

**설치하기**

1. 회사 PC라면 먼저 IT 담당자에게 개인이 만든 서명 없는 프로그램을 설치해도 되는지 묻는다. 허락받지 못하면 설치하지 않는다.
2. GitHub에 로그인해 Actions의 `installer` 실행 가운데 main에서 수동으로 실행해 성공한 것을 연다. 아티팩트 `installer`를 받아 압축을 푼다. 90일이 지나 사라졌으면 "Run workflow"로 다시 만든다.
3. 이름이 `-setup.exe`로 끝나는 파일을 실행하고 안내를 따른다. 관리자 암호를 묻지 않아야 정상이다. 물으면 취소하고 알린다.

**"Windows의 PC 보호" 화면이 나오면.** 서명하지 않은 프로그램이라 나온다. 안전하다는 뜻도 위험하다는 뜻도 아니며 새 버전마다 다시 나올 수 있다. 회사 PC라면 멈추고 IT 담당자에게 묻는다. 내 PC라면 2번대로 직접 받은 파일일 때만 계속할지 스스로 정한다. 계속할 수 없거나 스마트 앱 컨트롤, 백신이 막으면 설치를 멈추고 알린다. Windows나 백신의 보호 기능을 끄거나 예외로 등록하지 않는다.

**인터넷이 없는 PC라면.** 화면을 그리는 Microsoft 구성 요소 WebView2가 이미 있으면 인터넷 없이 설치된다. Windows 11에는 들어 있고 Windows 10에도 대부분 있다. 없으면 설치 파일이 Microsoft 서버에서 받으므로 이때만 인터넷이 필요하다. 받지 못하면 앱을 설치하지 않고 알린다. 회사 PC라면 IT 담당자에게 "WebView2 Runtime" 설치를 요청한다. 내 PC라면 다른 PC에서 Microsoft 공식 페이지의 "Evergreen Standalone Installer"(x64)를 받아 옮겨 설치한 뒤 다시 실행한다.

**새 버전 설치하기.** 메모를 저장하고 앱을 닫은 뒤 새 설치 파일을 실행한다. "설치하기 전에 제거하기"와 "제거하지 않기" 가운데 무엇을 골라도 태그와 메모는 남는다. 이전 버전으로 되돌려 설치하지 않는다.

**제거하기.** Windows의 설정 > 앱에서 제거한다. 태그, 메모, 백업은 PC에 남고 다시 설치하면 이어서 쓸 수 있다. PC를 남에게 넘길 때처럼 기록까지 지우려면 제거한 뒤 데이터 폴더를 직접 지운다. 되돌릴 수 없다. 이 폴더에는 파일 이름, 경로, 태그, 메모가 암호화되지 않은 채 들어 있다.

**앱 이름이 바뀐 버전을 설치할 때.** Windows는 이름이 다르면 다른 프로그램으로 본다. 이전 이름의 앱을 먼저 제거하고 새 버전을 설치한다. 데이터 폴더는 이름과 관계없이 같아서 태그와 메모가 그대로 보인다.

## Non-goals

- 코드 서명, 자동 업데이트, 새 버전 알림, 공개 배포(Release, Store), 태그 푸시
- 모든 사용자용 설치, MSI, ARM64용과 32비트용 설치 파일, WebView2를 통째로 넣은 설치 파일
- 설치 프로그램에서 태그와 메모를 지우는 기능
- 앱 이름 정하기, 앱 아이콘 바꾸기
- DB 구조와 백업 방식의 변경

**써 본 뒤에 할 일.** 옮긴 파일에 태그를 다시 잇는 기능(DB 구조 V2), 여러 날치 백업, AI 기능은 이 설치 파일에 없다. 나중에 새 버전으로 들어와도 태그와 메모가 남도록 다음을 지킨다.

- 식별자 `io.github.leejoopil.file-tidy`는 앱 이름이 정해져도 바꾸지 않는다. 데이터 폴더의 위치가 이 값으로 정해진다.
- 설치 프로그램은 데이터 폴더를 전혀 다루지 않는다. 남길 파일의 이름을 적어 두지 않으므로 백업 파일의 종류가 늘어도 고칠 것이 없다.
- DB 구조를 바꾸는 새 버전은 바꾸기 전에 스스로 백업한다. 그 뒤에 이전 버전을 설치하면 앱이 `NewerVersion`으로 열기를 거부하고 파일은 바꾸지 않는다.

## Requirements

- REQ-1: 설치 프로그램 shall 15MB(15,000,000바이트) 이하의 파일 하나로, 관리자 권한을 요구하지 않고 현재 사용자의 `%LOCALAPPDATA%` 아래에만, Visual C++ 런타임이 따로 없어도 실행되는 앱을 설치한다.
- REQ-2: When 같은 버전이나 더 새로운 버전을 덮어 설치하거나 앱을 제거하면, 설치 프로그램과 제거 프로그램 shall 화면의 선택 항목이나 `/DELETEAPPDATA` 인자와 관계없이 데이터 폴더의 모든 파일을 그대로 둔다.
- REQ-3 (REQ-2): 설치와 제거 화면 shall 한국어로 표시되고, 데이터 삭제 항목에는 태그와 메모가 지워지지 않는다고, 앱이 켜져 있다는 안내에는 저장하지 않은 메모가 사라진다고 적는다.
- REQ-4: IF WebView2가 없으면, THEN 설치 프로그램 shall 함께 넣은 Microsoft 부트스트래퍼로 설치하고, 설치하지 못하면 앱을 설치하지 않고 이유를 알린다.
- REQ-5 (REQ-4): 설치와 제거 프로그램 shall WebView2를 받는 것 말고는 네트워크를 쓰지 않고, 정리 대상 파일과 데이터 폴더의 내용을 읽거나 보내지 않는다.
- REQ-6: 화면에 보이는 앱 이름 shall `tauri.conf.json`의 `productName` 한 곳에서만 정해지고, 데이터 폴더와 중복 실행 확인에 쓰는 식별자는 이름과 따로 고정된다.
- REQ-7: When 앱의 화면이 준비되면, 앱 shall 창 제목을 `<앱 이름> <버전>`으로 바꾸고, 측정 스크립트는 앱 이름과 관계없이 이 제목을 준비 신호로 쓴다.
- REQ-8: When 관련 파일이 바뀐 PR이 올라오거나 사용자가 수동으로 실행하면, 설치 워크플로 shall 설치 파일을 만들어 확인하고, 모두 통과한 파일만 90일 보관 아티팩트로 올린다.
- REQ-9 (REQ-8): 설치 워크플로 shall `contents: read` 권한만 갖고, secret을 참조하지 않으며, 외부 액션은 커밋 SHA로, `tauri-cli`는 정확한 버전과 잠금 파일로 고정하고, 기존 `windows`와 `measure-idle` 검사를 깨뜨리지 않는다.
- REQ-10 (REQ-2): IF 설치나 제거가 거부되거나 취소되거나 도중에 실패하면, THEN 설치 프로그램과 제거 프로그램 shall 데이터 폴더의 모든 파일을 그대로 둔다.
- REQ-11 (REQ-7): IF 화면이 준비되지 않거나 CSP가 동작하지 않으면, THEN 앱 shall 창 제목에 버전을 붙이지 않는다.
- REQ-12 (REQ-8): IF 빌드나 확인이 하나라도 실패하면, THEN 설치 워크플로 shall 설치 파일을 올리지 않고 실행을 실패로 끝낸다.

## Acceptance

`$GREEN`은 정상 `installer` 실행, `$WIN`과 `$IDLE`은 같은 커밋의 `windows`와 `measure-idle` 실행의 번호다. `check-installer.ps1`은 확인마다 `CHECK <이름>: ok`를 출력하고, 하나라도 다르면 `CHECK FAILED <이름>`을 출력하고 종료 코드 1로 끝난다. 아래에서 `L`은 `gh run view "$GREEN" --log`의 출력이다.

**PC 없이 확인하는 것** (GitHub의 Windows 러너와 개발 PC)

- AC-1 (REQ-1): 설치 파일이 관리자 권한을 요구하지 않는다고 선언하고, 앱과 제거 정보가 현재 사용자 쪽에만 생긴다 · verify: `echo "$L" | grep -F 'CHECK no-admin: ok' && echo "$L" | grep -F 'CHECK per-user-only: ok'`
- AC-2 (REQ-1): 설치 파일이 15,000,000바이트 이하이고 설치된 실행 파일이 `VCRUNTIME140`을 찾지 않는다 · verify: `echo "$L" | grep -F 'CHECK size: ok' && echo "$L" | grep -F 'CHECK static-runtime: ok'`
- AC-3 (REQ-2, REQ-10): 낮은 버전 위에 새 버전을, 다시 같은 버전을 덮어 설치해도 데이터 폴더의 파일 목록과 SHA-256이 같다. 앱이 모르는 이름의 파일과 하위 폴더도 넣어 비교한다. 낮은 버전으로 덮으려다 거부된 뒤에도 같다 · verify: `echo "$L" | grep -F 'CHECK upgrade-keeps-data: ok' && echo "$L" | grep -F 'CHECK reinstall-keeps-data: ok' && echo "$L" | grep -F 'CHECK refused-downgrade-keeps-data: ok'`
- AC-4 (REQ-2): 기본 제거와 `/DELETEAPPDATA`를 붙인 제거 뒤에도 같은 파일이 모두 같고, 다시 설치한 앱이 그 DB를 연다 · verify: `echo "$L" | grep -F 'CHECK uninstall-keeps-data: ok' && echo "$L" | grep -F 'CHECK delete-flag-keeps-data: ok' && echo "$L" | grep -F 'CHECK reopen-after-reinstall: ok'`
- AC-5 (REQ-2): 보호 장치를 뺀 확인용 설치 파일에서는 같은 방법으로 데이터 폴더가 지워진다. AC-4의 확인이 실제로 잃는 경우를 잡아낸다는 증거다 · verify: `echo "$L" | grep -F 'CHECK unprotected-loses-data: ok'`
- AC-6 (REQ-3, REQ-4, REQ-6): 사용자별 설치, 한국어, 부트스트래퍼 포함, 다운그레이드 차단, 보호 장치, 바꾼 문구 두 개, 식별자가 정해 둔 값과 같고, 화면 파일과 문구에 앱 이름이 없다 · verify: `cargo test -p file-tidy-app --locked --test config`
- AC-7 (REQ-4): 함께 넣은 부트스트래퍼의 디지털 서명이 유효하고 서명자가 Microsoft Corporation이다 · verify: `echo "$L" | grep -F 'CHECK webview2-signature: ok'`
- AC-8 (REQ-5): 직접 쓴 훅에 네트워크나 다른 프로그램을 부르는 명령이 없다 · verify: `test -f crates/app/installer/hooks.nsh && ! grep -niE 'NSISdl|inetc|https?:|Exec|System::Call|FileOpen' crates/app/installer/hooks.nsh`
- AC-9 (REQ-7, REQ-9, REQ-11): 임시 이름과 한글 이름 모두에서 준비 신호가 `<이름> <버전>`으로 바뀌고 다른 제목은 무시되며, 새 제목으로 측정이 끝까지 된다 · verify: `cargo test -p file-tidy-app --locked && gh run view "$IDLE" --json conclusion --jq .conclusion | grep -qx success`
- AC-10 (REQ-8): 아티팩트에 설치 파일 하나만 있고 SHA-256이 로그에 적힌 값과 같다 · verify: `D=$(mktemp -d) && gh run download "$GREEN" -n installer -D "$D" && test "$(find "$D" -type f | wc -l | tr -d ' ')" = 1 && H=$(find "$D" -name '*-setup.exe' -exec shasum -a 256 {} + | cut -c1-64) && test -n "$H" && echo "$L" | grep -iF "SHA256 $H"`
- AC-11 (REQ-9, REQ-12): 권한은 `contents: read`뿐이고 secret 참조가 없으며 액션과 `tauri-cli`가 고정되어 있고, 올리는 단계에 실패해도 실행하는 조건이 없다 · verify: `ruby -ryaml -e 'w=YAML.load_file(".github/workflows/installer.yml"); j=w["jobs"].values; s=j.flat_map{|x| x["steps"]}; u=s.map{|x| x["uses"]}.compact; exit(w["permissions"]=={"contents"=>"read"} && j.none?{|x| x.key?("permissions")} && s.none?{|x| x.key?("if") || x.key?("continue-on-error")} && u.all?{|a| a =~ /@[0-9a-f]{40}\z/})' && ! grep -nE 'secrets|pull_request_target' .github/workflows/installer.yml && grep -F 'cargo install tauri-cli --version =2.13.1 --locked' .github/workflows/installer.yml`
- AC-12 (REQ-9): macOS와 Windows에서 clippy와 전체 테스트가 통과한다 · verify: `cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked && gh run view "$WIN" --json conclusion --jq .conclusion | grep -qx success`

**Windows PC가 필요한 것**

- AC-13 (REQ-1, REQ-2, REQ-3, REQ-10): 실제 PC에서 아래 1~4를 확인한다 · verify: 사람이 확인하고 결과를 Result에 적는다. 확인하기 전에는 unknown이다
- AC-14 (REQ-4): WebView2가 없는 PC에서 인터넷이 있으면 설치되고, 없으면 앱을 설치하지 않고 이유를 알린다 · verify: 그런 PC가 있을 때 사람이 확인한다. 없으면 unknown으로 두고 "확인하지 못함"이라고 적는다

1. 관리자 암호를 묻지 않고 설치되고, 화면이 한국어이며 앱이 켜진다. SmartScreen이나 백신이 어떻게 반응했는지 적는다.
2. 태그와 메모를 단 뒤 같은 설치 파일을 다시 실행해 덮어 설치한다. 태그와 메모가 보인다.
3. 제거 화면의 항목을 선택하고 제거한 뒤 다시 설치한다. 태그와 메모가 보인다.
4. 앱을 켜 둔 채 설치 파일을 실행한다. 저장하지 않은 메모가 사라진다는 안내가 나오고, 취소하면 앱이 그대로 켜져 있다.

두 번째 버전이 나오면 "설치하기 전에 제거하기"를 골라 태그와 메모가 남는지도 확인한다.

## Scope

- write: `crates/app/tauri.conf.json`
- write: `crates/app/installer/hooks.nsh`
- write: `crates/app/installer/Korean.nsh`
- write: `crates/app/src/main.rs`
- write: `crates/app/src/native.rs`
- write: `crates/app/src/message.rs`
- write: `crates/app/ui/index.html`
- write: `crates/app/tests/config.rs`
- write: `.moai/tools/measure-idle.ps1`
- write: `.moai/tools/check-installer.ps1`
- write: `.github/workflows/installer.yml`
- write: `.moai/specs/SPEC-20261227-windows-installer/spec.md`
- read-only: `crates/app/Cargo.toml`
- read-only: `crates/app/tests/ui.rs`
- read-only: `crates/app/ui/app.js`
- forbidden: `crates/core/**`
- forbidden: `Cargo.lock`
- forbidden: `clippy.toml`
- forbidden: `rust-toolchain.toml`
- forbidden: `.github/workflows/windows.yml`
- forbidden: `.github/workflows/measure-idle.yml`

## Plan

PR 하나, 커밋 두 개로 한다. 태그와 메모 편집이 머지된 main에서 시작한다.

**커밋 1. 앱 이름을 한 곳으로 모으고 창 제목을 정리한다**

1. `main.rs`와 `tests/config.rs`의 테스트를 먼저 바꿔 실패를 확인한다.
2. `main.rs`에서 `generate_context!()`를 맨 앞에서 만들고 `package_info()`의 이름과 버전을 쓴다. 이름은 `productName`에서, 버전은 `Cargo.toml`에서 온다. 처음 제목은 `<이름>`, 화면이 `file-tidy-ready`를 보내면 `<이름> <버전>`으로 바꾼다. `file-tidy-csp-off`는 그대로 둔다. 두 신호는 화면에 보이지 않는 내부 값이라 이름이 정해져도 바꾸지 않는다.
3. `native.rs`의 알림 창과, 저장하지 않은 글이 있을 때 닫을지 묻는 창은 제목을 인자로 받는다. 뮤텍스 이름은 바꾸지 않는다.
4. `message.rs`의 문구에서는 앱 이름을 빼고 "이 프로그램"이라고 쓴다. `index.html`의 `<title>`과 `<h1>`은 "내 파일 목록"으로 바꾼다. 앱 이름은 창 제목에 보인다.
5. `measure-idle.ps1`의 준비 확인을 `-cmatch '^.+ \d+\.\d+\.\d+$'`로 바꾼다. 같은 커밋에 넣어야 측정이 끊기지 않는다. 파일은 ASCII로 유지한다.

나중에 이름이 정해지면 `productName`만 바꾸고 버전을 올린다. `\ / : * ? " < > |`는 쓸 수 없다.

**커밋 2. 설치 파일과 확인**

6. `tests/config.rs`에 AC-6의 테스트를 먼저 넣고 실패를 확인한다.
7. `tauri.conf.json`의 `bundle`에 다음을 넣는다. `active`는 `false`로 두고 설치 파일은 `--bundles nsis`를 줄 때만 만든다.
   - `publisher`: `LEEJOOPIL`. 비워 두면 식별자의 두 번째 부분인 `github`로 표시된다.
   - `windows`: `webviewInstallMode` `{"type": "embedBootstrapper"}`, `allowDowngrades` `false`
   - `windows.nsis`: `installMode` `currentUser`, `languages` `["Korean"]`, `installerHooks` `installer/hooks.nsh`, `customLanguageFiles` `{"Korean": "installer/Korean.nsh"}`
8. `hooks.nsh`에는 `NSIS_HOOK_PREUNINSTALL` 하나만 두고 `StrCpy $DeleteAppDataCheckboxState 0`을 넣는다. 템플릿은 이 값이 1일 때만 데이터 폴더를 지운다.
9. `Korean.nsh`는 tauri-cli 2.13.1의 같은 파일을 라이선스 표시와 함께 복사하고 두 문구만 바꾼다.
   - `deleteAppData`: "태그와 메모는 지우지 않습니다(선택해도 PC에 남음)"
   - `appRunningOkKill`: 앱이 켜져 있으며 "확인"을 누르면 앱을 끝내고 저장하지 않은 메모는 사라진다는 안내. 저장하려면 "취소"를 누르라고 적는다.
10. `check-installer.ps1`을 만든다. GitHub 러너가 아니면 거부한다. 실제 PC의 태그를 건드리지 않기 위해서다. 순서는 다음과 같다.
    - 낮은 버전 `0.0.1`을 `/S`로 설치하고 앱을 켜 준비 제목을 기다렸다가 닫아 실제 DB와 백업을 만든다. 앱이 모르는 파일 `meta-day-1.db`와 하위 폴더의 파일 하나를 더하고 목록과 SHA-256을 적는다. WebView2가 스스로 바꾸는 `EBWebView`만 뺀다. 비교할 파일이 없으면 실패다.
    - 새 버전을 덮어 설치하고, 한 번 더 설치하고, 낮은 버전이 거부되는지 보고, 제거하고, 다시 설치해 `/DELETEAPPDATA`를 붙여 제거한다. 단계마다 비교한다. 설치된 버전과 실행 파일이 있는지도 보아 아무 일도 하지 않은 설치를 통과시키지 않는다.
    - 다시 설치한 앱이 준비 제목까지 가는지 본다. 이 제목은 DB를 연 뒤에만 나온다. 저장하지 않은 글이 있으면 앱이 닫기 전에 묻고 기다리므로, 확인하는 동안 메모나 태그 칸에 글을 넣지 않는다.
    - 마지막으로 앱을 제거하고, 보호 장치를 뺀 `0.0.1`을 설치해 `/DELETEAPPDATA`로 제거하면 데이터 폴더가 사라지는지 본다.
    - 제거 프로그램은 자신을 임시 폴더로 복사해 돌므로 `_?=<설치 폴더>`를 맨 뒤에 붙여 끝날 때까지 기다린다.
11. `installer.yml`을 만든다. `crates/**`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `check-installer.ps1`, 이 워크플로가 바뀐 PR과 수동 실행에서 `windows-2025`로 돈다. 제한 시간은 60분이다.
    - 기존과 같은 SHA의 checkout과 Rust 설치, `cargo install tauri-cli --version =2.13.1 --locked`
    - `crates/app`에서 `cargo tauri build --bundles nsis --ci -- --locked`
    - 확인용 `0.0.1`은 다시 빌드하지 않고 `cargo tauri bundle --bundles nsis --ci --config <파일>`로 만든다. 임시 설정 파일은 `version`을 `0.0.1`로 하고 `installerHooks`를 `null`로 지운다. 이 파일은 올리지 않는다.
    - `check-installer.ps1`을 실행하고 커밋, 버전, 크기, SHA-256을 로그와 요약에 적는다.
    - 새 버전의 설치 파일 하나만 기존과 같은 SHA의 `actions/upload-artifact`로 `installer`라는 이름으로 올린다.
12. 결과를 Result에 적고 `moai spec check`와 별도 컨텍스트의 리뷰를 거친다. 머지한 뒤 main에서 수동으로 실행한 파일을 사용자에게 안내한다.

**버전.** `crates/app/Cargo.toml`에만 적는다. 첫 설치 파일은 `0.1.0`이고, 새 설치 파일을 줄 때마다 올린다. 고친 것만 있으면 끝자리를, 기능이 늘거나 DB 구조가 바뀌면 가운데 자리를 올린다.

**되돌리는 방법.** PR을 되돌리면 설치 파일을 더 만들지 않는다. 이미 설치한 앱과 데이터는 그대로다. 문제가 있는 버전은 이전 버전으로 덮지 않고, 고친 더 높은 버전을 만들어 설치한다.

## Risks

**태그와 메모**

- **보호는 설치된 제거 프로그램 안에 있다.** 새 버전을 설치할 때 도는 것은 이전 버전의 제거 프로그램이다. 보호가 없는 설치 파일을 한 번이라도 주면 나중에 고칠 수 없으므로 AC-3~AC-5를 통과하기 전에는 사용자에게 주지 않는다.
- **`$DeleteAppDataCheckboxState`는 Tauri의 내부 이름이다.** `tauri-cli`를 올리면 바뀔 수 있다. 버전을 고정하고, 올릴 때 같은 확인을 다시 돌린다.
- **데이터 삭제 항목은 문구만 바뀌고 칸은 남는다.** 없애려면 템플릿을 통째로 복사해 관리해야 한다. 써 보고 어색하면 다시 정한다.
- **앱을 켜 둔 채 설치하고 "확인"을 누르면 저장하지 않은 메모는 사라진다.** 앱을 강제로 끝내므로 창을 닫을 때의 질문은 나오지 않는다. 저장한 것은 SQLite가 지킨다. 명령으로 하는 자동 설치는 묻지 않고 앱을 끝내므로 사용자에게 안내하지 않는다.
- **데이터 폴더를 직접 지우거나 디스크가 고장 나면 백업도 함께 사라진다.** 여러 날치 백업과 함께 나중에 다룬다.

**설치가 막히는 경우**

- **서명이 없어 SmartScreen 경고가 뜨고, 회사 정책이면 계속할 수 없다.** 설치할 PC가 회사 PC인지 아직 모른다.
- **스마트 앱 컨트롤이 켜진 PC에서는 알려지지 않은 서명 없는 앱이 기본으로 막힌다.** 회사의 실행 제한 정책이나 백신도 막을 수 있다. 막히면 그 PC에는 설치하지 않고 서명을 별도 작업으로 검토한다.
- **WebView2가 없고 인터넷도 없는 PC에는 바로 설치되지 않는다.** 통째로 넣으면 약 127MB가 늘어 15MB 기준을 넘는다. Docs의 방법으로 WebView2를 먼저 설치한다.
- **WebView2가 없는 경우는 러너에서 확인하지 않는다.** 러너에는 이미 있고, 지우고 돌리는 방법이 되는지 확인되지 않았다.

**만드는 과정**

- **`tauri-cli`와 번들러가 받는 도구를 믿어야 한다.** 번들러는 NSIS 3.13과 플러그인을 GitHub에서 받아 해시를 확인하지만 NSIS는 약한 SHA-1이다. 부트스트래퍼는 해시를 확인하지 않아 AC-7로 서명을 본다. secret과 쓰기 권한이 없는 작업에서만 돌린다.
- **공개 저장소라 GitHub에 로그인한 다른 사람도 설치 파일을 받을 수 있다.** 비밀이나 개인 정보를 넣지 않는다.
- **훅, 한국어 파일, 설정을 지운 확인용 설치 파일은 아직 만들어 보지 않았다.** 첫 실행에서 확정한다. 세 번 시도해도 안 되면 멈추고 보고한다.
- **설치 파일은 5~6MB로 추측한다.** 압축한 실행 파일 묶음이 약 4MB이고 부트스트래퍼가 약 1.8MB다.

## Interview

- Q1: 이 SPEC(개정 3)을 승인할까요? → A: 승인하고 바로 구현. 독립 리뷰와 Windows 검사를 통과하면 main에 머지한다
- Q2: 앱 이름은 임시 이름 `file-tidy`로 먼저 설치하고 나중에 정할까요? → A: 임시 이름으로 먼저 설치하는 계획을 승인함
- Q3: 설치할 PC가 회사 PC인가요? → A: 아직 답이 없음. 설치하기 전에 다시 묻는다

## Decisions

모두 사용자가 승인한 계획에 들어 있다.

| Id | Decision | Basis | Undo |
| --- | --- | --- | --- |
| D-1 | NSIS로 현재 사용자에게만 설치하고 MSI는 만들지 않는다 | `currentUser`는 관리자 권한이 필요 없고 `%LOCALAPPDATA%`에 설치한다 [S1][S2] | `installMode`를 바꾼다 |
| D-2 | 훅 한 줄로 데이터 삭제를 막고 문구를 바꾼다 | 선택 항목이나 `/DELETEAPPDATA`가 켜지면 템플릿이 `%APPDATA%`와 `%LOCALAPPDATA%`의 식별자 폴더를 통째로 지운다 [S2] | 훅을 뺀다. 태그를 잃을 수 있으므로 사용자에게 먼저 묻는다 |
| D-3 | 앱이 켜져 있으면 템플릿의 확인 창을 그대로 쓰고 문구만 바꾼다 | 화면 설치는 묻고 나서만 앱을 끝낸다. 직접 만든 실행 확인은 코드와 확인 항목이 크게 늘어난다 [S2] | 훅에 뮤텍스 확인을 더한다 |
| D-4 | WebView2는 `embedBootstrapper`로 설치한다 | 약 1.8MB만 는다. 기본값인 `downloadBootstrapper`는 설치할 때 NSISdl로 받는데 이 플러그인은 HTTPS를 지원하지 않는다. `offlineInstaller`는 약 127MB다 [S1][S2][S4] | `webviewInstallMode`를 바꾼다 |
| D-5 | `allowDowngrades`를 `false`로 둔다 | 기본값은 `true`다. 나중에 DB 구조가 바뀐 뒤 이전 버전으로 덮는 실수를 줄인다 [S2][S3] | 값을 바꾼다 |
| D-6 | 이름은 `productName`에만 두고 식별자는 고정한다 | Tauri가 이 값을 앱의 `package_info().name`에도 넣는다. 설치 폴더와 제거 정보도 이 값을 쓰므로, 바꾸면 다른 프로그램으로 설치된다 [S2][S5] | 첫 설치 전에 이름을 정하면 다시 설치할 일이 없다 |
| D-7 | 보호 장치를 뺀 확인용 설치 파일로 확인 방법을 검증한다 | 일부러 실패시키는 임시 PR이 필요 없고, 바뀔 때마다 다시 확인된다 | 임시 PR로 확인한다 |
| D-8 | Actions 아티팩트로만 받고 게시자는 `LEEJOOPIL`로 한다 | 공개 배포는 범위 밖이다. 게시자 값은 이미 공개된 식별자에 있는 이름이다 [S3] | `publisher`를 바꾼다 |
| D-9 | `tauri-cli` 2.13.1을 `cargo install`로 고정한다 | 2026-12-27 기준 최신 정식 버전이고 앱의 `tauri` 2.13.1과 맞는다. Rust 1.92 이상이 필요하다 [S6] | 버전을 바꾸고 확인을 다시 돌린다 |

**출처** (2026-12-27에 확인)

- [S1] <https://v2.tauri.app/distribute/windows-installer/>: 사용자별 설치, WebView2 방식별 크기와 인터넷 필요 여부, 훅 이름
- [S2] <https://github.com/tauri-apps/tauri/tree/tauri-cli-v2.13.1/crates/tauri-bundler/src/bundle/windows/nsis>: `installer.nsi`, `mod.rs`와 하위 폴더의 `process.nsh`, `webview2.nsh`, `reinstall.nsh`, `uninstall-confirm.nsh`, `Korean.nsh`
- [S3] <https://v2.tauri.app/reference/config/>: 설정의 이름과 기본값, `productName`에 쓸 수 없는 글자
- [S4] <https://nsis.sourceforge.io/Docs/NSISdl/ReadMe.txt>: "HTTPS is not supported, only plain HTTP!"
- [S5] `tauri-codegen` 2.8.1의 `src/context.rs`(이름과 버전의 출처), `tauri-utils` 2.11.1의 `src/config.rs`(`staticVCRuntime` 기본값 `true`)
- [S6] <https://crates.io/crates/tauri-cli>
- [S7] <https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution>: Windows 11과 10의 WebView2, 온라인과 오프라인 설치, 권한에 따른 설치 범위
- [S8] <https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation>, <https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/overview>: 서명 없는 파일의 경고와 차단
- [S9] <https://nsis.sourceforge.io/Docs/Chapter3.html>: `/S`와 `_?=`

## Result

2026-12-27에 커밋 `ac84cd02d70149f1194737e189c8b848baf49ffb`에서 확인했다. `GREEN=52065693489`, `WIN=52065693423`, `IDLE=52065693422`(PR #23)이다. 이 SPEC만 바꾼 뒤 커밋은 코드가 같다.

- AC-1: met — `CHECK no-admin: ok`, `CHECK per-user-only: ok`.
- AC-2: met — `CHECK size: ok`(4,815,475바이트), `CHECK static-runtime: ok`.
- AC-3: met — `CHECK upgrade-keeps-data: ok`, `CHECK reinstall-keeps-data: ok`, `CHECK refused-downgrade-keeps-data: ok`. 단계마다 파일 6개의 이름과 SHA-256이 같았다.
- AC-4: met — `CHECK uninstall-keeps-data: ok`, `CHECK delete-flag-keeps-data: ok`, `CHECK reopen-after-reinstall: ok`.
- AC-5: met — `CHECK unprotected-loses-data: ok`. 보호 장치를 뺀 설치 파일에서는 데이터 폴더가 지워졌다.
- AC-6: met — `config` 테스트 9개가 통과했다.
- AC-7: met — `CHECK webview2-signature: ok`.
- AC-8: met — 훅에서 찾은 줄 0개.
- AC-9: met — 로컬 테스트가 통과했고 실행 52065693422가 새 제목으로 끝까지 측정했다.
- AC-10: met — 받은 파일은 하나이고 SHA-256이 로그의 `a398984c5220d60e39c48ece1a25168017e5e86720e82ef3b95a67030af4463a`와 같다.
- AC-11: met — 권한, secret 참조, 액션과 `tauri-cli` 고정을 검사하는 명령이 통과했다.
- AC-12: met — macOS에서 clippy와 테스트 345개가 통과했고, Windows의 실행 52065693423도 성공했다.
- AC-13: unknown — 실제 Windows PC에서 아직 확인하지 않았다.
- AC-14: unknown — WebView2가 없는 PC에서 아직 확인하지 않았다.

그 밖의 기록:

- **유휴 CPU의 중앙값이 0.562%로 목표 0.5%를 조금 넘었다**(다섯 번 0.459~0.92%). 앞 PR의 러너 값은 0.46% 안팎이었다. 이 변경은 켜 둔 동안 도는 코드를 더하지 않았고 러너 값은 참고용이다. 실제 PC에서 다시 잰다.
- 번들러는 NSIS 3.13을 받아서 썼다. 설치 작업은 12분 30초 걸렸다.
- `tauri-cli` 2.13.1의 잠금 파일에 든 `serde` 1.0.229가 crates.io에서 회수(yank)되었다는 경고가 나온다. 설치는 되었다. 이유는 확인하지 않았고, `tauri-cli`를 올릴 때 다시 본다.
- Acceptance의 명령은 bash에서 돌린다. zsh의 `echo`는 로그에 든 `\c`에서 출력을 끊어 AC-10이 실패한 것처럼 보인다.
- PR에서 만든 파일의 커밋은 GitHub가 만든 임시 머지 커밋이다. 사용자에게는 main에서 수동으로 실행한 파일만 안내한다.
- 자동 확인은 `/S`와 `/DELETEAPPDATA`로만 했다. 화면에서 "설치하기 전에 제거하기"나 제거 화면의 항목을 고르는 것은 AC-13과 두 번째 버전에서 확인한다.
