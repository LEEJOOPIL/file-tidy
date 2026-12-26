---
id: SPEC-20261226-windows-ci
title: "GitHub Windows 자동 테스트"
status: approved
revision: 1
created: 2026-12-26
approval: {by: user, at: 2026-12-26, basis: "선택창에서 '승인'을 선택", digest: "sha256:d8dadeb627e72af018c7196840a124ed878a03a1d8ef196f6ca80a3108cc257f"}
---

# GitHub Windows 자동 테스트

## Intent

이 프로그램은 Windows에서 쓸 예정인데, 지금까지의 테스트는 macOS에서만 돌렸다. PR마다 GitHub의 Windows 컴퓨터에서 clippy와 테스트를 자동으로 돌려, Windows에서만 생기는 문제를 머지 전에 찾는다.

사용자 파일은 암호화되어 있어 내용을 읽거나 고치면 안 된다. 이 규칙은 `clippy.toml`이 막고 있지만 규칙이 실제로 작동하는지 확인하는 자동 테스트가 없다. 금지 항목이 하나라도 작동하지 않으면 검사가 실패하도록 함께 만든다.

## Docs

none: 프로그램 사용자에게 보이는 변화가 없다. 개발자는 PR 화면에서 `windows` 검사 결과를 본다.

## Non-goals

- 포맷 검사, macOS·Linux 작업, 빌드 캐시, 아티팩트, 설치 프로그램 빌드
- main에 푸시할 때의 실행과 중복 실행 취소
- 검사를 통과해야만 머지되게 하는 저장소 보호 설정
- Windows 전용 함수, 링크 생성, `create_dir`, `std::process::Command`를 금지 목록에 추가하는 일. Windows 파일 ID와 특수 파일을 다루는 후속 작업에서 정한다.
- 코드에 `#[allow]`를 직접 써서 lint를 끄는 우회를 막는 일

## Requirements

- REQ-1: When PR이 열리거나 PR에 새 커밋이 올라오면, Windows workflow shall GitHub 호스팅 Windows 러너에서 clippy와 전체 테스트를 실행한다.
- REQ-2 (REQ-1): IF clippy나 테스트가 0이 아닌 코드로 끝나면, THEN Windows workflow shall 그 실행을 실패로 끝낸다.
- REQ-3: Windows workflow shall `GITHUB_TOKEN` 권한을 `contents: read`로만 선언한다.
- REQ-4: Windows workflow shall 저장소·환경·조직에 저장된 secret을 참조하지 않는다.
- REQ-5: Windows workflow shall `rust-toolchain.toml`에 고정한 Rust 버전으로 검사한다.
- REQ-6: When `cargo clippy --workspace --all-targets -- -D warnings`를 실행하면, 금지 호출 프로브 shall 이 SPEC의 기준 커밋에 있는 `clippy.toml`의 모든 금지 항목이 항목별로 걸리는지 확인한다.
- REQ-7 (REQ-6): IF 프로브의 호출 가운데 하나라도 lint에 걸리지 않으면, THEN clippy 검사 shall `unfulfilled_lint_expectations` 오류로 실패한다.
- REQ-8 (REQ-1): IF 허용 표시 없이 `clippy.toml`의 금지 호출이 코드에 들어가면, THEN clippy 검사 shall lint 이름과 호출 경로를 표시하고 실패한다.
- REQ-9: Windows workflow shall 작업 제한 시간을 30분으로 둔다.

## Acceptance

명령의 `$PR`은 PR 번호, `$GREEN`은 정상 실행, `$RED_TEST`는 테스트를 깨뜨린 실행, `$RED_LINT`는 금지 호출을 넣은 실행의 번호다. 실행 뒤 실제 값을 Result에 적는다.

