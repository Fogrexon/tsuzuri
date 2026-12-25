# Windows パッケージング / CI

Tsuzuri の Windows 向け成果物と GitHub Actions CI の手順・設計メモです。
ユーザー向けの説明は [README-WINDOWS.md](README-WINDOWS.md)、ライセンス表記は
[NOTICES.txt](NOTICES.txt) にあります。

## 生成物

| ファイル | 内容 |
|---|---|
| `target/release/tsuzuri-win.exe` | `tsuzuri-win`（Phase 1 低レベルキーボードフック） |
| `target/release/tsuzuri_tsf.dll` | `tsuzuri-tsf`（TSF TIP COM in-proc DLL） |
| `dist/Tsuzuri-Setup-<version>.exe` | NSIS インストーラ（exe と DLL を同梱） |
| `dist/tsuzuri-win.exe` | リリース添付用の exe |
| `dist/tsuzuri_tsf.dll` | リリース添付用の DLL |
| `dist/SHA256SUMS.txt` | 上記ファイルの SHA-256 |

## CI ワークフロー

`.github/workflows/ci.yml`:

| トリガ | 実行内容 |
|---|---|
| 任意ブランチの push / pull_request | Linux 単体試験、Windows 単体試験、exe と TSF DLL のビルド、NSIS インストーラのビルドと実機テスト |
| タグ push `v*` | 上記に加えて、タグが `Cargo.toml` の version と一致することを確認し、private GitHub Release に生成物を添付 |
| `workflow_dispatch` | 手動実行（Release ジョブはタグ ref のときだけ） |

- 権限は既定 `contents: read`。Release ジョブだけ `contents: write`。
- 認証は `${{ github.token }}` のみ。Personal token や追加 Secrets は使わない。
- `concurrency` で同一 ref の重複実行を抑止（タグはキャンセルしない）。
- 既存の `.github/workflows/keydrop.yml`（`workflow_dispatch` 専用のキー取りこぼし試験）は
  変更せず、CI からも呼ばない。T-01〜T-08 の Windows 実機入力試験は入力試験の担当。

### ビルドターゲット: `windows-latest` ネイティブ MSVC を採用

`x86_64-pc-windows-msvc` を GitHub Actions の `windows-latest` 上でビルドします。

理由:
1. 単体試験、TSF DLL の `regsvr32` 登録・解除、インストーラの実機テスト（サイレント導入 →
   ショートカット/登録確認 → 上書きアップグレード → アンインストール）を**同じ Windows
   ランナー**で実行できる。Linux クロスビルドではレジストリ・COM 登録・TSF プロファイルを
   確認できない。
2. MSVC は Windows の Rust 既定ターゲットで、GNU 版のような mingw ランタイム DLL の
   同梱・配布を考えなくてよい（依存は Windows 標準 DLL のみ）。
3. Linux 側は単体試験専用にし、Windows 固有コード（`#[cfg(windows)]`）を実際にコンパイル・
   試験できる。

補足: 開発機（Linux）では `x86_64-pc-windows-gnu` へのクロスビルドと NSIS のコンパイルが
できることを使い捨て Pod で確認済み（下の「検証状況」）。クロスビルドは Linux 上の
手元チェック用で、CI の配布物は MSVC 版。

### NSIS の入手

`windows-latest` に `makensis` が無ければ `choco install nsis -y --no-progress` で導入します。
NSIS 3.x（Unicode 対応）を使います。導入後は `makensis -VERSION` を実行し、
失敗すればワークフローを失敗させます。

## インストーラ設計

スクリプト: [tsuzuri.nsi](tsuzuri.nsi)（NSIS 3.x、Unicode、x64 専用）。
ビルド: `packaging\windows\build-installer.ps1 -Version <x.y.z>`。
実機テスト: `packaging\windows\test-installer.ps1 -SetupPath <Tsuzuri-Setup-x.y.z.exe>`（管理者権限）。

