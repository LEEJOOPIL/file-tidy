---
id: SPEC-20261227-pc-check-tools
title: "Windows PC 확인용 도구"
status: approved
revision: 1
created: 2026-12-27
approval: {by: user, at: 2026-12-27, basis: "승인 질문에 '응, 계획서 승인하고 진행해'라고 답함", digest: "sha256:0901d2e14510f3912dc74f4a6d2f80047accffd8266db1d54b4f54ddc9bb0c86"}
---

# Windows PC 확인용 도구

> main의 `5fd423d`를 기준으로 썼고 2026-12-27에 사용자가 승인했다.

## Intent

메모리 8GB Windows PC가 생기면 두 가지를 확인해야 한다. 파일 10만 개에서 검색과 훑기가 목표만큼 빠른지, 그리고 온라인 전용 파일을 내려받지 않고 암호화된 파일에서 경고·차단·열람 기록 없이 목록 정보와 파일 ID를 얻는지다. 지금 GitHub에서 받을 수 있는 것은 앱과 메모리 측정 스크립트뿐이고, 앱에서는 파일 ID가 꺼져 있다.

개발 도구가 없는 PC에서 돌릴 수 있는 작은 실행 파일 두 개를 만든다.

| 파일 | 하는 일 | 쓰는 폴더 |
| --- | --- | --- |
| `bench.exe` | 빈 파일 10만 개로 검색, 훑기, DB 크기를 잰다 | 스스로 만든 임시 폴더만 |
| `folder_check.exe` | 사용자가 고른 폴더의 목록만 읽어 파일 ID와 온라인 전용 파일 수를 세고 속도를 잰다 | 고른 폴더는 읽기만, DB는 임시 폴더 |

이 SPEC은 도구를 만드는 데까지다. 아직 확인하지 못한 기준은 PC에서 잰 결과로 따로 판정한다.

## Docs

**시작하기 전에**

1. 회사 PC라면 IT 담당자에게 먼저 허락받는다. 다음 네 가지를 그대로 알린다. 허락받지 못하면 돌리지 않는다.
   - 개인이 만든 서명 없는 프로그램 두 개를 실행한다. 인터넷 통신과 설치는 없다.
   - `bench.exe`는 임시 폴더에 이름이 `.hwp`, `.docx`, `.pdf` 등으로 끝나는 빈 파일 10만 개를 만들고 끝나면 지운다. 보안 프로그램이 이상 행동으로 볼 수 있다.
   - `folder_check.exe`는 고른 폴더의 파일 목록과 파일 ID만 읽고 파일은 열지 않는다.
   - 실제 폴더를 재는 동안 파일 이름과 경로가 암호화되지 않은 채 임시 폴더에 저장됐다가, 끝나면 지워진다.
2. GitHub에 로그인해 Actions의 `pc-tools` 실행 가운데 main에서 수동으로 실행해 성공한 것을 연다. 아티팩트 ZIP을 받아 압축을 모두 푼다. ZIP 안에서 바로 실행하지 않는다. 90일이 지나 사라졌으면 "Run workflow"로 다시 만든다.
3. "Windows의 PC 보호"가 나오면 회사 PC에서는 멈추고 IT 담당자에게 묻는다. 내 PC라면 이 저장소의 실행에서 받은 파일이 맞을 때만 계속할지 스스로 정한다. Windows나 보안 프로그램의 보호 기능을 끄거나 예외로 등록하지 않는다.
4. 연습용 폴더를 만든다. 없어져도 되는 파일만 넣는다.
   - 암호화 확인용: 평소 쓰는 암호화 프로그램으로 암호화한 파일 몇 개. 탐색기의 드라이브 속성에서 파일 시스템이 NTFS인 드라이브에 만든다.
   - OneDrive 확인용: 하위 폴더 하나와 파일 몇 개. 일부를 "공간 확보"로 온라인 전용으로 만든다.

경고나 차단이 나오면 더 진행하지 않고 문구를 적어 IT 담당자에게 알린다.

**A. 암호화된 파일 확인**

열람 기록을 볼 수 없으면 관리자에게 부탁한다. 기록을 확인하지 못하면 "문제없음"이 아니라 "확인하지 못함"이다.