- AC-1 (REQ-1, REQ-5): PR에서 시작된 Windows 실행이 성공하고, 고정한 Rust 버전을 쓴다 · verify: `gh pr checks "$PR" && gh run view "$GREEN" --json event,conclusion --jq '.event+"="+.conclusion' | grep -qx 'pull_request=success' && gh run view "$GREEN" --log | grep -F "rustc $(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)"`
- AC-2 (REQ-2): 일부러 깨뜨린 테스트에서 clippy 단계는 통과하고 test 단계가 실패하며, 실행 전체가 실패로 끝난다 · verify: `gh run view "$RED_TEST" --json conclusion,jobs --jq '.conclusion+" "+([.jobs[0].steps[] | select(.name=="clippy" or .name=="test") | .name+"="+.conclusion] | join(" "))' | grep -qx 'failure clippy=success test=failure' && gh run view "$RED_TEST" --log-failed | grep -F 'test result: FAILED'`
- AC-3 (REQ-3, REQ-4, REQ-9): workflow 파일의 권한은 `contents: read`뿐이고 secret 참조가 없으며 제한 시간은 30분이다 · verify: `ruby -ryaml -e 'w=YAML.load_file(".github/workflows/windows.yml"); j=w["jobs"].values; exit(w["permissions"]=={"contents"=>"read"} && j.none?{|x| x.key?("permissions")} && j.all?{|x| x["timeout-minutes"]==30})' && ! grep -nE 'secrets|pull_request_target' .github/workflows/windows.yml`
- AC-4 (REQ-3): 실제 실행에 주어진 토큰에도 쓰기 권한이 없다 · verify: `P=$(gh run view "$GREEN" --log | sed -n '/GITHUB_TOKEN Permissions/,/endgroup/p'); echo "$P" | grep -q 'Contents: read' && ! echo "$P" | grep -q ': write'`
- AC-5 (REQ-6, REQ-7): 모든 금지 항목을 담은 프로브가 macOS와 Windows의 clippy를 통과하고, 프로브의 호출 하나를 금지되지 않은 호출로 바꾸면 `unfulfilled` 오류로 실패한다 · verify: `cargo clippy --workspace --all-targets --locked -- -D warnings && gh run view "$GREEN" --json jobs --jq '.jobs[0].steps[] | select(.name=="clippy") | .conclusion' | grep -qx success`
- AC-6 (REQ-8): 금지 호출을 넣은 커밋은 Windows의 clippy 단계에서 해당 lint 이름과 호출 경로를 표시하며 실패한다 · verify: `L=$(gh run view "$RED_LINT" --log-failed); echo "$L" | grep -E 'disallowed method .std::fs::read.' && echo "$L" | grep -E 'clippy::disallowed.methods'`

## Scope

- write: `.github/workflows/windows.yml`
- write: `crates/core/tests/forbidden_calls.rs`
- write: `.moai/specs/SPEC-20261226-windows-ci/spec.md`
- read-only: `rust-toolchain.toml`
- forbidden: `clippy.toml`
- forbidden: `crates/core/src/**`

실패를 보여 주는 임시 브랜치에서만 `crates/core/src/text.rs`와 `crates/core/tests/text.rs`를 바꾸며, 그 브랜치는 머지하지 않는다.

## Plan

1. 프로브 `crates/core/tests/forbidden_calls.rs`를 먼저 만든다. 금지 호출마다 `#[expect(clippy::disallowed_methods)]`를 붙이고, 함수는 실행하지 않는다. `File`과 `OpenOptions` 타입은 각각 따로 확인한다. 호출 하나를 `symlink_metadata`로 잠시 바꿔 실패를 확인하고 되돌린 뒤, clippy와 전체 테스트가 통과하는지 본다.
2. `.github/workflows/windows.yml`을 만든다. `actions/checkout`은 v7.0.1의 커밋 `3d3c42e5aac5ba805825da76410c181273ba90b1`로 고정하고 `persist-credentials: false`를 준다. 단계는 checkout, Rust 설치, `rustc --version`, clippy, test 순서이며 한 단계에 명령 하나만 둔다.
3. 사용자가 토큰에 `workflow` 권한을 추가하고 푸시를 승인하면, 브랜치를 푸시하고 main으로 PR을 연다. 기존 테스트가 Windows에서 실패하면 멈추고 보고한다. 제품 코드 수정은 이 SPEC의 범위 밖이다.
4. 임시 브랜치 `ci-red-windows`로 초안 PR을 연다. 첫 커밋은 테스트의 기댓값 하나를 틀리게 바꾸고, 둘째 커밋은 그것을 되돌린 뒤 `std::fs::read` 호출을 넣는다. 두 실행의 번호를 기록하고, PR을 머지하지 않고 닫은 다음 임시 브랜치를 지운다.
5. 실행 번호와 결과를 `## Result`에 적고 `moai spec check`를 돌린 뒤 별도 컨텍스트에서 감사한다.

## Risks

- **기존 테스트가 Windows에서 실패할 수 있다.** 코드를 읽었을 때는 통과할 것으로 보이지만 실행해 보지는 않았다. DB와 `-wal` 파일을 연 채로 읽는 테스트를 먼저 살핀다.
- **`#[allow]`를 쓰면 lint를 우회할 수 있다.** 제품 코드에는 `forbid`를 거는 방법이 있으며 후속 작업으로 남긴다.
- **`clippy.toml`에 새 항목을 넣고 프로브에 빠뜨리면 알아채지 못한다.** 기존 항목이 지워지거나 이름이 틀리면 알아챈다.
- **검사가 실패해도 머지는 막히지 않는다.** main에 보호 설정이 없다. 이 기간을 관찰 기간으로 삼아 잘못된 실패가 있는지 Result에 적고, 필수 검사로 바꿀지는 따로 정한다.
- **임시 PR과 로그는 누구나 볼 수 있고, PR 기록은 닫은 뒤에도 남는다.** 의미 없는 예제 변경만 올린다.
- **checkout은 GitHub가 자동으로 주는 읽기 전용 토큰을 쓴다.** 저장된 secret은 아니다.
- **로그 문구를 찾는 명령은 첫 실행에서 맞춰야 할 수 있다.** 확인할 결과는 바꾸지 않고 명령만 고친다.