| 項目 | 決定 |
|---|---|
| インストール方式 | **マシン単位**（`RequestExecutionLevel admin`、x64 専用）。TSF TIP の COM 登録に管理者権限が必要なため |
| プログラム置き場 | `%ProgramFiles%\Tsuzuri` |
| TSF DLL | `tsuzuri_tsf.dll` を同梱し、インストール時に 64-bit `regsvr32.exe /s` で登録。アップグレード時は旧 DLL を `/u /s` で解除 → 上書き → 再登録。アンインストール時も `/u /s` |
| ユーザー設定 | インストールしたユーザーの `%APPDATA%\tsuzuri\tsuzuri.toml`。初回のみ `tsuzuri.example.toml` から作成。既存は上書きしない |
| 学習辞書 | 各ユーザーの `%APPDATA%\tsuzuri\learning.json`（コード側の既定のまま） |
| スタートメニュー | インストールしたユーザーの `Tsuzuri.lnk`。`--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動 |
| 自動起動 | 行わない（必要ならユーザーがスタートアップへ登録） |
| アップグレード | 同じ場所へ上書き。`InstallDirRegKey HKLM` で前回の場所を既定にする。設定・学習辞書は保持。実行中の exe と TSF 使用アプリは事前に終了が必要（README に明記） |
| アンインストール | TSF 登録を解除し、exe/DLL・同梱ファイル・ショートカット・HKLM の登録情報を削除。`%APPDATA%\tsuzuri` は**残す** |
| ライセンス | インストーラのライセンスページに `NOTICES.txt` を表示し、同ファイルと `README.md` / `README-WINDOWS.md` / `tsuzuri.example.toml` を配置 |
| バージョン | `Cargo.toml` の workspace version を渡す。NSIS の `VIProductVersion` は `x.y.z.0` |

補足:
- インストーラ本体は 32-bit スタブ（Unicode）で x64 専用。`SetRegView 64` で HKLM を
  64-bit ビューに対して読み書きし、64-bit `regsvr32.exe` は `$WINDIR\Sysnative\regsvr32.exe`
  経由で呼ぶ（`x64.nsh` の `${RunningX64}` で x64 を確認し、非 x64 では中断）。
  これは NSIS の Windows 版で amd64 スタブが同梱されない環境があるため。
- 登録解除はアップグレード時に必ず一度行うが、旧 DLL が未登録でも失敗は無視して続行する。
  **新 DLL の登録が失敗した場合はインストールを中止**し、メッセージを出す。
- アンインストールは `uninstall.exe /S` でサイレント実行可能。
- 他ユーザーはプログラムと TSF 登録を共有するが、設定・学習辞書・ショートカットは
  インストールしたユーザーのもの。README-WINDOWS.md に手動での設定方法を記載。

### TSF / COM 登録

`tsuzuri_tsf.dll` は `ITfTextInputProcessor` / `ITfKeyEventSink` / `ITfCompositionSink` /
`ITfEditSession` を実装し、`DllRegisterServer` / `DllUnregisterServer` を持ちます。
インストーラは 64-bit `regsvr32 /s`（登録）と `/u /s`（解除）を呼び、CI は以下を確認します:

- 登録: `HKLM\SOFTWARE\Classes\CLSID\{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}\InprocServer32`
  の既定値がインストール済み DLL を指すこと、`ThreadingModel = Apartment`、
  `HKLM\SOFTWARE\Microsoft\CTF\TIP\{CLSID}` と言語プロファイル
  `{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}` が存在すること。
- 解除: 上記 CLSID / TIP キーが消えること。

TSF の実際の入力動作（T-01〜T-08）は入力試験の担当で、本 CI は登録・解除とアプリの
ビルド/スモークまでを扱う。

### モデルとライセンス

- モデルの重みは**同梱しない**。コードはエンドポイント URL・モデル名を既定値として持たず、
  ユーザーが `tsuzuri.toml` / 環境変数で別途起動したエンドポイントを指定する方針。
- jinen-v2・zenz-v3.2 は **CC BY-SA 4.0**。配布物にはその旨・ライセンス URL・
  再配布時の表示・継承条件を `NOTICES.txt` に明記し、インストーラのライセンスページにも出す。
- 最終モデル `zenz-v3.2-small-tsuzuri-typo`（フル微調整 full_c2、GGUF Q8_0、CC BY-SA 4.0）は
  private Release の資産として別配布する（インストーラには含めない）。出典・変更点・学習データ・
  評価値・対応するソースは `docs/MODEL_CARD.md` と `NOTICES.txt` に記載し、ライセンス全文
  `licenses/CC-BY-SA-4.0.txt` と学習スクリプト・full 微調整設定のソース tarball も Release に添付する。
  private Release の資産は認証なしにダウンロードできない。
- リポジトリの LICENSE ファイルは `LICENSE-MIT` / `LICENSE-APACHE`（MIT OR Apache-2.0）を
  ルートに配置済み。
- 将来モデルをバンドルする場合は、モデル本体と CC BY-SA 4.0 の全文・出典（モデル名・作者・
  取得元・版）を追加し、`NOTICES.txt` と `docs/MODEL_CARD.md` を更新すること。

## ローカルでの確認（Windows、管理者権限）

```powershell
cargo test --workspace --locked
cargo build --release --locked -p tsuzuri-win -p tsuzuri-tsf
.\target\release\tsuzuri-win.exe --help
.\packaging\windows\build-installer.ps1 -Version 0.1.0
.\packaging\windows\test-installer.ps1 -SetupPath .\dist\Tsuzuri-Setup-0.1.0.exe
```

## 検証状況

| 項目 | 状態 |
|---|---|
| Linux 単体試験（`cargo test --workspace --locked`） | 実施・成功（使い捨て Pod） |
| Windows 向けクロスビルド（exe + TSF DLL、`x86_64-pc-windows-gnu`） | 実施・成功（使い捨て Pod） |
| NSIS スクリプトのコンパイル（Linux 版 makensis 3.11、64-bit target） | 実施・成功（使い捨て Pod） |
| Windows 実機での単体試験 | CI で実施（`windows-latest`） |
| TSF DLL の `regsvr32` 登録/解除 | CI で実施（`windows-latest`） |
| インストーラの実機テスト（install/upgrade/uninstall） | CI で実施（`windows-latest`） |
| T-01〜T-08 の Windows 実機入力試験 | 入力試験担当。未実施（`docs/TESTS.md`） |