1. 연습용 파일 하나를 평소처럼 연다. 이 열람이 기록에 남는지 먼저 확인한다. 남지 않으면 기록으로 판정할 수 없다.
2. 5분쯤 기다린 뒤 연습용 폴더를 `folder_check.exe` 위로 끌어다 놓고 `1`(파일 ID를 읽지 않음)을 고른다. 시작한 시각을 적는다.
3. 경고가 없으면 5분쯤 기다린 뒤 다시 끌어다 놓고 `2`(파일 ID도 읽음)를 고른다. 시작한 시각을 적는다.
4. 두 시각에 생긴 기록이 있는지 `folder_check.exe`라는 프로그램 이름과 시각으로 확인한다.

**B. 온라인 전용 파일 확인**

1. OneDrive 연습용 폴더를 끌어다 놓고 `1`을 고른다. 끝난 뒤 구름 표시가 그대로인지 본다.
2. A의 3번에서 문제가 없었을 때만 `2`로도 한다.
3. OneDrive 폴더 자체와, 온라인 전용 하위 폴더도 `1`로 한 번씩 한다. 무엇이 "확인하지 못한 곳"으로 나오는지 적는다.

**C. 속도 측정**

1. 다른 프로그램을 닫고 전원을 연결한다.
2. PC를 다시 켠 직후, 허락받은 실제 폴더를 끌어다 놓고 `1`을 고른다. 실제 폴더에서는 `2`를 고르지 않는다. A의 2번에서 문제가 있었다면 실제 폴더를 재지 않는다.
3. `bench.exe`를 두 번 클릭하고 안내를 읽은 뒤 Enter를 누른다. 끝날 때까지 PC를 건드리지 않는다.

창을 중간에 닫으면 목록이 든 임시 폴더가 남을 수 있다. 그때는 탐색기 주소창에 `%TEMP%`를 넣고 이름이 `file-tidy-check-`나 `file-tidy-bench-`로 시작하는 폴더를 지운다.

**결과 보내기**

실행 파일 옆에 생긴 `bench-result-1.txt`, `folder-result-1.txt` 같은 파일을 보낸다. 다시 돌리면 번호가 늘고 앞의 결과를 덮지 않는다. 결과에는 숫자와 정해진 문구만 있다. 화면 사진은 창 제목에 사용자 이름이 보일 수 있으므로 보내지 않는다. 어느 결과가 연습용, OneDrive, 실제 폴더인지는 번호로 알려 준다.

**판정하는 방법**

| 확인할 것 | 문제없음 | 그 밖의 경우 |
| --- | --- | --- |
| 암호화된 파일의 목록 읽기(`1`) | 경고·차단·기록이 없고, 파일 수가 탐색기에서 센 수와 같다 | 문제가 있으면 앱으로 암호화 폴더를 훑지 않고 사용자에게 묻는다 |
| 암호화된 파일의 파일 ID 읽기(`2`) | `1`의 조건에 더해 "파일 ID를 얻은 파일" 수가 파일 수와 같다 | 문제가 있으면 파일 ID를 계속 끈다. 수가 적거나 0이면 막혔는지 지원하지 않는 드라이브인지 알 수 없으므로 "확인하지 못함"이다 |
| 온라인 전용 파일 | 온라인 전용 파일 수가 직접 만든 수와 같고, 두 번의 목록이 같고, 구름 표시가 그대로다 | 하나라도 다르면 통과로 보지 않고 원인을 찾는다. 하위 온라인 전용 폴더는 "확인하지 못한 곳"에 나오는 것이 정상이다 |
| 속도와 DB 크기 | `bench`의 값이 모두 목표 이내이고, 파일 10만 개 이하의 실제 폴더에서도 시간이 목표를 넘지 않는다 | 넘은 항목을 평균 경로 길이와 함께 사용자에게 알린다 |

판정에 쓰는 결과는 마지막 줄이 `완료: 예`여야 한다. PC의 메모리는 같은 PC에서 잰 `result-8gb.json`의 `usable_ram_gb`로 확인한다.

## Non-goals

- PC에서의 판정, 앱에서 파일 ID를 켜는 일
- 설치 프로그램, 코드 서명, 공개 배포(Release)
- 앱, 핵심 크레이트의 `src`, DB 구조의 변경
- 폴더 선택 창, 그래프, JSON 결과, 결과 자동 전송
- PC를 다시 켠 뒤 이미 있는 DB에서 처음 검색하는 시간. 도구는 DB를 매번 새로 만들므로 앱에서 따로 확인한다.
- 보안 프로그램의 기록을 자동으로 읽거나 보안 프로그램을 알아내는 일

## Requirements

