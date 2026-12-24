# Tsuzuri Windows インストーラ

このファイルはインストーラが配置する配布物向けの説明です。開発・ビルド手順は
`packaging/windows/README.md`（リポジトリ内）を参照してください。

## インストール先

| 種類 | 場所 |
|---|---|
| プログラム | `%LOCALAPPDATA%\Programs\Tsuzuri` |
| ユーザー設定 | `%APPDATA%\tsuzuri\tsuzuri.toml` |
| 学習辞書 | `%APPDATA%\tsuzuri\learning.json` |

- インストールは現在のユーザー単位です（管理者権限・UAC は不要）。
- 初回インストール時、`tsuzuri.example.toml` をコピーして
  `%APPDATA%\tsuzuri\tsuzuri.toml` を作ります。既に設定ファイルがある場合は上書きしません。
- スタートメニューに `Tsuzuri` ショートカットを作成します。このショートカットは
  `--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動します。
- 自動起動（スタートアップ登録）は行いません。必要な場合はショートカットを
  `shell:startup` に置くか、タスク スケジューラに登録してください。

## モデルについて

モデルの重みは**同梱していません**。`tsuzuri.toml` の `endpoint` / `model` を設定するか、
環境変数 `TSUZURI_ENDPOINT` / `TSUZURI_MODEL` を設定して、別途起動した
OpenAI 互換エンドポイント（例: `llama-server`）に接続してください。
未設定の場合はオフラインの `FixedDummy` エンジンで動作します。

jinen-v2・zenz-v3.2 を利用・再配布する場合は CC BY-SA 4.0 の表示・継承条件に
従ってください。詳細は同梱の `NOTICES.txt` を参照してください。

## アップグレード

- 新しいインストーラを実行すると、同じ場所へプログラムを上書きします。
- `%APPDATA%\tsuzuri\tsuzuri.toml` と `learning.json` は保持されます。
- **Tsuzuri を起動したままにせず、終了してから**インストーラを実行してください。

## アンインストール

- Windows の「設定 → アプリ → Tsuzuri」または `%LOCALAPPDATA%\Programs\Tsuzuri\uninstall.exe`
  から削除できます（サイレント実行は `uninstall.exe /S`）。
- プログラム、スタートメニューのショートカット、アンインストール登録情報を削除します。
- **ユーザー設定と学習辞書（`%APPDATA%\tsuzuri`）は自動では削除しません。**
  完全に削除したい場合は `%APPDATA%\tsuzuri` を手動で削除してください。

## 現在の制限

- このインストーラが入れるのは Phase 1 の `tsuzuri-win.exe`（低レベルキーボードフック）
  です。TSF TIP の COM in-proc DLL は未実装のため、`regsvr32` 等による TSF DLL 登録は
  行いません。
- `tsuzuri-win.exe` はコンソールウィンドウを開いて常駐します。
