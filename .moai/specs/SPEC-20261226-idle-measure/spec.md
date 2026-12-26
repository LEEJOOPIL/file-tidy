---
id: SPEC-20261226-idle-measure
title: "빈 창의 메모리와 시작 속도 측정"
status: approved
revision: 1
created: 2026-12-26
approval: {by: user, at: 2026-12-26, basis: "승인 질문에 '승인할게 구현 시작해'라고 답함", digest: "sha256:dd0aef77f4e82de0688fb697e39bed93b2120a424091a70fc18640d7bb28d911"}
---

# 빈 창의 메모리와 시작 속도 측정

## Intent

화면 기능을 만들기 전에 Tauri로 만든 창이 메모리 8GB PC에서 쓸 만큼 가벼운지 확인해야 한다. 아무 기능이 없는 빈 창 앱과, 그 앱의 메모리·시작 시간·CPU를 재는 스크립트를 만든다.

지금은 8GB Windows PC가 없어 GitHub의 Windows 러너에서 참고값만 잰다. 이 값으로는 목표 달성 여부를 판정하지 않는다. 같은 실행 파일과 스크립트를 아티팩트로 남겨, PC가 생기면 그대로 잰다.

목표는 유휴 메모리 200MB 이하, 시작 2초 이하, 유휴 CPU는 코어 1개의 0.5% 이하다.

## Docs

실제 8GB PC에서 재는 방법:

1. GitHub에 로그인해 Actions의 `measure-idle` 실행에서 아티팩트 ZIP을 받는다. main에서 수동으로 실행한 것을 쓴다. 보관 기간이 지났으면 "Run workflow"로 다시 만든다.
2. ZIP 파일의 속성에서 "차단 해제"를 선택하고 압축을 푼다. 서명되지 않은 실행 파일이므로 이 저장소의 실행에서 받은 것인지 먼저 확인한다.
3. 다른 프로그램을 닫고 전원을 연결한 뒤, 압축을 푼 폴더에서 PowerShell을 열어 실행한다.
   `powershell -ExecutionPolicy Bypass -File .\measure-idle.ps1 -ExePath .\file-tidy-app.exe -OutFile .\result-8gb.json`
   ZIP에 든 `result.json`은 GitHub 러너의 결과이므로 판정에 쓰지 않는다. 같은 이름의 파일이 이미 있으면 측정을 시작하지 않으므로, 다시 잴 때는 새 이름을 쓴다.
4. 측정하는 동안 PC를 건드리지 않는다. 창이 여섯 번 떴다 닫힌다.
5. `result-8gb.json`의 `usable_ram_gb`가 8에 가깝고 `cpu_unread_processes`가 모두 0인지 확인하고 결과를 판정에 쓴다. Windows가 일부를 따로 잡아 두어 8GB PC에서도 7.8처럼 조금 작게 나온다. 목표를 넘으면 화면 개발을 멈추고 네이티브 화면과 비교해 다시 정한다.

## Non-goals

- 8GB PC에서의 목표 달성 판정. PC가 생긴 뒤에 한다.
- 폴더 추가, 검색, 태그 같은 화면 기능과 핵심 크레이트 연결
- 설치 프로그램, 코드 서명, 공개 배포
- 네이티브 화면 시제품과의 비교
- 목표를 넘었을 때 머지를 막는 검사
- 빌드 캐시, macOS·Linux에서의 측정

## Requirements

