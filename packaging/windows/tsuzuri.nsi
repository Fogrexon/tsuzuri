; Tsuzuri Windows installer (NSIS 3.x, Unicode, x64 専用)
;
; 生成物:
;   <repo>/dist/Tsuzuri-Setup-<VERSION>.exe
;
; 同梱物（すべて build-installer.ps1 が絶対パスの /D 定義で渡す）:
;   tsuzuri-win.exe / tsuzuri_tsf.dll
;   llama-server.exe と必要な DLL（ggml-*.dll, llama*.dll, mtmd.dll, libomp.dll, ggml-vulkan.dll など）
;   VC++ ランタイム DLL（msvcp140.dll, vcruntime140.dll, vcruntime140_1.dll）
;   models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf
;   NOTICES.txt / MODEL_CARD.md / LICENSE-* / README.md / README-WINDOWS.md / tsuzuri.example.toml
;
; 設計:
;   - マシン単位インストール（$PROGRAMFILES64\Tsuzuri、管理者権限）。
;   - TSF TIP の COM in-proc DLL（tsuzuri_tsf.dll）を 64-bit regsvr32 で登録/解除する。
;   - 初回のみ、同梱の llama-server.exe とモデルを指す tsuzuri.toml を
;     %APPDATA%\tsuzuri\ に生成する（既存の設定は上書きしない）。
;   - ユーザー設定・学習辞書はアップグレード/アンインストールで消さない。
;   - スタートメニューのショートカット（インストールしたユーザー）は --config でユーザー設定を指す。
;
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

; Delete a file; if it is locked (e.g. a DLL loaded into explorer.exe as a
; dependency of the TSF DLL), schedule its deletion for the next reboot and
; remember that a reboot is needed ($R4 = 1).
!macro DeleteOrReboot FILE
  ClearErrors
  Delete "${FILE}"
  ${If} ${Errors}
    Delete /REBOOTOK "${FILE}"
    StrCpy $R4 1
  ${EndIf}
!macroend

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
!ifndef MODEL_CARD
  !define MODEL_CARD "${__FILEDIR__}/../../docs/MODEL_CARD.md"
!endif
!ifndef LLAMA_DIR
  !define LLAMA_DIR "${__FILEDIR__}/../../target/llama"
!endif
!ifndef VCRT_DIR
  !define VCRT_DIR "${__FILEDIR__}/../../target/vcrt"
!endif
!ifndef MODEL_GGUF
  !define MODEL_GGUF "${__FILEDIR__}/../../target/models/zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf"
!endif
!ifndef LICENSE_MIT
  !define LICENSE_MIT "${__FILEDIR__}/../../LICENSE-MIT"
!endif
!ifndef LICENSE_APACHE
  !define LICENSE_APACHE "${__FILEDIR__}/../../LICENSE-APACHE"
!endif
!ifndef LICENSE_CCBYSA
  !define LICENSE_CCBYSA "${__FILEDIR__}/../../licenses/CC-BY-SA-4.0.txt"
!endif
!ifndef LICENSE_LLAMA
  !define LICENSE_LLAMA "${__FILEDIR__}/../../licenses/llama.cpp-MIT.txt"
!endif
!ifndef LICENSE_LLVM_OPENMP
  !define LICENSE_LLVM_OPENMP "${__FILEDIR__}/../../licenses/LLVM-OpenMP-Apache-2.0-with-LLVM-exceptions.txt"
!endif
; 同梱モデルの識別情報（build-installer.ps1 が Cargo.toml と同じく固定値で渡す）
!ifndef MODEL_NAME
  !define MODEL_NAME "zenz-v3.2-small-tsuzuri-typo"
!endif
!ifndef MODEL_FILE
  !define MODEL_FILE "zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf"
!endif
!ifndef MODEL_SHA256
  !define MODEL_SHA256 "6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04"
