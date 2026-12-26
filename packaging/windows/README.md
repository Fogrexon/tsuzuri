# Windows パッケージング / CI

Tsuzuri の Windows 向け成果物と GitHub Actions CI の手順・設計メモです。
ユーザー向けの説明は [README-WINDOWS.md](README-WINDOWS.md)、ライセンス表記は
[NOTICES.txt](NOTICES.txt)、同梱 llama.cpp の選定は [LLAMA_BUILD.md](LLAMA_BUILD.md) にあります。

## 生成物（v0.3.0 以降・自己完結インストーラ）

| ファイル | 内容 |
|---|---|
| `target/release/tsuzuri-win.exe` | `tsuzuri-win`（低レベルキーボードフック＋トレイ＋設定画面） |
| `target/release/tsuzuri_tsf.dll` | `tsuzuri-tsf`（TSF TIP COM in-proc DLL） |
| `dist/Tsuzuri-Setup-<version>.exe` | NSIS インストーラ。exe / TSF DLL / llama.cpp CPU ビルド / モデル / ライセンス類を同梱 |
| `dist/latest.json` / `latest.json.sig` | 自動更新マニフェスト（version, notes, pub_date, windows-x86_64: {url, sha256, size, signature}）と Ed25519 署名 |
| `dist/tsuzuri-win.exe` | リリース添付用の exe |
| `dist/tsuzuri_tsf.dll` | リリース添付用の DLL |
| `dist/MODEL_CARD.md` / `NOTICES.txt` / `LICENSE-*.txt` | モデル・サードパーティの表記とライセンス全文 |
| `dist/tsuzuri-zenz-finetune-source-20261225.tar.gz` | モデルの対応ソース（学習・データ生成スクリプト、full 微調整設定、評価結果） |
| `dist/zenv...gguf` | 単体モデル（`model_download_url` の直リンク用。インストーラ同梱と同じ） |
| `dist/latest.json` / `latest.json.sig` | 自動更新マニフェストと Ed25519 署名 |
| `dist/SHA256SUMS.txt` | 上記すべての SHA-256 |

**Release 資産の方針**: モデルは v0.3.0 以降のインストーラに同梱し、同じ GGUF を
公開 Release の単体資産としても添付する（`model_download_url` の直リンク用・認証不要）。
ライセンス・モデルカード・対応ソース tarball も Release に添付する。

## CI ワークフロー

`.github/workflows/ci.yml`:

| トリガ | 実行内容 |
|---|---|
| 任意ブランチの push / pull_request | Linux 単体試験、Windows 単体試験、exe と TSF DLL のビルド、llama.cpp CPU ビルドとモデルの取得（SHA-256 検証）、NSIS インストーラのビルドと実機テスト |
| タグ push `v*` | 上記に加えて、タグが `Cargo.toml` の version と一致すること・インストーラが 100MB を超えること・SHA256SUMS を確認し、`latest.json` と Ed25519 署名を生成・検証して **公開 GitHub Release** に生成物を添付 |
| `workflow_dispatch` | 手動実行（Release ジョブはタグ ref のときだけ） |

- 権限は既定 `contents: read`。Release ジョブだけ `contents: write`。
- 認証は `${{ github.token }}` のみ。Personal token や追加 Secrets は使わない。
- `concurrency` で同一 ref の重複実行を抑止（タグはキャンセルしない）。
- 既存の `.github/workflows/keydrop.yml`（`workflow_dispatch` 専用のキー取りこぼし試験）は
  変更せず、CI からも呼ばない。Windows 実機入力試験は入力試験の担当。
- 自動更新の署名鍵は GitHub Actions のリポジトリ secret `TSUZURI_UPDATE_SIGNING_KEY`
  （Ed25519 PKCS#8 PEM）にのみ置く。CI は一時ファイルに書き出して `trap` で削除し、
  ログには出さない。公開鍵は `packaging/updater/ed25519-public-key.pem`（SPKI PEM）と
  `ed25519-public-key.txt`（生 32 バイト base64）をリポジトリに置く。形式と検証手順は
  [packaging/updater/README.md](../updater/README.md) を参照。
- 既存 Release に後からマニフェストを添付する場合は `.github/workflows/release-manifest.yml`
  （workflow_dispatch、`tag` を入力）を使う（v0.3.0 はこれで GGUF・latest.json・
  latest.json.sig・SHA256SUMS を追加した）。