- REQ-1: When 앱을 실행하면, 앱 shall 빈 창 하나를 띄우고 CSP 차단과 첫 화면 그리기를 확인한 뒤 창 제목을 `file-tidy-ready`로 바꾼다.
- REQ-2 (REQ-1): IF 인라인 스크립트가 CSP에 차단되지 않으면, THEN 앱 shall 창 제목을 `file-tidy-csp-off`로 바꾼다.
- REQ-3: 앱 shall capability, 자체 IPC 명령, 플러그인, 원격 주소를 하나도 두지 않는다.
- REQ-4: When 측정 스크립트를 실행하면, 측정 스크립트 shall 준비 실행 1회와 측정 5회로 시작 시간, 하위 프로세스를 포함한 유휴 메모리, 유휴 CPU의 중앙값을 JSON으로 남긴다.
- REQ-5 (REQ-4): IF 창 준비, CSP, WebView2 프로세스 확인, 5회 측정 가운데 하나라도 실패하면, THEN 측정 스크립트 shall 이유를 출력하고 종료 코드 1로 끝난다.
- REQ-6 (REQ-4): IF 측정값이 목표를 넘으면, THEN 측정 스크립트 shall 해당 지표를 `met: false`와 경고로 알리고 종료 코드 0으로 끝난다.
- REQ-7: When 관련 파일이 바뀐 PR이 올라오거나 사용자가 수동으로 실행하면, 측정 워크플로 shall `windows-2025`에서 릴리스 실행 파일을 만들고 측정해 실행 파일, 스크립트, 결과를 90일 보관 아티팩트로 올린다.
- REQ-8 (REQ-7): IF 빌드나 측정이 실패하면, THEN 측정 워크플로 shall 실행을 실패로 끝낸다.
- REQ-9: 측정 워크플로 shall `contents: read` 권한만 갖고, secret을 참조하지 않으며, 외부 액션을 커밋 SHA로 고정한다.
- REQ-10: 측정 워크플로 shall 결과가 러너의 참고값이며 8GB PC의 판정이 아니라고 표시한다.
- REQ-11: 기존 Windows 검사 shall 앱 크레이트를 포함한 워크스페이스에서 계속 통과한다.

## Acceptance

명령의 `$GREEN`은 정상 측정 실행, `$WIN`은 같은 커밋의 `windows` 실행, `$RED_CSP`는 CSP를 뺀 실행, `$RED_MISS`는 메모리 목표를 1MB로 낮춘 실행의 번호다. `$D`는 빈 임시 폴더이며 먼저 `gh run download "$GREEN" -n idle-measure -D "$D"`를 실행한다. `cargo`는 `~/.cargo/bin`에 있다. 실행 뒤 실제 값을 Result에 적는다.

- AC-1 (REQ-1): Windows에서 창이 뜨고 CSP가 인라인 스크립트를 실제로 차단한다 · verify: `jq -e '.window_ready and .csp_enforced' "$D/result.json"`
- AC-2 (REQ-2, REQ-5, REQ-8): CSP를 빼면 측정 단계와 실행 전체가 실패한다 · verify: `gh run view "$RED_CSP" --json conclusion,jobs --jq '.conclusion+" "+(.jobs[0].steps[]|select(.name=="measure")|.conclusion)' | grep -qx 'failure failure' && gh run view "$RED_CSP" --log-failed | grep -F 'csp-off'`
- AC-3 (REQ-3): 설정에 정해 둔 CSP가 있고 권한, IPC 명령, 플러그인, 원격 주소가 없다 · verify: `cargo test -p file-tidy-app --locked && ! test -e crates/app/capabilities && ! grep -nE 'invoke_handler|\.plugin\(' crates/app/src/main.rs`
- AC-4 (REQ-4): 5회 값과 중앙값이 있고, 회차마다 WebView2 프로세스가 1개 이상 잡히며, 빠뜨린 WebView2 프로세스가 없다 · verify: `jq -e '(.runs|length)==5 and all(.runs[]; .webview_count>=1 and .private_mb>0 and .private_mb<=.working_set_mb) and .stray_webview==0 and ([.memory,.startup,.cpu]|all(.median!=null))' "$D/result.json"`
- AC-5 (REQ-6): 목표를 넘으면 경고가 남고 실행은 성공한다 · verify: `gh run view "$RED_MISS" --json conclusion --jq .conclusion | grep -qx success && gh run view "$RED_MISS" --log | grep -F 'TARGET MISSED: memory'`
- AC-6 (REQ-7): 아티팩트에 실행 파일, 스크립트, 결과가 있고 보관 기간은 90일이다 · verify: `test -f "$D/file-tidy-app.exe" && test -f "$D/measure-idle.ps1" && test -f "$D/result.json" && grep -q 'retention-days: 90' .github/workflows/measure-idle.yml`
- AC-7 (REQ-9): 권한은 `contents: read`뿐이고 secret 참조가 없으며 액션은 모두 커밋 SHA로 고정된다 · verify: `ruby -ryaml -e 'w=YAML.load_file(".github/workflows/measure-idle.yml"); j=w["jobs"].values; u=j.flat_map{|x| x["steps"]}.map{|s| s["uses"]}.compact; exit(w["permissions"]=={"contents"=>"read"} && j.none?{|x| x.key?("permissions")} && j.all?{|x| x["timeout-minutes"]==30} && u.all?{|a| a =~ /@[0-9a-f]{40}\z/})' && ! grep -nE 'secrets|pull_request_target' .github/workflows/measure-idle.yml`
- AC-8 (REQ-10): 실행 로그에 참고값이라는 표시가 있다 · verify: `gh run view "$GREEN" --log | grep -F 'REFERENCE ONLY'`
- AC-9 (REQ-11): macOS와 Windows에서 clippy와 전체 테스트가 통과한다 · verify: `cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked && gh run view "$WIN" --json conclusion --jq .conclusion | grep -qx success`
- AC-10 (REQ-11): 핵심 크레이트, 금지 목록, Rust 버전, 기존 Windows 검사 파일은 그대로다 · verify: `git diff --exit-code bcb6b3bbca393054f7fc37c4210ef3f3f91617a3 -- crates/core clippy.toml rust-toolchain.toml .github/workflows/windows.yml`

