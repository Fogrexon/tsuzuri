# Windows パッケージング / CI

Tsuzuri の Windows 向け成果物と GitHub Actions CI の手順・設計メモです。
ユーザー向けの説明は [README-WINDOWS.md](README-WINDOWS.md)、ライセンス表記は
[NOTICES.txt](NOTICES.txt) にあります。

## 生成物

| ファイル | 内容 |
|---|---|
| `target/release/tsuzuri-win.exe` | `tsuzuri-win`（Phase 1 低レベルキーボードフック） |
| `dist/Tsuzuri-Setup-<version>.exe` | NSIS インストーラ |
| `dist/tsuzuri-win.exe` | インストーラに同梱したものと同じ exe |
| `dist/SHA256SUMS.txt` | 上記 2 ファイルの SHA-256 |

## CI ワークフロー

`.github/workflows/ci.yml`（このファイルとは別）:

| トリガ | 実行内容 |
|---|---|
| 任意ブランチの push / pull_request | Linux 単体試験、Windows 単体試験、NSIS インストーラのビルドと実機テスト |
| タグ push `v*` | 上記に加えて、タグが `Cargo.toml` の version と一致することを確認し、private GitHub Release に生成物を添付 |
| `workflow_dispatch` | 手動実行（Release ジョブはタグ ref のときだけ） |

- 権限は既定 `contents: read`。Release ジョブだけ `contents: write`。
- 認証は `${{ github.token }}` のみ。Personal token や追加 Secrets は使わない。
- `concurrency` で同一 ref の重複実行を抑止（タグはキャンセルしない）。
- 既存の `.github/workflows/keydrop.yml`（`workflow_dispatch` 専用のキー取りこぼし試験）は
  変更せず、CI からも呼ばない。T-01〜T-08 の Windows 実機試験は入力試験の担当。

### ビルドターゲット: `windows-latest` ネイティブ MSVC を採用

`x86_64-pc-windows-msvc` を GitHub Actions の `windows-latest` 上でビルドします。

理由:
1. 単体試験とインストーラの実機テスト（サイレント導入→ショートカット確認→上書きアップグレード→
   アンインストール）を**同じ Windows ランナー**で実行できる。Linux クロスビルドでは
   インストーラの実行・レジストリ・スタートメニューを確認できない。
2. MSVC は Windows の Rust 既定ターゲットで、GNU 版のような mingw ランタイム DLL の
   同梱・配布を考えなくてよい（`windows-sys` のみ使用で追加の外部 DLL は不要）。
3. Linux 側は単体試験専用にし、Windows 固有コード（`#[cfg(windows)]`）を実際にコンパイル・
   試験できる。

補足: 開発機（Linux）では `x86_64-pc-windows-gnu` へのクロスビルドと NSIS のコンパイルが
できることを使い捨て Pod で確認済み（下の「検証状況」）。クロスビルドは Linux 上の
手元チェック用で、CI の配布物は MSVC 版。

### NSIS の入手

`windows-latest` に `makensis` が無ければ `choco install nsis -y --no-progress` で導入します。
導入後は `makensis -VERSION` を実行し、失敗すればワークフローを失敗させます。

## インストーラ設計

スクリプト: [tsuzuri.nsi](tsuzuri.nsi)（Unicode、NSIS 3.x）。
ビルド: `packaging\windows\build-installer.ps1 -Version <x.y.z>`。
実機テスト: `packaging\windows\test-installer.ps1 -SetupPath <Tsuzuri-Setup-x.y.z.exe>`。

| 項目 | 決定 |
|---|---|
| インストール方式 | ユーザー単位（`RequestExecutionLevel user`、UAC 不要） |
| プログラム置き場 | `%LOCALAPPDATA%\Programs\Tsuzuri` |
| ユーザー設定 | `%APPDATA%\tsuzuri\tsuzuri.toml`。初回のみ `tsuzuri.example.toml` から作成。既存は上書きしない |
| 学習辞書 | `%APPDATA%\tsuzuri\learning.json`（コード側の既定のまま） |
| スタートメニュー | `Tsuzuri.lnk`。`--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動 |
| 自動起動 | 行わない（必要ならユーザーがスタートアップへ登録） |
| アップグレード | 同じ場所へ上書き。`InstallDirRegKey` で前回の場所を既定にする。設定・学習辞書は保持 |
| アンインストール | exe・同梱ファイル・ショートカット・HKCU の登録情報を削除。`%APPDATA%\tsuzuri` は**残す** |
| ライセンス | インストーラのライセンスページに `NOTICES.txt` を表示し、同ファイルと `README.md` / `README-WINDOWS.md` を配置 |
| バージョン | `Cargo.toml` の workspace version を渡す。NSIS の `VIProductVersion` は `x.y.z.0` |

### モデルとライセンス

- モデルの重みは**同梱しない**。コードはエンドポイント URL・モデル名を既定値として持たず、
  ユーザーが `tsuzuri.toml` / 環境変数で別途起動したエンドポイントを指定する方針。
- jinen-v2・zenz-v3.2 は **CC BY-SA 4.0**。配布物にはその旨・ライセンス URL・
  再配布時の表示・継承条件を `NOTICES.txt` に明記し、インストーラのライセンスページにも出す。
- 将来モデルをバンドルする場合は、モデル本体と CC BY-SA 4.0 の全文・出典（モデル名・作者・
  取得元・版）を追加し、`NOTICES.txt` を更新すること。
- リポジトリ自体の LICENSE ファイルは現状未配置（`Cargo.toml` の `MIT OR Apache-2.0` 宣言のみ）。
  配布開始前に LICENSE ファイルを置くかを入力指揮側で決めてほしい。

### TSF / COM 登録

現在同梱するのは `tsuzuri-win.exe`（`WH_KEYBOARD_LL` + `SendInput`）のみで、
`crates/tsuzuri-tsf` は予約 crate。TSF TIP の COM in-proc DLL は未実装のため、
`regsvr32` による登録・解除はインストーラに含めていない。TSF DLL が実装されたら、
インストーラに登録/解除（`regsvr32 /s` 相当、アンインストール時の解除、アップグレード時の
DLL 差し替え前のアンロード）を追加する。

## ローカルでの確認（Windows）

```powershell
cargo test --workspace --locked
cargo build --release --locked -p tsuzuri-win
.\target\release\tsuzuri-win.exe --help
.\packaging\windows\build-installer.ps1 -Version 0.1.0
.\packaging\windows\test-installer.ps1 -SetupPath .\dist\Tsuzuri-Setup-0.1.0.exe
```

## 検証状況

| 項目 | 状態 |
|---|---|
| Linux 単体試験（`cargo test --workspace --locked`） | 実施・成功（使い捨て Pod、2026-12-24） |
| Windows 向けクロスビルド（`x86_64-pc-windows-gnu`） | 実施・成功（使い捨て Pod） |
| NSIS スクリプトのコンパイル（Linux 版 makensis 3.11） | 実施（使い捨て Pod） |
| Windows 実機での単体試験 | CI で実施（`windows-latest`） |
| インストーラの実機テスト（install/upgrade/uninstall） | CI で実施（`windows-latest`） |
| T-01〜T-08 の Windows 実機入力試験 | 入力試験担当。未実施（`docs/TESTS.md`） |
| TSF COM DLL 登録 | 未実装のため対象外 |