- CI が取得する外部入力（すべて SHA-256 固定）:
  - llama.cpp b13712 `llama-b13712-bin-win-cpu-x64.zip`
    SHA-256 `6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a`
  - モデル `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` を v0.2.0 の Release から
    GitHub API（`${{ github.token }}`）で取得。SHA-256
    `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`
- Release 本文は `packaging/windows/RELEASE_NOTES.md` と GitHub の自動生成ノートから作る。

### ビルドターゲット: `windows-latest` ネイティブ MSVC を採用

`x86_64-pc-windows-msvc` を GitHub Actions の `windows-latest` 上でビルドします。

理由:
1. 単体試験、TSF DLL の `regsvr32` 登録・解除、インストーラの実機テスト（サイレント導入 →
   同梱物・設定確認 → 上書きアップグレード → アンインストール）を**同じ Windows
   ランナー**で実行できる。Linux クロスビルドではレジストリ・COM 登録・TSF プロファイルを
   確認できない。
2. MSVC は Windows の Rust 既定ターゲットで、GNU 版のような mingw ランタイム DLL の
   同梱・配布を考えなくてよい。
3. Linux 側は単体試験専用にし、Windows 固有コード（`#[cfg(windows)]`）を実際にコンパイル・
   試験できる。

補足: 開発機（Linux）では `x86_64-pc-windows-gnu` へのクロスビルドと NSIS のコンパイルが
できることを使い捨て Pod で確認済み。クロスビルドは Linux 上の手元チェック用で、
CI の配布物は MSVC 版。

### NSIS の入手

`windows-latest` に `makensis` が無ければ `choco install nsis -y --no-progress` で導入します。
NSIS 3.x（Unicode 対応）を使います。導入後は `makensis -VERSION` を実行し、
失敗すればワークフローを失敗させます。

## インストーラ設計

スクリプト: [tsuzuri.nsi](tsuzuri.nsi)（NSIS 3.x、Unicode、x64 専用）。
ビルド: `packaging\windows\build-installer.ps1 -Version <x.y.z> -LlamaDir <llama.cpp 展開先> -ModelGguf <gguf>`。
実機テスト: `packaging\windows\test-installer.ps1 -SetupPath <Tsuzuri-Setup-x.y.z.exe>`（管理者権限）。