!endif
; 同梱 llama-server の起動引数（--ctx-size など）。build-installer.ps1 が渡す。
!ifndef SIDECAR_EXTRA_ARGS
  !define SIDECAR_EXTRA_ARGS '"--ctx-size", "512", "--metrics", "--no-webui"'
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

  ; ---------------------------------------------------------------------------
  ; TSF DLL の差し替え（ロック対策）
  ;   TSF TIP の DLL は explorer.exe / powershell.exe などにロードされるため、
  ;   ロード中は上書きも削除もできない。旧 DLL を登録解除したうえで、
  ;   書き込み可能なファイル名（基本は tsuzuri_tsf.dll、ロックされていれば
  ;   tsuzuri_tsf-<version>[-N].dll）に新しい DLL を置き、そのパスを登録する。
  ;   登録した実パスは HKLM\Software\Tsuzuri\TsfDll に記録する。
  ;   ロックされた旧 DLL は Delete /REBOOTOK で再起動時に削除する。
  ; ---------------------------------------------------------------------------
  ReadRegStr $R0 HKLM "Software\Tsuzuri" "TsfDll"
  ${If} $R0 == ""
    StrCpy $R0 "$INSTDIR\tsuzuri_tsf.dll"
  ${EndIf}
  ${If} ${FileExists} "$R0"
    DetailPrint "Unregistering previous Tsuzuri TSF DLL: $R0"
    ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /u /s "$R0"' $0
  ${EndIf}

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${APP_EXE}"

  StrCpy $R4 0        ; 1 = 再起動時の削除予約あり
  StrCpy $R1 "$INSTDIR\tsuzuri_tsf.dll"
  StrCpy $R3 1
  tsf_name_loop:
    ${If} ${FileExists} "$R1"
      ClearErrors
      Delete "$R1"
      ${If} ${Errors}
        Delete /REBOOTOK "$R1"
        StrCpy $R4 1
        IntOp $R3 $R3 + 1
        ${If} $R3 == 2
          StrCpy $R1 "$INSTDIR\tsuzuri_tsf-${VERSION}.dll"
        ${Else}
          StrCpy $R1 "$INSTDIR\tsuzuri_tsf-${VERSION}-$R3.dll"
        ${EndIf}
        Goto tsf_name_loop
      ${EndIf}
    ${EndIf}

  File /oname=tsuzuri_tsf.new.dll "${TSF_DLL}"
  ClearErrors
  Rename "$INSTDIR\tsuzuri_tsf.new.dll" "$R1"
  ${If} ${Errors}
    Delete "$INSTDIR\tsuzuri_tsf.new.dll"
    IfSilent +2 0
    MessageBox MB_ICONSTOP|MB_OK "Failed to install tsuzuri_tsf.dll (target: $R1)."
    SetErrorLevel 1
    Abort
  ${EndIf}

  ; --- 同梱 llama.cpp サイドカー ---
  File "${LLAMA_DIR}\llama-server.exe"
  File "${LLAMA_DIR}\llama-server-impl.dll"
  File "${LLAMA_DIR}\llama-common.dll"
  File "${LLAMA_DIR}\llama.dll"
  File "${LLAMA_DIR}\mtmd.dll"
  File "${LLAMA_DIR}\ggml.dll"
  File "${LLAMA_DIR}\ggml-base.dll"
  File "${LLAMA_DIR}\ggml-cpu-*.dll"
  File "${LLAMA_DIR}\libomp.dll"

  ; --- VC++ ランタイム（同梱物が自己完結するように） ---
  File "${VCRT_DIR}\*.dll"

  ; --- モデル ---
  SetOutPath "$INSTDIR\models"
  ; 同じファイルのアップグレードではコピーを省略する（タイムスタンプ比較）
  SetOverwrite ifnewer
  File "${MODEL_GGUF}"
  SetOutPath "$INSTDIR"
  SetOverwrite on

  ; --- ドキュメント・ライセンス ---
  File "${EXAMPLE_TOML}"
  File "${NOTICES}"
  File "${MODEL_CARD}"
  File "${README}"
  File "${README_WINDOWS}"
  File /oname=LICENSE-MIT.txt "${LICENSE_MIT}"
  File /oname=LICENSE-APACHE.txt "${LICENSE_APACHE}"
  File /oname=LICENSE-CC-BY-SA-4.0.txt "${LICENSE_CCBYSA}"
  File /oname=LICENSE-llama.cpp-MIT.txt "${LICENSE_LLAMA}"
  File /oname=LICENSE-LLVM-OpenMP.txt "${LICENSE_LLVM_OPENMP}"

  DetailPrint "Registering Tsuzuri TSF DLL: $R1"
  ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /s "$R1"' $0
  ${If} $0 != 0
    ; サイレント実行ではダイアログを出さずに終了コードだけ返す
    IfSilent +2 0
    MessageBox MB_ICONSTOP|MB_OK "Failed to register Tsuzuri TSF DLL (regsvr32 exit code $0). Installation aborted."
    SetErrorLevel 1
    Abort
  ${EndIf}
  WriteRegStr HKLM "Software\Tsuzuri" "TsfDll" "$R1"

  ; 今回登録した DLL 以外の tsuzuri_tsf*.dll（旧版・旧名）を片付ける。
  ; ロックされていれば再起動時に削除する。
  FindFirst $0 $2 "$INSTDIR\tsuzuri_tsf*.dll"
  tsf_cleanup_loop:
    ${If} $2 == ""
      Goto tsf_cleanup_done
    ${EndIf}
    ${If} "$INSTDIR\$2" != "$R1"
      ClearErrors
      Delete "$INSTDIR\$2"
      ${If} ${Errors}
        Delete /REBOOTOK "$INSTDIR\$2"
        StrCpy $R4 1
      ${EndIf}
    ${EndIf}
    FindNext $0 $2
    Goto tsf_cleanup_loop
  tsf_cleanup_done:
    FindClose $0

  ; 初回のみ、同梱ローカルサイドカーを指すユーザー設定を生成する（既存の設定は上書きしない）
  CreateDirectory "$APPDATA\tsuzuri"
  ${IfNot} ${FileExists} "$APPDATA\tsuzuri\tsuzuri.toml"
    DetailPrint "Writing default tsuzuri.toml for the bundled local sidecar..."
    FileOpen $0 "$APPDATA\tsuzuri\tsuzuri.toml" w
    FileWrite $0 "# Tsuzuri configuration generated by the installer (first install).$\r$\n"
    FileWrite $0 "# Local bundled sidecar: llama-server.exe + the bundled GGUF model.$\r$\n"
    FileWrite $0 "# Edit this file with the Settings window, or replace it to use a remote endpoint.$\r$\n"
    FileWrite $0 "$\r$\n"
    FileWrite $0 "[engine]$\r$\n"
    FileWrite $0 'model = "${MODEL_NAME}"$\r$\n'
    FileWrite $0 'prompt_format = "jinen_zenz"$\r$\n'
    FileWrite $0 'endpoint = "http://127.0.0.1:18080"$\r$\n'
    FileWrite $0 "timeout_ms = 30000$\r$\n"
    FileWrite $0 "$\r$\n"
    FileWrite $0 "[sidecar]$\r$\n"
    FileWrite $0 "enabled = true$\r$\n"
    FileWrite $0 "binary_path = '$INSTDIR\llama-server.exe'$\r$\n"
    FileWrite $0 "model_path = '$INSTDIR\models\${MODEL_FILE}'$\r$\n"
    FileWrite $0 'model_sha256 = "${MODEL_SHA256}"$\r$\n'
    FileWrite $0 'host = "127.0.0.1"$\r$\n'
    FileWrite $0 "port = 18080$\r$\n"
    FileWrite $0 'extra_args = [${SIDECAR_EXTRA_ARGS}]$\r$\n'
    FileWrite $0 "startup_timeout_ms = 120000$\r$\n"
    FileClose $0
    ; 書き込み結果を確認する（FileOpen のエラーフラグは環境により残ることがあるため
    ; IfErrors ではなく、ファイルの存在で判定する）
    ${IfNot} ${FileExists} "$APPDATA\tsuzuri\tsuzuri.toml"
      IfSilent +2 0
      MessageBox MB_ICONSTOP|MB_OK "Failed to create $APPDATA\tsuzuri\tsuzuri.toml."
      SetErrorLevel 1
      Abort
    ${EndIf}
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

  ${If} $R4 == 1
    ; NSIS の再起動フラグは残さない（サイレント実行で勝手に再起動しないため）。
    ; Delete /REBOOTOK の削除予約自体は Windows の PendingFileRenameOperations に残る。
    SetRebootFlag false
    IfSilent +2 0
    MessageBox MB_OK|MB_ICONINFORMATION "Tsuzuri を更新しました。$\r$\n$\r$\n使用中の古い tsuzuri_tsf*.dll は再起動後に削除されます。新しい TSF DLL は登録済みで、新しく起動するアプリからは新しい DLL が使われます（既に起動中のアプリは再起動後に切り替わります）。"
  ${EndIf}
