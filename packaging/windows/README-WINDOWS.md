# Tsuzuri Windows インストーラ

このファイルはインストーラが配置する配布物向けの説明です。開発・ビルド手順は
`packaging/windows/README.md`（リポジトリ内）を参照してください。

対象: Windows 11 x64。インストールには**管理者権限**が必要です（TSF TIP の COM 登録を
マシン単位で行うため）。

## インストール先

| 種類 | 場所 |
|---|---|
| プログラム | `%ProgramFiles%\Tsuzuri` |
| 常駐フック | `%ProgramFiles%\Tsuzuri\tsuzuri-win.exe` |
| TSF TIP DLL | `%ProgramFiles%\Tsuzuri\tsuzuri_tsf.dll` |
| ユーザー設定 | `%APPDATA%\tsuzuri\tsuzuri.toml` |
| 学習辞書 | `%APPDATA%\tsuzuri\learning.json` |

- プログラムと TSF 登録はマシン単位、ユーザー設定・学習辞書・ショートカットは
  インストールを実行したユーザー単位です。
- 初回インストール時、`tsuzuri.example.toml` をコピーして
  `%APPDATA%\tsuzuri\tsuzuri.toml` を作ります。既に設定ファイルがある場合は上書きしません。
- スタートメニューに `Tsuzuri` ショートカットを作成します。このショートカットは
  `--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動します。
- インストール時に 64-bit `regsvr32 /s` で `tsuzuri_tsf.dll` を登録します
  （COM CLSID と日本語の TSF 言語プロファイル）。入力方式の一覧に `Tsuzuri` が現れます。
- 自動起動（スタートアップ登録）は行いません。必要な場合はショートカットを
  `shell:startup` に置くか、タスク スケジューラに登録してください。
- 別の Windows ユーザーも使う場合は、そのユーザーの `%APPDATA%\tsuzuri\tsuzuri.toml` を
  `tsuzuri.example.toml` から用意し、`tsuzuri-win.exe --config <path>` で起動してください
  （プログラムと TSF 登録は既にマシンに入っています）。

## モデルについて

モデルの重みは**同梱していません**。`tsuzuri.toml` の `endpoint` / `model` を設定するか、
環境変数 `TSUZURI_ENDPOINT` / `TSUZURI_MODEL` を設定して、別途起動した
OpenAI 互換エンドポイント（例: `llama-server`）に接続してください。
未設定の場合はオフラインの `FixedDummy` エンジンで動作します。

jinen-v2・zenz-v3.2 を利用・再配布する場合は CC BY-SA 4.0 の表示・継承条件に
従ってください。詳細は同梱の `NOTICES.txt` を参照してください。

Tsuzuri 用にフル微調整した最終モデル `zenz-v3.2-small-tsuzuri-typo`
（`zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`、98,973,216 bytes、
SHA-256 `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`、CC BY-SA 4.0）も
private Release の資産として別途配布しています（このインストーラには含まれません）。
ベースは Keita Miwa 氏の zenz-v3.2-small（CC BY-SA 4.0）で、全パラメータのフル微調整と
GGUF Q8_0 化を行った派生モデルです（タイポ修復、既定の推奨モデル）。
private Release の資産ダウンロードには GitHub の認証が必要です。利用・再配布時は
CC BY-SA 4.0 の表示・ShareAlike 条件に従ってください。出典・変更点・学習データ・
評価値・対応するソースは `NOTICES.txt` とリポジトリの `docs/MODEL_CARD.md` を参照してください。

## アップグレード

- 新しいインストーラを実行すると、同じ場所へプログラムを上書きし、TSF DLL を
  登録解除 → 差し替え → 再登録します。
- `%APPDATA%\tsuzuri\tsuzuri.toml` と `learning.json` は保持されます。
- **実行中の `tsuzuri-win.exe` と、TSF TIP を使っているアプリ（メモ帳・ブラウザ等）を
  すべて終了してから**インストーラを実行してください。DLL が使用中だと差し替えに失敗します。
  （アップグレード後にアプリを再起動してください。）

## アンインストール

- Windows の「設定 → アプリ → Tsuzuri」または管理者権限の
  `%ProgramFiles%\Tsuzuri\uninstall.exe` から削除できます（サイレント実行は `uninstall.exe /S`）。
- TSF の登録を解除（64-bit `regsvr32 /u /s`）し、プログラム、スタートメニューの
  ショートカット、マシン側の登録情報を削除します。
- **ユーザー設定と学習辞書（`%APPDATA%\tsuzuri`）は自動では削除しません。**
  完全に削除したい場合は `%APPDATA%\tsuzuri` を手動で削除してください。

## 手動での TSF 登録・解除（管理者コマンドプロンプト）

```cmd
regsvr32 "%ProgramFiles%\Tsuzuri\tsuzuri_tsf.dll"
regsvr32 /u "%ProgramFiles%\Tsuzuri\tsuzuri_tsf.dll"
```

## 現在の制限

- `tsuzuri-win.exe` はコンソールウィンドウを開いて常駐します。
- TSF TIP の実機入力検証（`docs/TESTS.md`）は進行中です。TSF 側の表示属性・候補ウィンドウ
  連携は未実装です。
