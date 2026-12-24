; Tsuzuri Windows installer (NSIS 3.x, Unicode, x64 専用)
;
; 生成物:
;   <repo>/dist/Tsuzuri-Setup-<VERSION>.exe
;
; 既定の入力:
;   <repo>/target/release/tsuzuri-win.exe
;   <repo>/target/release/tsuzuri_tsf.dll
;   <repo>/tsuzuri.example.toml
;   <repo>/README.md
;   packaging/windows/NOTICES.txt
;   packaging/windows/README-WINDOWS.md
;   build-installer.ps1 がこれらを絶対パスの /D 定義で渡す（Windows での相対パス解決の
;   差異を避けるため）。直接 makensis を呼ぶ場合の既定値は __FILEDIR__ 基準。
;
; 設計:
;   - マシン単位インストール（$PROGRAMFILES64\Tsuzuri、管理者権限）。
;   - TSF TIP の COM in-proc DLL（tsuzuri_tsf.dll）を 64-bit regsvr32 で登録/解除する。
;   - ユーザー設定・学習辞書は %APPDATA%\tsuzuri に置き、アップグレード/アンインストールで消さない。
;   - 初回のみ tsuzuri.example.toml を %APPDATA%\tsuzuri\tsuzuri.toml にコピーする。
;   - スタートメニューのショートカット（インストールしたユーザー）は --config でユーザー設定を指す。

; 32-bit スタブの Unicode インストーラとしてビルドする（NSIS の amd64 スタブは
; 環境によって同梱されていないため）。x64 専用とし、レジストリは SetRegView 64、
; 64-bit regsvr32 は Sysnative 経由で呼ぶ。
Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel admin

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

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
!ifndef TSF_DLL
  !define TSF_DLL "${__FILEDIR__}/../../target/release/tsuzuri_tsf.dll"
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
InstallDir "$PROGRAMFILES64\Tsuzuri"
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
  ; 64-bit レジストリビューを使う（32-bit スタブのため必須）
  SetRegView 64
  ; ユーザー設定とスタートメニューのショートカットはインストールしたユーザー単位
  SetShellVarContext current

  ${If} ${RunningX64}
  ${Else}
    MessageBox MB_ICONSTOP|MB_OK "Tsuzuri requires 64-bit Windows."
    Abort
  ${EndIf}

  ; 前回のインストール先があれば既定にする
  ReadRegStr $0 HKLM "Software\Tsuzuri" "InstallDir"
  ${If} $0 != ""
    StrCpy $INSTDIR $0
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext current
FunctionEnd

Section "Tsuzuri (required)" SecMain
  SectionIn RO

  ; 既存インストールの TSF DLL を先に登録解除してから上書きする（アップグレード）。
  ; 実行中のアプリが DLL を使っている場合は、アプリを閉じてから実行するよう README に明記。
  ${If} ${FileExists} "$INSTDIR\tsuzuri_tsf.dll"
    DetailPrint "Unregistering previous Tsuzuri TSF DLL..."
    ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /u /s "$INSTDIR\tsuzuri_tsf.dll"' $0
  ${EndIf}

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${APP_EXE}"
  File "${TSF_DLL}"
  File "${EXAMPLE_TOML}"
  File "${NOTICES}"
  File "${README}"
  File "${README_WINDOWS}"

  DetailPrint "Registering Tsuzuri TSF DLL..."
  ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /s "$INSTDIR\tsuzuri_tsf.dll"' $0
  ${If} $0 != 0
    ; サイレント実行ではダイアログを出さずに終了コードだけ返す
    IfSilent +2 0
    MessageBox MB_ICONSTOP|MB_OK "Failed to register Tsuzuri TSF DLL (regsvr32 exit code $0). Installation aborted."
    SetErrorLevel 1
    Abort
  ${EndIf}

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
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "EstimatedSize" $0

  WriteRegStr HKLM "Software\Tsuzuri" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\Tsuzuri" "Version" "${VERSION}"

  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayName" "Tsuzuri"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "Publisher" "Fogrexon"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "DisplayIcon" "$INSTDIR\tsuzuri-win.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "NoRepair" 1
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri" "URLInfoAbout" "https://github.com/Fogrexon/tsuzuri"
SectionEnd

Section "Uninstall"
  ; TSF 登録を先に解除する（CLSID / TSF プロファイルを削除）
  ${If} ${FileExists} "$INSTDIR\tsuzuri_tsf.dll"
    ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /u /s "$INSTDIR\tsuzuri_tsf.dll"' $0
  ${EndIf}

  Delete "$SMPROGRAMS\Tsuzuri.lnk"
  Delete "$INSTDIR\tsuzuri-win.exe"
  Delete "$INSTDIR\tsuzuri_tsf.dll"
  Delete "$INSTDIR\tsuzuri.example.toml"
  Delete "$INSTDIR\NOTICES.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README-WINDOWS.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri"
  DeleteRegKey HKLM "Software\Tsuzuri"
  ; %APPDATA%\tsuzuri (tsuzuri.toml / learning.json) は意図的に残す
SectionEnd