| 項目 | 決定 |
|---|---|
| インストール方式 | **マシン単位**（`RequestExecutionLevel admin`、x64 専用）。TSF TIP の COM 登録と `%ProgramFiles%` への配置に管理者権限が必要なため |
| プログラム置き場 | `%ProgramFiles%\Tsuzuri` |
| 同梱物 | `tsuzuri-win.exe`、`tsuzuri_tsf.dll`、`llama-server.exe` と必要な DLL（`llama-*.dll`, `ggml*.dll`, `mtmd.dll`, `libomp.dll`, `ggml-cpu-*.dll`）、VC++ ランタイム DLL、`models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`、`NOTICES.txt`、`MODEL_CARD.md`、`LICENSE-*.txt`、`README*.md`、`tsuzuri.example.toml` |
| llama.cpp | b13712 公式 Windows **CPU x64** ビルド（理由・実測は [LLAMA_BUILD.md](LLAMA_BUILD.md)）。Vulkan ビルドは GPU なしランナーで Vulkan が使われず CPU と同等だったため採用しない |
| VC++ ランタイム | `msvcp140.dll` / `vcruntime140.dll` / `vcruntime140_1.dll`（存在すれば `msvcp140_1/2`・`concrt140` も）をビルド環境の `System32` から同梱（Microsoft の再配布条項に従う） |
| TSF DLL | `tsuzuri_tsf.dll` を同梱し、インストール時に 64-bit `regsvr32.exe /s` で登録（実パスは `HKLM\Software\Tsuzuri\TsfDll`）。**ロック対策**: TSF DLL は explorer.exe 等にロードされると上書き・削除できないため、旧 DLL を `/u /s` で解除したあと、`tsuzuri_tsf.dll` がロックされていれば `tsuzuri_tsf-<version>[-N].dll` に新しい DLL を置いて再登録する。ロックされた旧ファイルは `Delete /REBOOTOK` で再起動時に削除（NSIS の再起動フラグは `SetRebootFlag false` で消し、サイレント時に自動再起動しない）。アンインストールも同様に `/u /s` 後に全 `tsuzuri_tsf*.dll` を削除し、ロック分は再起動時削除を予約して画面に表示する |
| ユーザー設定 | インストールしたユーザーの `%APPDATA%\tsuzuri\tsuzuri.toml`。**初回のみ**、同梱の `llama-server.exe` とモデルの絶対パスを指す設定（`[engine]` model / `prompt_format = "jinen_zenz"` / `endpoint = "http://127.0.0.1:18080"`、`[sidecar]` enabled / binary_path / model_path / model_sha256 / port 18080 / extra_args）を生成する。既存の設定は上書きしない |
| 学習辞書 | 各ユーザーの `%APPDATA%\tsuzuri\learning.json`（コード側の既定のまま） |
| スタートメニュー | インストールしたユーザーの `Tsuzuri.lnk`。`--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動 |
| 自動起動 | 行わない（必要ならユーザーがスタートアップへ登録） |
| アップグレード | 同じ場所へ上書き。`InstallDirRegKey HKLM` で前回の場所を既定にする。モデルは `SetOverwrite ifnewer`（同じタイムスタンプならコピー省略）。設定・学習辞書は保持。実行中の exe / llama-server / TSF 使用アプリは事前に終了が必要（README に明記） |
| アンインストール | TSF 登録を解除し、同梱物（exe/DLL・llama.cpp・モデル・ドキュメント）・ショートカット・HKLM の登録情報を削除。`%APPDATA%\tsuzuri` は**残す** |
| ライセンス | インストーラのライセンスページに `NOTICES.txt` を表示し、`NOTICES.txt`・`MODEL_CARD.md`・`LICENSE-MIT.txt`・`LICENSE-APACHE.txt`・`LICENSE-CC-BY-SA-4.0.txt`・`LICENSE-llama.cpp-MIT.txt`・`LICENSE-LLVM-OpenMP.txt` を配置 |
| 署名 | なし（SmartScreen 警告が出る旨を README / README-WINDOWS に明記） |
| バージョン | `Cargo.toml` の workspace version を渡す。NSIS の `VIProductVersion` は `x.y.z.0` |

補足:
- インストーラ本体は 32-bit スタブ（Unicode）で x64 専用。`SetRegView 64` で HKLM を
  64-bit ビューに対して読み書きし、64-bit `regsvr32.exe` は `$WINDIR\Sysnative\regsvr32.exe`
  経由で呼ぶ（`x64.nsh` の `${RunningX64}` で x64 を確認し、非 x64 では中断）。
  これは NSIS の Windows 版で amd64 スタブが同梱されない環境があるため。
- 登録解除はアップグレード時に必ず一度行うが、旧 DLL が未登録でも失敗は無視して続行する。
  **新 DLL の登録が失敗した場合はインストールを中止**し、メッセージを出す（サイレント時は
  ダイアログを出さず終了コードのみ）。
- アップグレードで新しい DLL を別名にした場合、新しく起動するアプリは新しい DLL を使う。
  既に起動中のアプリ（explorer 等）は再起動後に切り替わる。再起動なしで TSF の登録は
  新 DLL に切り替わっている。
- アンインストール時、ロックされた `tsuzuri_tsf*.dll` とその依存（`vcruntime140.dll` /
  `msvcp140*.dll` など、TSF DLL が explorer.exe にロードされると一緒にロードされる）は
  インストール先に残り、再起動時に削除される（`PendingFileRenameOperations`）。
  削除はすべて `DeleteOrReboot` マクロ（Delete 失敗時は Delete /REBOOTOK）で行う。
- 初回設定の `binary_path` / `model_path` は TOML のリテラル文字列（単一引用符）で書く。
  インストール先に単一引用符が含まれる場合は手動で設定し直す必要がある。
- 初回設定は「インストーラを実行した（昇格した）ユーザー」の `%APPDATA%` に書かれる。
  別の管理者アカウントで昇格した場合、利用するユーザー側で `--settings` から保存し直す
  （README-WINDOWS に明記）。
- アンインストールは `uninstall.exe /S` でサイレント実行可能。
- 他ユーザーはプログラム・TSF 登録・llama.cpp・モデルを共有するが、設定・学習辞書・
  ショートカットはインストールしたユーザーのもの。

### TSF / COM 登録

`tsuzuri_tsf.dll` は `ITfTextInputProcessor` / `ITfKeyEventSink` / `ITfCompositionSink` /
`ITfEditSession` を実装し、`DllRegisterServer` / `DllUnregisterServer` を持ちます。
インストーラは 64-bit `regsvr32 /s`（登録）と `/u /s`（解除）を呼び、CI は以下を確認します:

- 登録: `HKLM\SOFTWARE\Classes\CLSID\{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}\InprocServer32`
  の既定値がインストール済み DLL を指すこと、`ThreadingModel = Apartment`、
  `HKLM\SOFTWARE\Microsoft\CTF\TIP\{CLSID}` と言語プロファイル
  `{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}` が存在すること。
- 解除: 上記 CLSID / TIP キーが消えること。

TSF の実際の入力動作（T-01〜T-09）は入力試験の担当で、本 CI は登録・解除とインストーラの
実機テストまでを扱う。

### モデルとライセンス

- 最終モデル `zenz-v3.2-small-tsuzuri-typo`（フル微調整 full_c2、GGUF Q8_0、98,973,216 bytes、
  SHA-256 `6cab4296...8e6b04`、CC BY-SA 4.0）を **v0.3.0 以降のインストーラに同梱**する。
  モデルの重みをアプリのコードに埋め込むのではなく、ファイルとして同梱し、初回設定で
  同梱の絶対パスを指定する（コード内にエンドポイント URL・モデル名の既定値は無いまま）。
- 出典・変更点・学習データ・評価値・対応ソースは `docs/MODEL_CARD.md` と `NOTICES.txt` に記載。
  ライセンス全文 `licenses/CC-BY-SA-4.0.txt` と学習スクリプトのソース tarball
  `packaging/models/tsuzuri-zenz-finetune-source-20261225.tar.gz` も Release に添付する。
- 同梱 llama.cpp は MIT（`licenses/llama.cpp-MIT.txt`）、`libomp.dll` は Apache-2.0 with
  LLVM Exceptions（`licenses/LLVM-OpenMP-Apache-2.0-with-LLVM-exceptions.txt`）、
  VC++ ランタイムは Microsoft の再配布条項に従う。`NOTICES.txt` に明記。
- リポジトリの LICENSE ファイルは `LICENSE-MIT` / `LICENSE-APACHE`（MIT OR Apache-2.0）を
  ルートに配置済み。
- モデル・llama.cpp のバージョンを上げるときは、`build-installer.ps1` の `ModelSha256` /
  CI の `env` の SHA-256 と tarball を更新し、`LLAMA_BUILD.md` に再計測結果を記録すること。

## ローカルでの確認（Windows、管理者権限）

```powershell
cargo test --workspace --locked
cargo build --release --locked -p tsuzuri-win -p tsuzuri-tsf
# llama.cpp b13712 CPU zip とモデル GGUF を用意してから:
.\packaging\windows\build-installer.ps1 -Version 0.3.0 `
  -LlamaDir <展開した llama-b13712-bin-win-cpu-x64 のディレクトリ> `
  -ModelGguf <zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf>