- REQ-1: When 사용자가 `bench.exe`를 두 번 클릭하고 Enter를 누르면, 속도 측정 도구 shall 스스로 만든 임시 폴더의 빈 파일 10만 개로 검색 p95, 첫 색인, 다시 훑기, DB 크기를 재고 목표와 비교한다.
- REQ-2: When 사용자가 폴더를 `folder_check.exe` 위로 끌어다 놓고 파일 ID를 읽을지 고르면, 폴더 확인 도구 shall 앱과 같은 핵심 함수로 두 번 훑어 파일 수, 온라인 전용 파일 수, 파일 ID를 얻은 파일 수, 확인하지 못한 곳의 수, 두 목록이 같은지, 걸린 시간, DB 크기를 보여 준다.
- REQ-3 (REQ-2): 폴더 확인 도구 shall 고른 폴더 안의 파일을 열거나 만들거나 바꾸지 않고, 온라인 전용 폴더에 들어가지 않으며, 사용자가 `1`을 고르면 파일 ID를 얻는 호출을 하지 않는다.
- REQ-4 (REQ-1, REQ-2): IF Enter나 `1`, `2`의 입력이 없거나, 받은 것이 폴더 하나가 아니거나, 고른 폴더 안에 임시 폴더나 실행 파일이 있으면, THEN 두 도구 shall 측정하지 않고 이유를 알린 뒤 종료 코드 1로 끝난다.
- REQ-5: 두 도구 shall 화면과 결과 파일에 숫자, 만든 커밋, 정해진 문구만 쓰고 파일 이름, 폴더 이름, 경로, 사용자 이름, PC 이름, 파일 ID와 드라이브 번호의 값은 쓰지 않는다.
- REQ-6 (REQ-1, REQ-2, REQ-7, REQ-8): IF 측정, 결과 저장, 임시 폴더 정리 가운데 하나라도 실패하면, THEN 두 도구 shall 오류의 종류와 번호만 알리고 `완료: 예`를 쓰지 않은 채 종료 코드 1로 끝난다.
- REQ-7: When 측정을 시작하면, 두 도구 shall 실행 파일 옆에 새 번호의 결과 파일을 만들어 화면과 같은 측정 결과를 남기고, 끝까지 성공했을 때만 `완료: 예`를 마지막 줄에 쓴다.
- REQ-8: When 측정이 끝나거나 오류로 멈추면, 두 도구 shall 임시 폴더를 지운다.
- REQ-9: When 관련 파일이 바뀐 PR이 올라오거나 사용자가 수동으로 실행하면, 도구 워크플로 shall `windows-2025`에서 Visual C++ 런타임이 없어도 실행되는 두 파일을 만들어 실행해 보고, 모두 통과한 두 파일만 90일 보관 아티팩트로 올린다.
- REQ-10 (REQ-9): IF 빌드나 확인이 하나라도 실패하면, THEN 도구 워크플로 shall 아티팩트를 올리지 않고 실행을 실패로 끝낸다.
- REQ-11: 도구 워크플로 shall `contents: read` 권한만 갖고, secret을 참조하지 않으며, 외부 액션을 커밋 SHA로 고정한다.
- REQ-12: 도구의 코드 shall 기존 `windows` 검사의 clippy와 테스트에 포함된다.

## Acceptance

`$GREEN`은 정상 `pc-tools` 실행, `$WIN`은 같은 커밋의 `windows` 실행, `$RED`는 정적 링크를 뺀 실행의 번호다. 워크플로는 확인마다 `CHECK <이름>: ok`를 출력한다. GitHub 로그에는 스크립트 원문도 나오므로, 이 문구가 원문에 그대로 나타나지 않게 이름을 변수로 넣어 출력한다. 실행 뒤 실제 값을 Result에 적는다.