## Scope

- write: `Cargo.toml`
- write: `Cargo.lock`
- write: `crates/app/**`
- write: `.moai/tools/measure-idle.ps1`
- write: `.github/workflows/measure-idle.yml`
- write: `.moai/specs/SPEC-20261226-idle-measure/spec.md`
- read-only: `REVIEW.md`
- forbidden: `crates/core/**`
- forbidden: `clippy.toml`
- forbidden: `rust-toolchain.toml`
- forbidden: `.github/workflows/windows.yml`

실패를 보여 주는 임시 브랜치에서만 `tauri.conf.json`과 `measure-idle.ps1`을 일부러 바꾸며, 그 브랜치는 머지하지 않는다.

## Plan

1. 설정 테스트 `crates/app/tests/config.rs`와 크레이트 뼈대를 먼저 만들고 실패를 확인한다. 설정은 `include_str!`로 읽는다. `fs::read`는 clippy가 막는다. 패키지는 `file-tidy-app`, 의존성은 `tauri` 2.13.1, `tauri-build` 2.8.1, 개발용 `serde_json`이다. `Cargo.lock`에서 기존 의존성의 버전이 바뀌지 않았는지 본다.
2. 빈 창 앱을 만든다.
   - 화면은 정적 HTML과 JS 파일 하나씩이며 Node와 Tauri CLI를 쓰지 않는다.
   - CSP는 `default-src 'none'; script-src 'self'; style-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`이다. `capabilities`는 빈 배열로 적는다.
   - `app.js`가 실행 중에 인라인 스크립트를 붙여 차단되는지 확인하고, `requestAnimationFrame`이 두 번 돈 뒤 `document.title`을 바꾼다. Rust는 정해 둔 두 제목만 창 제목으로 옮긴다.
   - macOS에서 clippy, 테스트, 릴리스 빌드를 확인한다. 릴리스 빌드에는 `--features tauri/custom-protocol`을 붙인다.
3. 측정 스크립트를 만든다. Windows PowerShell 5.1에서 돌도록 ASCII로만 쓴다.
   - 같은 앱이 이미 떠 있으면 끄지 않고 실패로 끝낸다.
   - 회차마다 실행, 준비 제목 대기(최대 30초), 30초 안정화, 메모리 측정, 30초 CPU 측정, 정상 종료를 한다. 종료되지 않으면 스크립트가 띄운 프로세스만 끝낸다.
   - 하위 프로세스는 `ParentProcessId`를 따라가 찾는다. 이 앱의 것인데 트리에 없는 WebView2가 있으면 실패로 끝낸다.
   - 결과에 실행 파일의 SHA-256, OS 빌드, RAM, CPU, WebView2 버전을 넣는다. 사용자 이름, PC 이름, 전체 경로는 넣지 않는다.
4. 워크플로를 만든다. checkout은 기존 SHA를 쓰고, 업로드는 `actions/upload-artifact` v7.0.2의 커밋 `cf430e030ddbb5b0abf93d22962f4752f3646cd9`로 고정한다. 관련 경로가 바뀐 PR과 수동 실행에서만 돈다.
5. 사용자가 푸시를 승인하면 PR을 열어 정상 실행을 얻는다. 임시 초안 PR에서 CSP를 뺀 커밋과 메모리 목표를 1MB로 바꾼 커밋을 차례로 돌린 뒤, 머지하지 않고 닫고 임시 브랜치를 지운다.
6. 실행 번호와 참고값을 `## Result`에 적고 `moai spec check`를 돌린 뒤 별도 컨텍스트에서 감사한다.

