; 설치 프로그램 훅 — 실행 중인 사이드카 때문에 업데이트가 막히거나 파일이 섞이지 않게 한다.
;
; AI 도구가 띄운 kura-mcp.exe·kura-cli.exe는 Kura를 꺼도 계속 돈다. Windows는 실행 중인 파일을
; 덮어쓰지 못하지만 이름은 바꿀 수 있으므로, 쓰던 파일을 비켜 두고 같은 자리에 새 파일을 둔다.
; 강제로 끄지 않는 이유는 결제 뒤 응답을 받는 중일 수 있어서다.

!macro KURA_FREE_SIDECAR name
  Push $0
  Push $1
  Delete "$INSTDIR\${name}.old-*"
  ${If} ${FileExists} "$INSTDIR\${name}.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\${name}.exe" a
    ${If} ${Errors}
      System::Call 'kernel32::GetTickCount()i.r1'
      IntFmt $1 "%08X" $1
      ClearErrors
      Rename "$INSTDIR\${name}.exe" "$INSTDIR\${name}.old-$1"
      ; 이 뒤에서 설치를 취소해도 기존 설치가 온전하도록 잠기지 않은 사본을 제자리에 둔다.
      ${IfNot} ${Errors}
        CopyFiles /SILENT "$INSTDIR\${name}.old-$1" "$INSTDIR\${name}.exe"
      ${EndIf}
    ${Else}
      FileClose $0
    ${EndIf}
    ClearErrors
  ${EndIf}
  Pop $1
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro KURA_FREE_SIDECAR "kura-mcp"
  !insertmacro KURA_FREE_SIDECAR "kura-cli"
!macroend

; 사람이 직접 제거하거나 새 설치본에서 '제거 후 설치'를 고른 경우다. 사이드카가 돌고 있으면 끄기 전에 묻는다.
; 취소는 종료 코드 1로 알린다. 설치본은 이 값을 사용자의 취소로 보고 선택 화면으로 돌아간다.
!macro KURA_CONFIRM_STOP_SIDECARS
  nsis_tauri_utils::FindProcessCurrentUser "kura-mcp.exe"
  Pop $0
  ${If} $0 <> 0
    nsis_tauri_utils::FindProcessCurrentUser "kura-cli.exe"
    Pop $0
  ${EndIf}
  ${If} $0 = 0
    ${If} $LANGUAGE = 1042
      StrCpy $0 "AI 도구가 Kura에 연결되어 있습니다. 계속하면 연결을 끊습니다.$\n결제한 응답을 받는 중이라면 그 내용을 잃을 수 있으니, AI 도구의 작업이 끝난 뒤 계속하십시오."
    ${Else}
      StrCpy $0 "An AI tool is connected to Kura. Continuing will disconnect it.$\nIf it is still receiving a response you paid for, that response may be lost. Wait for the AI tool to finish before you continue."
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$0" /SD IDOK IDCANCEL`
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${EndIf}
!macroend

; 제거할 때는 남은 사이드카를 끄고 비켜 둔 파일까지 지운다. 지갑 데이터(%USERPROFILE%\.kura)는 건드리지 않는다.
!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  ${If} $PassiveMode <> 1
    !insertmacro KURA_CONFIRM_STOP_SIDECARS
  ${EndIf}
  nsis_tauri_utils::KillProcessCurrentUser "kura-mcp.exe"
  Pop $0
  nsis_tauri_utils::KillProcessCurrentUser "kura-cli.exe"
  Pop $0
  Sleep 500
  Delete "$INSTDIR\kura-mcp.old-*"
  Delete "$INSTDIR\kura-cli.old-*"
  ClearErrors
  Pop $0
!macroend