- AC-1 (REQ-1, REQ-7): 받은 것과 같은 `bench.exe`가 러너에서 끝까지 돌고, 결과 파일에 네 가지 측정값과 `완료: 예`가 있다 · verify: `gh run view "$GREEN" --log | grep -F 'CHECK bench: ok'`
- AC-2 (REQ-2, REQ-3, REQ-7): 같은 연습용 폴더에서 `1`은 파일 ID를 얻은 파일이 0개이고 `2`는 모든 파일이며, OFFLINE 속성을 켠 파일 1개를 온라인 전용으로 센다 · verify: `gh run view "$GREEN" --log | grep -F 'CHECK folder-off: ok' && gh run view "$GREEN" --log | grep -F 'CHECK folder-on: ok'`
- AC-3 (REQ-3): 훑기 전후로 연습용 폴더의 이름, 크기, 수정 시각, 속성, 내용이 같고, 폴더 확인 코드에 파일을 직접 다루는 호출이 없다 · verify: `gh run view "$GREEN" --log | grep -F 'CHECK folder-unchanged: ok' && ! sed '/^#\[cfg(test)\]/,$d' crates/core/examples/folder_check.rs | grep -nE '\bfs::|\bFile\b|OpenOptions|disallowed'`
- AC-4 (REQ-3): 온라인 전용 폴더에 들어가지 않는 규칙과, 내용을 읽을 권한이 없는 파일에서도 파일 ID를 얻는 기존 테스트가 Windows에서 통과한다 · verify: `L=$(gh run view "$WIN" --log); for t in online_only_bits gives_id_of_a_file_that_cannot_be_read leaves_files_unchanged; do echo "$L" | grep -E "$t \.\.\. ok" || exit 1; done`
- AC-5 (REQ-4): 파일, 없는 폴더, 임시 폴더나 실행 파일이 안에 있는 폴더, 빈 입력, 다른 글자를 모두 거부한다 · verify: `cargo test -p file-tidy-core --locked --example folder_check && gh run view "$GREEN" --log | grep -F 'CHECK refuses: ok'`
- AC-6 (REQ-5, REQ-6): 정상일 때와 오류일 때 모두 화면과 결과 파일에 연습용 파일과 폴더의 이름, 사용자 이름, PC 이름, 역슬래시가 없다 · verify: `cargo test -p file-tidy-core --locked --example folder_check no_names && gh run view "$GREEN" --log | grep -F 'CHECK no-names: ok'`
- AC-7 (REQ-6, REQ-8): 성공한 뒤와 오류가 난 뒤에 임시 폴더가 남지 않고, 지우지 못하면 실패로 끝난다 · verify: `cargo test -p file-tidy-core --locked --example folder_check cleanup && gh run view "$GREEN" --log | grep -F 'CHECK no-leftovers: ok'`
- AC-8 (REQ-9, REQ-10): 두 실행 파일이 `VCRUNTIME140`을 찾지 않으며, 정적 링크를 빼면 실행이 실패하고 아티팩트가 없다 · verify: `gh run view "$GREEN" --log | grep -F 'CHECK static-runtime: ok' && test "$(gh run view "$RED" --json conclusion --jq .conclusion)" = failure && gh run view "$RED" --log-failed | grep -F 'CHECK FAILED static-runtime' && test "$(gh api "repos/{owner}/{repo}/actions/runs/$RED/artifacts" --jq .total_count)" = 0`
- AC-9 (REQ-9): 아티팩트에 두 실행 파일만 있고 90일 보관한다 · verify: `D=$(mktemp -d) && gh run download "$GREEN" -n pc-tools -D "$D" && test "$(ls "$D" | tr '\n' ' ')" = 'bench.exe folder_check.exe ' && grep -q 'retention-days: 90' .github/workflows/pc-tools.yml`
- AC-10 (REQ-11): 권한은 `contents: read`뿐이고 secret 참조가 없으며 액션이 커밋 SHA로 고정되어 있다 · verify: `ruby -ryaml -e 'w=YAML.load_file(".github/workflows/pc-tools.yml"); j=w["jobs"].values; u=j.flat_map{|x| x["steps"]}.map{|s| s["uses"]}.compact; exit(w["permissions"]=={"contents"=>"read"} && j.none?{|x| x.key?("permissions")} && j.all?{|x| x["timeout-minutes"]==30} && u.all?{|a| a =~ /@[0-9a-f]{40}\z/})' && ! grep -nE 'secrets|pull_request_target' .github/workflows/pc-tools.yml`
- AC-11 (REQ-12): macOS와 Windows에서 clippy와 전체 테스트가 통과하고, Windows 실행에서 도구의 테스트가 돈다 · verify: `cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked && gh run view "$WIN" --json conclusion --jq .conclusion | grep -qx success && gh run view "$WIN" --log | grep -E 'no_names.* \.\.\. ok'`
- AC-12 (REQ-3, REQ-12): 핵심 코드, 앱, 금지 목록, 잠금 파일, 기존 워크플로는 그대로다 · verify: `git diff --exit-code "$(git merge-base origin/main HEAD)" HEAD -- crates/core/src crates/app clippy.toml rust-toolchain.toml Cargo.toml Cargo.lock .github/workflows/windows.yml .github/workflows/measure-idle.yml`

두 번 클릭, 끌어다 놓기, 실제 온라인 전용 파일, 실제 암호화 프로그램은 러너에서 확인할 수 없다. PC에서 Docs의 순서로 처음 확인한다.

