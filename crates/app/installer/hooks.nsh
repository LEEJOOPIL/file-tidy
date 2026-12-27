; 앱을 제거하거나 새 버전을 설치할 때 태그와 메모가 든 데이터 폴더를 지우지 않게 한다.
;
; Tauri의 제거 프로그램은 이 값이 1일 때만 데이터 폴더를 지운다. 제거 화면의 항목이나
; /DELETEAPPDATA 인자가 1로 바꾼 뒤, 지우기 전에 이 매크로가 실행되어 0으로 되돌린다.
; 이름은 Tauri의 내부 값이라 tauri-cli를 올릴 때 바뀌지 않았는지 다시 확인한다.
!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $DeleteAppDataCheckboxState 0
!macroend