## Risks

- **러너 값은 실제 PC와 다르다.** GPU, 디스크, 메모리, OS가 다르다. 러너에서 목표 안에 들어도 8GB PC에서 통과한다는 뜻이 아니다.
- **메모리 값이 실제 부담보다 작게 보일 수 있다.** 판정값은 여러 프로세스가 공유하는 메모리를 뺀 값이다. 공유분까지 더한 값도 함께 기록한다.
- **문서로 확인하지 못한 부분이 있다.** 프로세스별 private working set을 읽는 `WorkingSetPrivate` 속성과, WebView2 명령줄에 실행 파일 이름이 들어간다는 점이다. 첫 실행에서 확인하고, 맞지 않으면 멈추고 방법을 바꾼다.
- **Tauri 빌드를 아직 해 보지 않았다.** 소스를 읽었을 때는 기존 clippy 규칙과 맞지만 첫 빌드에서 확정된다.
- **러너에서 창이 그려지지 않을 수 있다.** 30초 뒤 측정 실패로 드러난다.
- **기존 Windows 검사가 느려진다.** Tauri 의존성이 늘고 캐시가 없다. 지난 실행은 58초였다. 새 시간을 Result에 적는다.
- **공개 저장소라 GitHub에 로그인한 다른 사람도 실행 파일을 받을 수 있다.** 비밀 정보와 개인 정보를 넣지 않는다.
- **아티팩트 저장 비용은 확인하지 못했다.** 공개 저장소의 표준 러너는 무료지만 저장 공간 기준은 문서에서 찾지 못했다.
- **WebView2 런타임 자체의 통신은 막지 못한다.** 앱 코드는 네트워크를 쓰지 않지만 런타임의 업데이트 확인 등은 Microsoft가 정한다.
- **앱은 자기 데이터 폴더를 만든다.** WebView2 데이터가 `%LOCALAPPDATA%` 아래에 생긴다. 정리 대상 파일은 건드리지 않는다.

## Interview

- Q1: 측정 프로그램을 실행해 볼 수 있는 Windows PC가 있나요? → A: 지금은 없음. GitHub의 Windows 러너에서 참고값만 잰다
- Q2: Windows용 실행 파일은 어디서 만들까요? → A: GitHub에서 빌드

## Decisions

| Id | Decision | Basis | Undo |
| --- | --- | --- | --- |
| D-1 | 메모리는 앱과 WebView2 프로세스의 private working set을 더해 판정한다 | 제안한 기본값. 전체 working set을 더하면 공유 메모리가 중복 집계된다. 전체 합도 함께 기록한다 | 스크립트의 판정값을 전체 합으로 바꾼다 |
| D-2 | 시작 시간은 5회 중앙값으로 판정하고 첫 실행은 따로 기록한다 | 제안한 기본값. 첫 실행은 데이터 폴더 생성과 백신 검사로 더 느리다 | 첫 실행에도 2초 목표를 적용한다 |
| D-3 | 목표를 넘어도 GitHub 실행은 실패시키지 않고 경고만 남긴다. 측정 자체가 안 되면 실패시킨다 | 제안한 기본값. 러너는 판정용 PC가 아니고 값이 실행마다 흔들린다 | 스크립트의 종료 코드를 바꾼다 |
| D-4 | 측정은 기존 검사와 나눈 새 워크플로에서 한다 | 제안한 기본값. 측정에 몇 분이 걸려 관련 없는 PR까지 느려진다 | 기존 워크플로에 단계를 합친다 |
| D-5 | 앱 식별자는 `io.github.leejoopil.file-tidy`로 한다 | 제안한 기본값. 이미 공개된 저장소 주소를 따른다. 데이터 폴더 이름이 된다 | 설치 프로그램을 만들기 전에 다른 값으로 바꾼다 |
| D-6 | 아티팩트는 90일 보관한다 | 제안한 기본값. 8GB PC를 언제 구할지 모른다. 만료되면 다시 만들 수 있다 | `retention-days`를 줄인다 |
| D-7 | CSP 자체 점검 코드는 앱에 계속 둔다 | 제안한 기본값. 몇 줄이고 측정용 빌드를 따로 만들지 않아도 된다 | 화면 기능을 만들 때 뺀다 |
| D-8 | 스크립트는 `.moai/tools/`에 둔다 | 저장소의 CLAUDE.md 규칙 | 파일을 옮기고 워크플로 경로를 고친다 |