## Scope

- write: `crates/core/examples/bench.rs`
- write: `crates/core/examples/folder_check.rs`
- write: `crates/core/examples/shared/mod.rs`
- write: `crates/core/Cargo.toml`
- write: `.github/workflows/pc-tools.yml`
- write: `.moai/specs/SPEC-20261227-pc-check-tools/spec.md`
- read-only: `REVIEW.md`
- forbidden: `crates/core/src/**`
- forbidden: `crates/core/tests/**`
- forbidden: `crates/app/**`
- forbidden: `Cargo.toml`
- forbidden: `Cargo.lock`
- forbidden: `clippy.toml`
- forbidden: `rust-toolchain.toml`
- forbidden: `.github/workflows/windows.yml`
- forbidden: `.github/workflows/measure-idle.yml`

진행 중인 화면 작업, 여러 날치 백업, 설치 프로그램이 쓰는 파일과 겹치지 않는다. 실패를 보여 주는 임시 브랜치에서만 `pc-tools.yml`을 일부러 바꾸며, 그 브랜치는 머지하지 않는다.

## Plan

PR 하나로 한다. 도구와 워크플로는 서로가 있어야 확인되고 크기도 작다. 커밋은 아래 1~3, 4로 나눈다.

1. **공통 부분 `shared/mod.rs`와 결과 형식.** `crates/core/Cargo.toml`에 `[[example]]` `name = "folder_check"`, `test = true`를 넣는다. 이 설정이 있어야 `cargo test --workspace`가 예제 안의 테스트를 실행한다. 테스트를 먼저 쓰고 실패를 확인한다.
   - 오류 타입은 종류와 번호만 담는다. `io::Error`는 `ErrorKind`와 OS 번호, SQLite 오류는 결과 코드, 핵심 크레이트의 오류는 정해진 문구로 바꾼다. 원래 문구를 버려야 한다. `tempfile`과 `rusqlite`의 오류 문구에는 경로가 들어 있고 `Error::Overlaps`도 경로를 담는다.
   - 결과 파일은 `current_exe()`의 폴더에 `create_new`로 만든다. 이미 있으면 번호를 올린다. 측정하기 전에 만들어, 쓸 수 없는 폴더면 바로 멈춘다. 한 줄을 화면과 파일에 함께 쓴다. `clippy`의 금지를 푸는 `#[expect]`는 이 함수 하나에만 이유와 함께 붙인다.
   - 만든 커밋은 빌드할 때의 `GITHUB_SHA`에서 가져온다. 없으면 "알 수 없음"이다.
   - 끝나면 Enter를 기다린다. 입력이 끊겨 있으면 바로 끝난다.
2. **`bench.rs`.** 인자를 받지 않는 규칙과 측정 방법은 그대로 둔다. 시작 안내와 Enter 확인, 결과 파일, 이름 없는 오류, 임시 폴더 이름 `file-tidy-bench-`, 종류별 첫 검색 시간을 더한다. 지금은 확인하지 못한 곳의 경로를 출력하므로 개수로 바꾼다. 입력이 끊겨 있으면 시작하지 않는다. `FileIds::On`은 그대로 두고 결과에 적는다. 앱보다 일을 더 하므로 시간이 유리하게 나오지 않는다.
3. **`folder_check.rs`.** 순서는 다음과 같다.
   - 인자가 하나가 아니면 사용법을 알리고 끝난다. `platform::online_only`가 `Ok`면 파일이므로 거부한다. 파일을 여는 `fs::metadata`가 불리기 전에 거르려는 것이다.
   - 임시 폴더와 실행 파일의 폴더가 고른 폴더 안에 있는지 실제 경로로 비교한다(`roots::is_within`). 실제 경로를 구하지 못하면 받은 경로로 비교한다. 결과 파일은 이 확인을 통과한 뒤에 만든다.
   - `1` 또는 `2`를 받는다. `2`는 연습용 폴더에서만 고르라고 알린다. 창을 중간에 닫지 말라는 안내도 보인다.
   - `file-tidy-check-` 임시 폴더에 `db::open`, `roots::add`, `walk::walk`, `scan::apply`를 차례로 부른다. 앱이 부르는 `scan::rescan`과 같은 함수, 같은 순서다. `rescan`은 온라인 전용 여부를 돌려주지 않으므로 나눠 부른다. 같은 방법으로 한 번 더 훑고 두 목록을 정렬해 비교한다.
   - 빈 검색어, `서`, `보고서`, `없는단어zz`를 100번씩 검색해 첫 시간과 p95를 적는다. 시간 재는 코드는 `bench`와 함께 쓴다.
   - 닫은 DB의 크기, 평균 경로 길이, 파일 10만 개로 환산한 크기를 적는다. 파일이 0개면 평균과 환산값을 적지 않는다.
   - 본 작업이 어떻게 끝나든 DB 연결을 모두 닫고 임시 폴더를 지운 다음 결과를 정한다.
   - 단위 테스트는 임시 폴더에서 `1`과 `2`의 개수, 파일이 그대로인지, 거부, 이름이 나오지 않는지, 정리를 확인한다.