SectionEnd

Section "Uninstall"
  ; TSF 登録を先に解除する（登録済みの実パスは TsfDll、旧版は tsuzuri_tsf.dll）
  ReadRegStr $R0 HKLM "Software\Tsuzuri" "TsfDll"
  ${If} $R0 == ""
    StrCpy $R0 "$INSTDIR\tsuzuri_tsf.dll"
  ${EndIf}
  ${If} ${FileExists} "$R0"
    ExecWait '"$WINDIR\Sysnative\regsvr32.exe" /u /s "$R0"' $0
  ${EndIf}

  ; tsuzuri_tsf*.dll を削除する。ロックされていれば再起動時の削除を予約する。
  StrCpy $R4 0
  FindFirst $0 $2 "$INSTDIR\tsuzuri_tsf*.dll"
  un_tsf_loop:
    ${If} $2 == ""
      Goto un_tsf_done
    ${EndIf}
    ClearErrors
    Delete "$INSTDIR\$2"
    ${If} ${Errors}
      Delete /REBOOTOK "$INSTDIR\$2"
      StrCpy $R4 1
    ${EndIf}
    FindNext $0 $2
    Goto un_tsf_loop
  un_tsf_done:
    FindClose $0

  Delete "$SMPROGRAMS\Tsuzuri.lnk"
  ; All bundled files use DeleteOrReboot: TSF DLL dependencies (vcruntime140.dll,
  ; msvcp140.dll, ...) can also be loaded into explorer.exe and therefore locked.
  !insertmacro DeleteOrReboot "$INSTDIR\tsuzuri-win.exe"
  !insertmacro DeleteOrReboot "$INSTDIR\llama-server.exe"
  !insertmacro DeleteOrReboot "$INSTDIR\llama-server-impl.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\llama-common.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\llama.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\mtmd.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\ggml.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\ggml-base.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\ggml-cpu-*.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\ggml-vulkan.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\libomp.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\msvcp140*.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\vcruntime140*.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\concrt140.dll"
  !insertmacro DeleteOrReboot "$INSTDIR\models\*.gguf"
  RMDir /REBOOTOK "$INSTDIR\models"
  !insertmacro DeleteOrReboot "$INSTDIR\tsuzuri.example.toml"
  !insertmacro DeleteOrReboot "$INSTDIR\NOTICES.txt"
  !insertmacro DeleteOrReboot "$INSTDIR\MODEL_CARD.md"
  !insertmacro DeleteOrReboot "$INSTDIR\README.md"
  !insertmacro DeleteOrReboot "$INSTDIR\README-WINDOWS.md"
  !insertmacro DeleteOrReboot "$INSTDIR\LICENSE-MIT.txt"
  !insertmacro DeleteOrReboot "$INSTDIR\LICENSE-APACHE.txt"
  !insertmacro DeleteOrReboot "$INSTDIR\LICENSE-CC-BY-SA-4.0.txt"
  !insertmacro DeleteOrReboot "$INSTDIR\LICENSE-llama.cpp-MIT.txt"
  !insertmacro DeleteOrReboot "$INSTDIR\LICENSE-LLVM-OpenMP.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /REBOOTOK "$INSTDIR"

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tsuzuri"
  DeleteRegKey HKLM "Software\Tsuzuri"

  ${If} $R4 == 1
    ; サイレント実行で勝手に再起動しないよう NSIS の再起動フラグは残さない
    SetRebootFlag false
    IfSilent +2 0
    MessageBox MB_OK|MB_ICONINFORMATION "Tsuzuri をアンインストールしました。$\r$\n$\r$\n使用中のファイル（tsuzuri_tsf*.dll や vcruntime140.dll など）は再起動後に削除されます。"
  ${EndIf}
  ; %APPDATA%\tsuzuri (tsuzuri.toml / learning.json) は意図的に残す
SectionEnd
