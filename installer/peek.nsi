; Peek installer.
;
; Per-user install: no UAC, so the in-app updater can start this wizard without
; elevation. The wizard is always shown (no /S): the in-app "install" button is
; the confirmation, but the user still sees where the files go and how far the
; install has got.
Unicode true
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif

Name "Peek"
OutFile "Peek_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Peek"
InstallDirRegKey HKCU "Software\Peek" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  ; Per-user context: $SMPROGRAMS and $DESKTOP resolve inside the user's profile.
  ; This command is only valid inside a Section/Function.
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "..\target\release\peek.exe"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\Peek"
  CreateShortcut "$SMPROGRAMS\Peek\Peek.lnk" "$INSTDIR\peek.exe"

  WriteRegStr HKCU "Software\Peek" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek" "DisplayName" "Peek"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek" "Publisher" "tansen87"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek" "DisplayIcon" "$INSTDIR\peek.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek" "UninstallString" "$INSTDIR\uninstall.exe"
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\Peek\Peek.lnk"
  RMDir "$SMPROGRAMS\Peek"
  ; Installers staged by the updater are a cache, not user data; the session
  ; under %APPDATA%\peek is left alone so a reinstall restores the workspace.
  RMDir /r "$LOCALAPPDATA\Peek\updates"
  Delete "$INSTDIR\peek.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Peek"
  DeleteRegKey HKCU "Software\Peek"
SectionEnd
