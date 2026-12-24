; Tsuzuri Windows installer (NSIS 3.x, Unicode)
;
; 生成物:
;   <repo>/dist/Tsuzuri-Setup-<VERSION>.exe
;
; 既定の入力:
;   <repo>/target/release/tsuzuri-win.exe
;   <repo>/tsuzuri.example.toml
;   <repo>/README.md
;   packaging/windows/NOTICES.txt
;   packaging/windows/README-WINDOWS.md
;
; 設計:
;   - ユーザー単位インストール（$LOCALAPPDATA\Programs\Tsuzuri）。UAC 不要。
;   - ユーザー設定・学習辞書は %APPDATA%\tsuzuri に置き、アップグレード/アンインストールで消さない。
;   - 初回のみ tsuzuri.example.toml を %APPDATA%\tsuzuri\tsuzuri.toml にコピーする。
;   - スタートメニューのショートカットは --config でユーザー設定を指す。

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
; SetShellVarContext は既定で current（インストールしたユーザー）なので明示しない。

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
; VIProductVersion 用の 4 桁バージョン (x.y.z -> x.y.z.0)
!ifndef VERSIONNUM
  !define VERSIONNUM "${VERSION}.0"
!endif
!ifndef APP_EXE
  !define APP_EXE "${__FILEDIR__}/../../target/release/tsuzuri-win.exe"
!endif
!ifndef OUTDIR
  !define OUTDIR "${__FILEDIR__}/../../dist"
!endif
!ifndef EXAMPLE_TOML
  !define EXAMPLE_TOML "${__FILEDIR__}/../../tsuzuri.example.toml"
!endif
!ifndef README
  !define README "${__FILEDIR__}/../../README.md"
!endif
!ifndef NOTICES
  !define NOTICES "${__FILEDIR__}/NOTICES.txt"
!endif
!ifndef README_WINDOWS
  !define README_WINDOWS "${__FILEDIR__}/README-WINDOWS.md"
!endif

Name "Tsuzuri ${VERSION}"
OutFile "${OUTDIR}/Tsuzuri-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\Tsuzuri"
InstallDirRegKey HKCU "Software\Tsuzuri" "InstallDir"
BrandingText "Tsuzuri"

VIProductVersion "${VERSIONNUM}"
VIAddVersionKey "ProductName" "Tsuzuri"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSIONNUM}"
VIAddVersionKey "FileDescription" "Tsuzuri installer"
VIAddVersionKey "CompanyName" "Fogrexon"
VIAddVersionKey "LegalCopyright" "Tsuzuri project"

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${NOTICES}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; 日本語環境では日本語、それ以外は英語の UI を選ぶ
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Japanese"

Function .onInit
  SetShellVarContext current
FunctionEnd

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "Tsuzuri (required)" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${APP_EXE}"
  File "${EXAMPLE_TOML}"
  File "${NOTICES}"
  File "${README}"
  File "${README_WINDOWS}"

  ; 初回のみユーザー設定の雛形を作る（既存の設定は上書きしない）
  CreateDirectory "$APPDATA\tsuzuri"
  ${IfNot} ${FileExists} "$APPDATA\tsuzuri\tsuzuri.toml"
    CopyFiles /SILENT "$INSTDIR\tsuzuri.example.toml" "$APPDATA\tsuzuri"
    Rename "$APPDATA\tsuzuri\tsuzuri.example.toml" "$APPDATA\tsuzuri\tsuzuri.toml"
  ${EndIf}

  ; スタートメニューのショートカット（ユーザー設定を --config で渡す）
  CreateDirectory "$SMPROGRAMS"
  CreateShortcut "$SMPROGRAMS\Tsuzuri.lnk" "$INSTDIR\tsuzuri-win.exe" '--config "$APPDATA\tsuzuri\tsuzuri.toml"'

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ${GetSize} "$INSTDIR\tsuzuri-win.exe" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "EstimatedSize" $0

  WriteRegStr HKCU "Software\Tsuzuri" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Tsuzuri" "Version" "${VERSION}"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayName" "Tsuzuri"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "Publisher" "Fogrexon"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayIcon" "$INSTDIR\tsuzuri-win.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "NoRepair" 1

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "URLInfoAbout" "https://github.com/Fogrexon/tsuzuri"
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Tsuzuri.lnk"
  Delete "$INSTDIR\tsuzuri-win.exe"
  Delete "$INSTDIR\tsuzuri.example.toml"
  Delete "$INSTDIR\NOTICES.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README-WINDOWS.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri"
  DeleteRegKey HKCU "Software\Tsuzuri"
  ; %APPDATA%\tsuzuri (tsuzuri.toml / learning.json) は意図的に残す
SectionEnd
