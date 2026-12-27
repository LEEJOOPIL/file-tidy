# file-tidy

## 작업 방식

혼자 개발하는 프로젝트라 절차를 줄인다. MoAI 스킬이나 규칙의 절차와 다르면 이 구간을 따른다.

- 작은 수정(문구, 화면, 설정): 카드, SPEC, 에이전트 없이 직접 고친다.
- 큰 기능: 카드 한 장에 정한 내용만 적고 직접 구현한다. SPEC과 승인 기록은 만들지 않는다.
- 저장, 삭제, 백업, DB 구조를 건드리는 변경: 머지하기 전에 `moai-audit`으로 독립 검사를 한 번 한다. 재검사는 그 뒤 앱 코드를 크게 고쳤을 때만 한다.
- 테스트를 먼저 쓴다. 새 브랜치에서 작업해 PR을 열고, Windows 테스트가 통과하면 묻지 않고 `main`에 머지한다. 실패했거나 돌지 않았으면 머지하지 않는다. 머지한 뒤 작업 폴더와 브랜치를 지운다.
- 설치 파일은 사용자가 만들라고 할 때만 만든다.
- 사용자의 파일이나 데이터를 지우는 일, 되돌리기 어려운 일은 먼저 묻는다.

<!-- moai:managed:begin id=moai-workflow -->
## MoAI 프로젝트 사실 (관리 구간)

프로젝트 `file-tidy` · 도구: unspecified.
검사: `moai check affected`.
작성 언어: 사용자 대화: 한국어 (`ko`); 커밋 메시지: 한국어 (`ko`); 지침 파일(CLAUDE.md, CLAUDE.local.md, 규칙): 한국어 (`ko`); 문서(보고서·SPEC): 한국어 (`ko`); 그 밖은 영어.
사용자에게는 한국어로 답하고 질문하세요.
버전 규칙: SemVer (MAJOR.MINOR.PATCH).
작업 흐름: github-flow.
SPEC: `.moai/specs/` · 카드: `moai card list`.
새 프로젝트 스크립트는 `.moai/tools/`에 두세요(없으면 그때 만드세요).
<!-- moai:managed:end id=moai-workflow -->