## Result

2026-12-26에 커밋 `ce143af5ca3a318d4a7ed1afa9f89ac9ce8f69d4`에서 확인했다. `GREEN=51917741717`, `WIN=51917741544`(PR #4), `RED_CSP=51918856730`, `RED_MISS=51918893605`(초안 PR #5)이다.

**아래 값은 GitHub 러너의 참고값이다. 8GB PC에서의 목표 달성은 확인하지 않았다.**

| 지표 | 5회 중앙값 | 5회 범위 | 목표 | 첫 실행 |
| --- | --- | --- | --- | --- |
| 유휴 메모리(private working set 합) | 58.7MB | 56.0~58.8MB | 200MB | 56.4MB |
| 공유분을 포함한 working set 합(판정에 쓰지 않음) | 293.5MB | 289.1~296.6MB | 없음 | 293.9MB |
| 시작 시간 | 0.438초 | 0.411~0.494초 | 2초 | 10.871초 |
| 유휴 CPU(코어 1개 기준) | 0.256% | 0.051~0.256% | 0.5% | 0.205% |

환경: `windows-2025`, OS 빌드 10.0.26100.34034, RAM 16GB, AMD EPYC 9V74(논리 프로세서 4개), WebView2 158.0.4370.61. 회차마다 앱 1개와 WebView2 6개를 셌다. 실행 파일은 8,360,448바이트다.

- AC-1: met — 실행 51917741717의 `result.json`에서 `window_ready`와 `csp_enforced`가 모두 true다.
- AC-2: met — CSP를 뺀 커밋 `9ffa55e1524392bfb6f32c477cb36b9b11e58783`의 실행 51918856730이 measure 단계에서 `csp-off: the inline script was not blocked by the CSP`를 남기고 실패했다.
- AC-3: met — macOS에서 앱 테스트 5개가 통과했고, `capabilities` 폴더와 IPC 명령, 플러그인 호출이 없다.
- AC-4: met — 5회 값과 중앙값이 모두 있고, 회차마다 WebView2 6개가 잡혔으며, 트리 밖의 WebView2는 0개다.
- AC-5: met — 메모리 목표를 1MB로 낮춘 커밋 `3b85cdf613ac5e904685e17b17d680a0190eb4cf`의 실행 51918893605가 `TARGET MISSED: memory median 57.023 MB, target 1 MB` 경고를 남기고 성공했다.
- AC-6: met — 아티팩트 `idle-measure`에 실행 파일, 스크립트, 결과가 있다. 압축 크기는 2,591,700바이트이고 만료일은 2027-03-26이다.
- AC-7: met — 권한, secret 참조, 제한 시간, 액션 고정을 검사하는 명령이 종료 코드 0으로 끝났다. 실행 로그의 토큰 권한도 `Contents: read`와 `Metadata: read`뿐이다.
- AC-8: met — 실행 51917741717의 로그에 `REFERENCE ONLY`가 출력됐다.
- AC-9: met — macOS에서 clippy와 테스트 26개가 통과했고, Windows의 실행 51917741544에서 clippy와 테스트 25개가 통과했다. 차이 나는 1개는 Unix 전용이다.
- AC-10: met — 기준 커밋과 비교해 바뀐 줄이 없다.

그 밖의 기록:

- **메모리는 지표에 따라 목표 안팎이 갈린다.** D-1의 기준으로는 200MB 이하지만, 공유 메모리를 중복해서 더한 상한은 200MB를 넘는다. 실제 PC의 결과도 두 값을 함께 본다.
- **첫 실행은 10.9초와 8.3초(실행 51918893605)로 느렸다.** 원인은 확인하지 않았다. 실제 PC에서도 첫 실행값을 따로 본다.
- `WorkingSetPrivate`는 모든 프로세스에서 0보다 크고 working set 이하였다. `--webview-exe-name=` 인자는 WebView2 6개 중 5개에 있었다. 인자가 없는 종류가 트리 밖에 생기면 알아채지 못할 수 있다.
- 기존 Windows 검사는 58초에서 3분 45초로 늘었다. 측정 작업은 10분 15초 걸렸다.
- 아티팩트의 스크립트는 저장소 파일과 줄바꿈(CRLF)만 다르다.
- PR #5는 머지하지 않고 닫았고 `ci-red-idle` 브랜치는 지웠다.