.\packaging\windows\test-installer.ps1 -SetupPath .\dist\Tsuzuri-Setup-0.3.0.exe
```

## 検証状況

| 項目 | 状態 |
|---|---|
| Linux 単体試験（`cargo test --workspace --locked`） | CI で実施（`ubuntu-latest`） |
| Windows 実機での単体試験 | CI で実施（`windows-latest`） |
| TSF DLL の `regsvr32` 登録/解除 | CI で実施（`windows-latest`） |
| インストーラの実機テスト（同梱物・初回設定・upgrade・uninstall） | CI で実施（`windows-latest`） |
| llama.cpp b13712 CPU/Vulkan の速度・変換実測 | 実施（`windows-latest`、run 51913535085 / 51914127968）。詳細は [LLAMA_BUILD.md](LLAMA_BUILD.md) |
| 30 字 p95 ≤300ms（GPU なしランナー） | **未達**（最良 383.9ms、p50 281.4ms） |
| GPU 実機での Vulkan / CPU 速度 | 未計測 |
| T-11 のアプリ E2E（CPU ビルド） | 実施（PASS 12 / FAIL 0 / SKIP 4、TSF パートは未指定のため SKIP） |
| 同梱インストーラでの T-11（設定なしで変換） | 入力試験が更新予定（W1191 でインストーラ情報を連携） |
| 公開リポジトリ化・公開 Release v0.3.0 の頒布 | W1196 で実施（認証なしダウンロードを curl で確認） |
| latest.json の Ed25519 署名生成・検証 | CI（release ジョブ / release-manifest）で実施 |
| T-01〜T-09 の Windows 実機入力試験 | 入力試験担当。`docs/TESTS.md` |
