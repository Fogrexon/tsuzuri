# Tsuzuri Windows インストーラ

このファイルはインストーラが配置する配布物向けの説明です。開発・ビルド手順は
`packaging/windows/README.md`（リポジトリ内）を参照してください。

対象: Windows 11 x64。インストールには**管理者権限**が必要です（TSF TIP の COM 登録と
`%ProgramFiles%` への配置のため）。

## SmartScreen の警告について

このインストーラと実行ファイルには**コード署名がありません**。ダウンロード直後に実行すると
「Windows によって PC が保護されました」という SmartScreen の警告が表示されることがあります。
内容を確認のうえ「詳細情報」→「実行」で続行してください。署名は今後の課題です。

## インストールされるもの

| 種類 | 場所 |
|---|---|
| 常駐フック | `%ProgramFiles%\Tsuzuri\tsuzuri-win.exe` |
| TSF TIP DLL | `%ProgramFiles%\Tsuzuri\tsuzuri_tsf.dll`（使用中で上書きできない場合は `tsuzuri_tsf-<version>.dll` などの別名。登録先は `HKLM\Software\Tsuzuri\TsfDll`） |
| llama.cpp サイドカー | `%ProgramFiles%\Tsuzuri\llama-server.exe` と必要な DLL（ggml / llama / mtmd / libomp / VC++ ランタイム） |
| モデル | `%ProgramFiles%\Tsuzuri\models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` |
| ユーザー設定 | `%APPDATA%\tsuzuri\tsuzuri.toml` |
| 学習辞書 | `%APPDATA%\tsuzuri\learning.json` |
| ドキュメント・ライセンス | `%ProgramFiles%\Tsuzuri\NOTICES.txt`、`MODEL_CARD.md`、`LICENSE-*.txt`、`README*.md` |

- プログラム・TSF 登録・llama.cpp・モデルはマシン単位、ユーザー設定・学習辞書・
  スタートメニューのショートカットはインストールを実行したユーザー単位です。
- スタートメニューに `Tsuzuri` ショートカットを作成します。このショートカットは
  `--config "%APPDATA%\tsuzuri\tsuzuri.toml"` 付きで起動します。
- インストール時に 64-bit `regsvr32 /s` で `tsuzuri_tsf.dll` を登録します
  （COM CLSID と日本語の TSF 言語プロファイル）。入力方式の一覧に `Tsuzuri` が現れます。
- 自動起動（スタートアップ登録）は行いません。必要な場合はショートカットを
  `shell:startup` に置くか、タスク スケジューラに登録してください。
- 別の Windows ユーザーも使う場合は、そのユーザーの `%APPDATA%\tsuzuri\tsuzuri.toml` を
  用意してください（`tsuzuri-win.exe --settings` で保存するか、`tsuzuri.example.toml` を
  コピーして同梱パスを設定）。プログラム・TSF 登録・モデルは共有されます。

## 初回の設定（自動生成）

初回インストール時、`%APPDATA%\tsuzuri\tsuzuri.toml` が無ければ、同梱のローカル
サイドカーを使う設定を自動で作成します（既存の設定ファイルがある場合は上書きしません）。

```toml
[engine]
model = "zenz-v3.2-small-tsuzuri-typo"
prompt_format = "jinen_zenz"
endpoint = "http://127.0.0.1:18080"
timeout_ms = 30000

[sidecar]
enabled = true
binary_path = '<インストール先>\llama-server.exe'
model_path = '<インストール先>\models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf'
model_sha256 = "6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04"
host = "127.0.0.1"
port = 18080
extra_args = ["--ctx-size", "512", "--metrics", "--no-webui", "-t", "4"]
startup_timeout_ms = 120000
```

- `tsuzuri-win.exe` を起動すると、同梱の `llama-server.exe` がモデルを読み込んで
  `127.0.0.1:18080` で待ち受けます。設定なしで `nihongo` →「日本語」などの変換ができます。
- モデルはインストーラに同梱されているため、別途ダウンロードする必要はありません。
- リモートの OpenAI 互換エンドポイントを使う場合は、設定画面（トレイアイコン →
  設定、または `tsuzuri-win.exe --settings`）で endpoint / model を変更してください。
- ポート 18080 が他のアプリに使われている場合は、設定画面で別ポートに変更してください。
- 管理者権限で昇格したユーザーと、実際に使うユーザーが異なる場合、初回設定は
  昇格したユーザーの `%APPDATA%` に作成されます。その場合は利用するユーザーで
  `tsuzuri-win.exe --settings` を実行して保存し直してください。

## モデルについて

同梱モデルは `zenz-v3.2-small-tsuzuri-typo`（フル微調整 `full_c2`、GGUF Q8_0）です。
ベースは Keita Miwa 氏の zenz-v3.2-small（CC BY-SA 4.0）で、全パラメータのフル微調整と
GGUF Q8_0 化を行った派生モデルです（ローマ字タイポ修復）。本派生モデルも **CC BY-SA 4.0**
で提供されます。利用・再配布時はクレジット・変更の明示・ShareAlike の条件に従ってください。
出典・変更点・学習データ・評価値・対応するソースは同梱の `NOTICES.txt`・`MODEL_CARD.md`・
`LICENSE-CC-BY-SA-4.0.txt` を参照してください。