4. **`pc-tools.yml`.** `crates/core/examples/**`, `crates/core/Cargo.toml`, 이 워크플로가 바뀐 PR과 수동 실행에서만 돈다. 수동 실행은 파일이 main에 있어야 되므로 PR에서도 돌려 머지 전에 확인한다. 제한 시간은 30분이다. 단계는 다음과 같다.
   - `measure-idle.yml`과 같은 SHA의 checkout과 Rust 설치
   - `RUSTFLAGS: -C target-feature=+crt-static`으로 `cargo build -p file-tidy-core --release --locked --examples`
   - 올릴 두 파일을 한 폴더에 모으고, 확인은 다른 폴더에 복사한 사본으로 한다. 러너의 결과가 아티팩트에 섞이지 않는다.
   - pwsh로 AC의 `CHECK`를 차례로 확인한다. 하나라도 다르면 `CHECK FAILED <이름>`을 내고 실패로 끝난다. 출력은 UTF-8로 읽는다.
   - 앞 단계가 모두 성공했을 때만 `measure-idle.yml`과 같은 SHA의 `actions/upload-artifact`로 올린다. 러너의 속도는 요약에 `REFERENCE ONLY`와 함께 적는다.
5. 사용자가 푸시를 승인하면 PR을 연다. 임시 초안 PR `ci-red-pc-tools`에서 `RUSTFLAGS`를 뺀 실행 하나를 얻고, 머지하지 않고 닫은 뒤 브랜치를 지운다.
6. 번호와 결과를 `## Result`에 적고 `moai spec check`와 별도 컨텍스트의 리뷰를 거친다. 머지한 뒤 main에서 수동으로 실행한 묶음을 사용자에게 안내하고, PC 확인 목록의 2, 4, 5번을 Docs에 맞춘다.

**되돌리는 방법.** PR을 되돌리면 `bench`는 예전처럼 개발 PC에서 돌고 앱에는 영향이 없다. 잘못 만든 아티팩트는 사용자의 확인을 받아 지운다. PC에서는 압축을 푼 폴더를 지우면 된다.

## Risks

- **`bench.exe`가 랜섬웨어처럼 보일 수 있다.** 문서 확장자의 파일 10만 개를 짧은 시간에 만들고 지운다. 암호화 프로그램이 새 문서를 자동으로 암호화하면 측정값도 달라진다. 회사 PC에서는 허락받은 뒤에만 돌리고, 가능하면 개인 8GB PC에서 잰다.
- **측정 중에 창을 닫거나 PC가 꺼지면 임시 폴더가 남는다.** `folder_check`의 임시 DB에는 실제 파일 이름과 경로가 암호화되지 않은 채 있다. 화면과 Docs에서 알리고 폴더 이름의 앞부분을 고정한다. 다른 폴더를 자동으로 찾아 지우는 기능은 넣지 않는다.
- **프로그램 이름에 따라 암호화 프로그램의 반응이 다를 수 있다.** 핵심 함수와 호출은 앱과 같지만 실행 파일은 `folder_check.exe`다. 앱에서 파일 ID를 켠 뒤 연습용 폴더로 한 번 더 확인해야 한다.
- **파일 ID를 못 얻은 이유는 알 수 없다.** 핵심 함수가 이유를 돌려주지 않는다. 드라이브가 NTFS인지 사람이 확인하고, 0개면 통과로 보지 않는다.
- **`1`도 폴더 목록은 읽는다.** 그것만으로 기록을 남기는 보안 프로그램이라면 `1`에서 드러난다.
- **온라인 전용 폴더는 실제로 확인해 보지 못했다.** 속성 값으로 판단하는 단위 테스트만 있다. OneDrive가 다른 속성을 쓰면 PC에서 처음 드러난다. 두 번의 목록이 같다는 것만으로는 나중에 시작된 내려받기를 알 수 없어 구름 표시를 함께 본다.
- **DB 크기는 목표를 넘을 수 있다.** 이 Mac에서 평균 경로 122자일 때 77.8MB, 143자일 때 104.5MB였다. PC의 임시 폴더 경로 길이에 따라 결과가 갈린다.
- **실제 폴더에는 태그와 메모가 없어 `bench`보다 검색 조건이 가볍다.** 그래서 두 결과를 함께 본다.
- **서명이 없어 SmartScreen이나 회사 정책이 막을 수 있다.** 막히면 그 PC에서는 확인하지 못한다. 피해 가는 방법은 안내하지 않는다.
- **정적 링크는 아직 빌드해 보지 않았다.** SQLite를 컴파일하는 `cc`가 `crt-static`을 보고 `/MT`를 쓰는 것은 소스에서 확인했다. AC-8에서 확정한다.
- **공개 저장소라 GitHub에 로그인한 다른 사람도 두 파일을 받을 수 있다.** 비밀이나 개인 정보를 넣지 않는다.
- **러너의 백신 검사로 파일 10만 개를 만드는 데 오래 걸릴 수 있다.** 실제 시간을 Result에 적고, 30분에 가까우면 PR에서 도는 범위를 다시 정한다.

