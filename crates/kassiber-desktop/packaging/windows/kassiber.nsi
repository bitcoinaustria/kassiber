; Kassiber per-user setup (NSIS 3) for the Rune desktop: the Tauri NSIS bundle's install mode
; (currentUser, %LOCALAPPDATA%\Kassiber) and its PATH hooks (installer-hooks.nsh ran
; windows\update-path.ps1 after install and before uninstall). Layout as in kassiber.wxs.
; Build (CI, Git Bash): packaging/windows/build-installers.sh. NEEDS A WINDOWS RUNNER.
; VERIFY before release that the uninstall key and directory match the installed Tauri NSIS
; app, so this setup upgrades it in place.
Unicode true
!include "MUI2.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!define APP_ID "at.bitcoinaustria.kassiber"
!ifndef VERSION
  !error "pass /DVERSION=x.y.z"
!endif
!ifndef STAGE
  !error "pass /DSTAGE=<staged layout dir>"
!endif
Name "Kassiber"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Kassiber"
InstallDirRegKey HKCU "Software\Bitcoin Austria\Kassiber" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kassiber"
!define MUI_ICON "${ICONS}\icon.ico"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "German"

; The registry identifies toasts. The .lnk also needs the process identity
; so launching the pinned shortcut groups it with the running window.
Function SetShortcutIdentity
  ; GPS_READWRITE on the shortcut itself, including on an in-place upgrade.
  System::Call 'shell32::SHGetPropertyStoreFromParsingName(w "$SMPROGRAMS\Kassiber.lnk", p 0, i 2, g "${IID_IPropertyStore}", *p .r0) i.r4'
  ${If} $4 = 0
    System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r1'
    ; SetValue copies the string. Keep its storage alive until it returns.
    System::Call '*(&w64 "${APP_ID}")p.r2'
    System::Call '*(&i2 ${VT_LPWSTR}, &i6 0, p r2, p 0)p.r3'
    ${IPropertyStore::SetValue} $0 '($1,$3).r4'
    System::Free $3
    System::Free $2
    System::Free $1
    ${If} $4 >= 0
      ${IPropertyStore::Commit} $0 '().r4'
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  ${If} $4 < 0
    DetailPrint "Could not set Kassiber shortcut identity ($4)"
  ${EndIf}
FunctionEnd

Section "Kassiber"
  SetOutPath "$INSTDIR"
  File "${STAGE}\kassiber-ui.exe"
  File "${STAGE}\ThirdPartyNotices.txt"
  SetOutPath "$INSTDIR\binaries"
  File "${STAGE}\binaries\kassiber-cli-x86_64-pc-windows-msvc.exe"
  File "${STAGE}\binaries\kassiber-proof.exe"
  File "${STAGE}\binaries\BUILD_INFO.json"
  SetOutPath "$INSTDIR\bin"
  File "${STAGE}\bin\kassiber.exe"
  SetOutPath "$INSTDIR\windows"
  File "${STAGE}\windows\update-path.ps1"
  SetOutPath "$INSTDIR"
  File /oname=Kassiber.ico "${ICONS}\icon.ico"
  WriteRegStr HKCU "Software\Classes\AppUserModelId\${APP_ID}" "DisplayName" "Kassiber"
  WriteRegStr HKCU "Software\Classes\AppUserModelId\${APP_ID}" "IconUri" "$INSTDIR\Kassiber.ico"
  ClearErrors
  CreateShortcut "$SMPROGRAMS\Kassiber.lnk" "$INSTDIR\kassiber-ui.exe"
  IfErrors +2
    Call SetShortcutIdentity
  ; kassiber:// deep links, per user.
  WriteRegStr HKCU "Software\Classes\kassiber" "" "URL:kassiber"
  WriteRegStr HKCU "Software\Classes\kassiber" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\kassiber\DefaultIcon" "" "$INSTDIR\kassiber-ui.exe,0"
  WriteRegStr HKCU "Software\Classes\kassiber\shell\open\command" "" '"$INSTDIR\kassiber-ui.exe" "%1"'
  WriteRegStr HKCU "Software\Bitcoin Austria\Kassiber" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "Kassiber"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Bitcoin Austria"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\kassiber-ui.exe"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  ; The CLI on the user's PATH (Tauri: NSIS_HOOK_POSTINSTALL).
  nsExec::ExecToLog 'powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\windows\update-path.ps1" -Action add -Directory "$INSTDIR\bin"'
  Pop $0
  StrCmp $0 0 +2
    DetailPrint "Kassiber CLI PATH integration returned exit code $0"
SectionEnd

Section "Uninstall"
  ; Tauri: NSIS_HOOK_PREUNINSTALL.
  nsExec::ExecToLog 'powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\windows\update-path.ps1" -Action remove -Directory "$INSTDIR\bin"'
  Pop $0
  Delete "$SMPROGRAMS\Kassiber.lnk"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\${APP_ID}"
  Delete "$INSTDIR\Kassiber.ico"
  DeleteRegKey HKCU "Software\Classes\kassiber"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\Bitcoin Austria\Kassiber"
  RMDir /r "$INSTDIR\binaries"
  RMDir /r "$INSTDIR\bin"
  RMDir /r "$INSTDIR\windows"
  Delete "$INSTDIR\kassiber-ui.exe"
  Delete "$INSTDIR\ThirdPartyNotices.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