同梱の `llama-server.exe` は llama.cpp **b13712**（MIT、`LICENSE-llama.cpp-MIT.txt`）の
公式 Windows CPU x64 ビルドです。`libomp.dll`（LLVM OpenMP、Apache-2.0 with LLVM Exceptions、
`LICENSE-LLVM-OpenMP.txt`）と Microsoft VC++ ランタイム DLL（`msvcp140.dll` /
`vcruntime140.dll` / `vcruntime140_1.dll`）も同梱します。詳細は `NOTICES.txt` を参照してください。

## 動作の目安（CPU ランナーの実測）

GPU のない GitHub Actions `windows-latest`（4 vCPU）での実測です。GPU のある実機ではより速く
なる想定ですが、実機での GPU 計測は未実施です。

- `nihongo` →「日本語」、`ashita` →「明日」: アプリの Enter→確定まで 約 176〜477ms
- 30 字の読み（タイポ 1 個）: llama-server の応答 p50 約 281ms / p95 約 384ms（`-t 4`）
- 30 字の p95 300ms 以内という目標は、GPU なしの 4 vCPU ランナーでは未達です。
  詳しい実測と選定理由は `packaging/windows/LLAMA_BUILD.md`（リポジトリ内）を参照してください。

## アップグレード

- 新しいインストーラを実行すると、同じ場所へプログラム・llama.cpp・モデルを上書きし、
  TSF DLL を登録解除 → 新しい DLL を配置 → 再登録します。
- `%APPDATA%\tsuzuri\tsuzuri.toml` と `learning.json` は保持されます。
- v0.2.0 以前からアップグレードした場合、既存の `tsuzuri.toml`（例のコピーで endpoint / model が空のまま）は
  上書きされません。同梱モデルを使うには、設定画面でサイドカーを有効にして保存するか、
  `%APPDATA%\tsuzuri\tsuzuri.toml` を削除してからインストーラを再実行して自動生成させてください。
- 実行中の `tsuzuri-win.exe` と `llama-server.exe` は終了してからインストーラを実行してください
  （モデルや exe の差し替えのため）。
- TSF TIP の DLL（`tsuzuri_tsf*.dll`）は explorer.exe や各アプリにロードされていることがあります。
  ロード中は同じファイルを上書きできないため、インストーラは新しい DLL を
  `tsuzuri_tsf-<version>.dll` のような別名で配置し、TSF の登録（`HKLM\Software\Tsuzuri\TsfDll`）を
  新しいファイルに切り替えます。**再起動は不要**で、新しく起動するアプリからは新しい DLL が
  使われます（既に起動中のアプリは再起動後に切り替わります）。古い DLL は再起動時に削除されます。
- TSF を使っているアプリ（メモ帳・ブラウザ等）は終了していなくてもアップグレードできます。

## アンインストール

- Windows の「設定 → アプリ → Tsuzuri」または管理者権限の
  `%ProgramFiles%\Tsuzuri\uninstall.exe` から削除できます（サイレント実行は `uninstall.exe /S`）。
- TSF の登録を解除（64-bit `regsvr32 /u /s`）し、プログラム・llama.cpp・モデル・
  ドキュメント、スタートメニューのショートカット、マシン側の登録情報を削除します。
- TSF TIP の DLL（`tsuzuri_tsf*.dll`）が explorer.exe や他アプリにロードされている場合、
  そのファイルはすぐには削除できません。この場合は削除を再起動時に予約し、
  「使用中のファイル（tsuzuri_tsf*.dll や vcruntime140.dll など）は再起動後に削除されます」と
  表示します（サイレント実行ではダイアログを出さず、自動再起動もしません）。インストール先に
  残るのは、ロックされた `tsuzuri_tsf*.dll` とその依存（`vcruntime140.dll` など）だけで、
  再起動すると消えます。
- **ユーザー設定と学習辞書（`%APPDATA%\tsuzuri`）は自動では削除しません。**
  完全に削除したい場合は `%APPDATA%\tsuzuri` を手動で削除してください。

## 手動での TSF 登録・解除（管理者コマンドプロンプト）

```cmd
rem 登録されている TSF DLL の実パスを確認する
reg query "HKLM\Software\Tsuzuri" /v TsfDll
rem 表示されたパスを指定して登録・解除する（例: %ProgramFiles%\Tsuzuri\tsuzuri_tsf-0.3.1.dll）
regsvr32 "<上で表示されたパス>"
regsvr32 /u "<上で表示されたパス>"
```

## 現在の制限

- `tsuzuri-win.exe` はコンソールウィンドウを開いて常駐します。
- インストーラと実行ファイルは未署名です（SmartScreen 警告）。
- TSF TIP の実機入力検証（`docs/TESTS.md`）は進行中です。TSF 側の表示属性・候補ウィンドウ
  連携は未実装です。