## Interview

- Q1: 이 SPEC(개정 1)을 승인할까요? → A: 승인하고 진행
- Q2: 공개 저장소에 브랜치를 푸시해 PR을 열고, 일부러 실패시키는 임시 초안 PR을 열었다가 머지하지 않고 닫아도 될까요? → A: 허용. 실제 PR은 독립 리뷰와 Windows 검사를 통과하면 main에 머지한다
- Q3: 확인할 8GB PC가 회사 PC인가요, 개인 PC인가요? → A: PC가 생긴 뒤에 정함
- Q4: 실제 업무 폴더의 목록도 읽어 속도를 잴까요? → A: PC가 생긴 뒤에 정함
- Q5: 암호화 프로그램의 열람 기록을 직접 보거나 관리자에게 부탁할 수 있나요? → A: PC가 생긴 뒤에 정함

## Decisions

모두 승인 전 제안이다.

| Id | Decision | Basis | Undo |
| --- | --- | --- | --- |
| D-1 | 실행 파일을 두 개로 나눈다 | `bench`는 사용자 폴더를 훑지 않도록 인자를 받지 않는다. 이 안전장치를 그대로 둔다 | 한 프로그램으로 합친다 |
| D-2 | PowerShell 스크립트 없이 두 번 클릭하거나 폴더를 끌어다 놓아 쓴다 | 개발자가 아닌 사용자가 명령을 입력하지 않아도 된다. 스크립트 실행을 막는 회사 정책의 영향도 받지 않는다 | 스크립트를 더한다 |
| D-3 | 실제 폴더 속도도 `folder_check`로 잰다 | 폴더를 읽고 임시 DB에 넣는 일이 파일 ID 확인과 같아 세 번째 도구가 필요 없다 | 시간 측정을 뺀다 |
| D-4 | 이름을 가리는 대신 처음부터 출력하지 않는다 | 가리는 규칙은 빠뜨릴 수 있다. 오류를 받는 순간 문구를 버리면 나올 값이 없다 | 항목을 더할 때마다 AC-6을 다시 확인한다 |
| D-5 | `measure-idle`과 나눈 새 워크플로로 만든다 | 앱과 관련 없는 변경에서 몇 분짜리 측정을 돌리지 않는다 | 워크플로를 합친다 |
| D-6 | PR 실행은 도구 파일이 바뀔 때만 한다 | 핵심 코드가 바뀔 때의 컴파일과 테스트는 기존 `windows` 검사가 한다 | `paths`에 `crates/core/src/**`를 더한다 |
| D-7 | Visual C++ 런타임을 정적으로 링크한다 | Windows용 Rust는 기본으로 동적 링크하므로 개발 도구가 없는 PC에서 DLL이 없다는 오류가 날 수 있다. Rust 문서의 `crt-static`을 쓴다 | `RUSTFLAGS`를 뺀다 |
| D-8 | 속도의 판정은 `bench` 값으로 하고 실제 폴더는 반례를 찾는 데 쓴다 | 파일 수와 태그 조건이 일정하다. 실제 폴더는 파일 수가 달라 목표와 바로 비교할 수 없다 | 판정표를 고친다 |

## Result