## Interview

- Q1: 이 SPEC(개정 1)을 승인할까요? → A: 승인
- Q2: 구현이 끝나면 공개 저장소에 브랜치를 푸시하고, 실제 PR과 일부러 깨뜨린 임시 초안 PR을 열어도 될까요? → A: 둘 다 허용. 실제 PR의 머지는 따로 묻는다.

## Decisions

| Id | Decision | Basis | Undo |
| --- | --- | --- | --- |
| D-1 | Windows 전용 금지 항목은 이번에 추가하지 않는다 | 제안한 기본값. `seek_read`와 `seek_write`를 쓰려면 먼저 파일을 열어야 하는데 여는 함수는 이미 막혀 있다. 링크 함수는 지금도 막히지 않으며 후속 작업에서 다룬다 | 항목마다 `allow-invalid = true`와 Windows용 프로브를 함께 추가한다 |
| D-2 | 러너는 `windows-2025`로 고정한다 | 제안한 기본값. 지금은 `windows-latest`와 같은 이미지이고, 이미지가 예고 없이 바뀌는 일을 피한다 | workflow의 `runs-on` 값을 바꾼다 |
| D-3 | 실패 증거는 머지하지 않는 임시 초안 PR에서 만든다 | 제안한 기본값. 깨진 커밋이 main 기록에 남지 않는다 | 실제 PR에서 깨뜨렸다가 되돌린다 |
| D-4 | 표준 러너만 쓰고 캐시와 아티팩트는 쓰지 않는다 | 제안한 기본값. 공개 저장소에서 표준 러너는 무료이고, 대형 러너와 저장 공간은 과금 대상이다 | 비용을 확인한 뒤 캐시 단계를 추가한다 |

## Result

2026-12-26에 커밋 `48578a6dd0ae49bdbc2a151c4e1a9dabc6a67239`에서 확인했다. `PR=2`, `GREEN=51913210953`, `RED_TEST=51913272459`, `RED_LINT=51913362407`로 실행한 AC별 verify 명령은 모두 종료 코드 0이었다.

- AC-1: met — PR #2의 실행 51913210953이 `pull_request` 이벤트로 시작해 성공했다. 로그에 `rustc 1.101.0`이 찍혔고, 러너 이미지는 `windows-2025-vs2026`, 작업 시간은 58초였다.
- AC-2: met — 초안 PR #3의 커밋 `c898cbc47a7f632e3d5e7cb94a719a8845c44386`, 실행 51913272459에서 clippy는 성공하고 test는 실패해 실행 전체가 실패로 끝났다. 로그: `test result: FAILED. 3 passed; 1 failed`.
- AC-3: met — workflow 파일의 권한, secret 참조, 제한 시간을 검사하는 명령이 종료 코드 0으로 끝났다.
- AC-4: met — 실행 51913210953 로그의 `GITHUB_TOKEN Permissions` 항목에는 `Contents: read`와 `Metadata: read`만 있다.
- AC-5: met — macOS의 clippy는 종료 코드 0, Windows의 clippy 단계는 성공이었다. `clippy.toml`의 24개 항목과 프로브 24개가 일대일로 대응한다. macOS에서 구현 담당이 `remove_dir_all` 호출을 `symlink_metadata`로, `OpenOptions` 타입을 `Metadata`로 각각 바꿔 보니 두 번 모두 `this lint expectation is unfulfilled` 오류와 종료 코드 101로 실패했다.
- AC-6: met — PR #3의 커밋 `23aa9663c34a4d525590911582cc271a28eac473`, 실행 51913362407의 clippy 단계가 `std::fs::read`와 `-D clippy::disallowed-methods`를 표시하며 실패했고, test 단계는 건너뛰었다.

그 밖의 기록:

- Windows에서 테스트 20개가 모두 통과했다. macOS의 테스트는 21개이며, 차이 나는 1개는 Unix 전용이다.
- PR #3은 머지하지 않고 닫았고 `ci-red-windows` 브랜치는 지웠다.
- 관찰 기간의 지금까지 기록: 정상 실행 1회, 잘못된 실패 0회. 이 검사는 머지를 막지 않는다.
- 같은 커밋의 macOS에서 `moai check affected --card`가 PASS였다.