2026-12-27에 커밋 `14289779f4ea1825c0cd0f3313c1699bbaadfb8a`에서 확인했다. `GREEN=52054185356`, `WIN=52054185352`(PR #18), `RED=52054611433`(초안 PR #19, 커밋 `ae837ce653c192cd95f33056dbc38fd4e371c3cb`)이다. 이 SPEC만 바꾼 뒤 커밋은 코드가 같다.

**아래 값은 GitHub 러너의 참고값이다. 8GB PC에서의 목표 달성은 확인하지 않았다.**

| 지표 | 러너의 값 | 목표 | |
| --- | --- | --- | --- |
| 검색 p95(가장 느린 종류: 흔한 단어) | 175.55ms | 100ms | 초과 |
| 첫 색인 | 4.36초 | 60초 | 이내 |
| 변경 없는 다시 훑기(3번 중 최대) | 1.37초 | 20초 | 이내 |
| DB 크기(평균 경로 134.0자, 파일 ID 포함) | 121.96MB | 100MB | 초과 |

- AC-1: met — `CHECK bench: ok`.
- AC-2: met — `CHECK folder-off: ok`, `CHECK folder-on: ok`. 파일 ID를 얻은 파일은 `1`에서 0개, `2`에서 3개이고 온라인 전용은 1개다.
- AC-3: met — `CHECK folder-unchanged: ok`, 폴더 확인 코드에서 찾은 줄 0개.
- AC-4: met — 실행 52054185352에서 세 테스트가 모두 통과했다.
- AC-5: met — 로컬 테스트와 `CHECK refuses: ok`.
- AC-6: met — 로컬 테스트와 `CHECK no-names: ok`.
- AC-7: met — 로컬 테스트와 `CHECK no-leftovers: ok`.
- AC-8: met — `CHECK static-runtime: ok`. 정적 링크를 뺀 실행 52054611433은 `CHECK FAILED static-runtime`으로 실패했고 아티팩트가 0개다.
- AC-9: met — 아티팩트에 두 실행 파일만 있고 만료일은 2027-03-27이다.
- AC-10: met — 권한, secret 참조, 제한 시간, 액션 고정을 검사하는 명령이 통과했다.
- AC-11: met — macOS에서 clippy와 테스트 281개가 통과했고, Windows의 실행 52054185352도 성공했다.
- AC-12: met — 기준 커밋과 비교해 바뀐 줄이 없다.

두 번 클릭, 끌어다 놓기, 실제 OneDrive와 암호화 프로그램은 Windows PC가 있어야 확인할 수 있어 아직 돌리지 않았다.

그 밖의 기록:

- **`bench`의 DB 크기는 파일 ID를 끈 앱보다 크게 나온다.** `bench`는 파일 ID도 저장한다. PC에서 목표를 넘으면 `folder_check`의 `1`로 잰 크기와 함께 본다.
- 앞 커밋 `9f639c3424ac8863ca773f88988b17d53fa355b2`에서는 폴더가 그대로인지 보는 확인이 실패했다. Windows가 폴더 목록에 든 수정 시각을 늦게 갱신해서라고 보고, 파일과 폴더에서 직접 읽게 바꾸자 통과했다. 도구의 코드는 그대로다. 앞 실행은 전후 값을 남기지 않아 어느 값이 달랐는지는 보지 못했다.
- 이 확인은 고른 폴더 자체의 수정 시각과, 파일을 읽기만 한 것은 잡지 못한다. 그런 호출이 없는지는 clippy의 금지 목록과 AC-3의 검색으로 본다.
- 자기 PC의 폴더를 `\\PC이름\공유이름` 같은 네트워크 경로로 고르면, 그 안에 도구가 있어도 알아보지 못해 결과 파일이 고른 폴더에 생길 수 있다. 연습용 폴더와 도구는 서로 다른 폴더에 두고 드라이브 문자로 된 경로를 쓴다. 코드로만 확인했다.
- PR에서 만든 파일의 "만든 커밋"은 GitHub가 만든 임시 머지 커밋이다. main에서 수동으로 실행한 묶음을 쓰면 main의 커밋이 나온다.
- 임시 폴더를 만들거나 지우다 실패하면 오류 번호 없이 종류만 나오고 `완료: 예`는 나오지 않는다. 프로그램이 패닉으로 끝나면 종료 코드는 1이 아니라 101이다. 측정, 저장, 정리를 모두 마친 뒤 화면 출력만 끊겨 패닉하면 결과 파일에는 `완료: 예`가 남는다.
- 도구 작업은 3분 32초 걸렸다. PR #19는 머지하지 않고 닫았고 `ci-red-pc-tools` 브랜치는 지웠다.
