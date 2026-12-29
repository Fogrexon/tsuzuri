## v0.3.4 の変更点（2026-12-29）

- **英単語をそのまま英字で入力**: 英単語辞書（約 63,849 語＋IT/ブランド 168 語）による英字候補を追加しました。ローマ字変換せず英字のまま候補に出し、`F10` で即時に英字確定できます。設定 `[input] english_candidates`（既定 `true`）で有効/無効を切り替えられます。
- **入力に反応しない不具合を修正（v0.3.2）**: IME 競合判定を前景の実際の状態ベースに修正し、IMM のタイムアウト時に同一フォーカスのキャッシュ状態を保持するフォールバックを追加しました。

## v0.3.3 の変更点（2026-12-28）

- **設定画面にバージョンを表示**: 設定ウィンドウのタイトルと上部ラベルに現在のバージョン（v0.3.3）を表示します。
- **更新ステータスに現在版と最新版**: 設定画面の更新ステータスで現在のバージョンと最新のバージョンを確認できます。
- **トレイにバージョンを表示**: トレイのツールチップとメニューに現在のバージョンを表示します。

## v0.3.2 の変更点（2026-12-27）

- **前文の復唱バグを修正**: 左文脈の内部蓄積を廃止し、`[engine] use_left_context` の既定を `false` にしました（左文脈なし学習モデルで前の文を復唱する問題を防止）。左文脈付きモデルを使う場合のみ `use_left_context = true` を指定します（TSF ではフォームの文脈を読みます）。
- **未確定の破棄**: マウスクリック、編集・移動キー、フォーカス変更で未確定の構成と左文脈を破棄します。
- **T-18 を追加**: 連続文の非復唱 E2E（低レベルフック＋TSF、実モデル）。

## v0.3.1 の変更点（2026-12-27）

- **外部 IME / TSF との競合を防止**: TSF TIP や MS-IME が有効な間は、低レベルフックが入力を横取りせずパススルーします。
- **二重入力・フォーカス移動の修正**: フォーカスやコンテキストが変わったら構成をリセットします。TSF 側もフォーカス喪失時に composition をクリアします。
- **変換中の Backspace**: `Converting` 中はかなを 1 文字削除します（フォーカス変更でリセット）。
- **TSF DLL のロック対策**: ロード中の `tsuzuri_tsf.dll` は別名（`tsuzuri_tsf-<version>.dll`）で配置して再登録し、再起動なしで新しく起動するアプリから新しい DLL を使います。登録実パスは `HKLM\Software\Tsuzuri\TsfDll` に記録。旧 DLL は再起動時に削除されます。アンインストール時はロックされた TSF DLL と VC ランタイム DLL を再起動時削除予約にします。
- **自動更新を追加**: トレイ / 設定画面から Ed25519 署名付き `latest.json` を検証して更新を適用できます（自動確認・手動適用・ロールバック対応）。
- **自動更新のロールバック修正**: TSF DLL の実パス解決、ロック時の別名退避（`tsuzuri_tsf-rollback-<n>.dll`）、`InprocServer32` / SHA-256 のヘルスチェックに対応しました。

## インストール（Windows 11 x64・管理者権限）

1. [Releases](https://github.com/Fogrexon/tsuzuri/releases/latest) から
   `Tsuzuri-Setup-<version>.exe` をダウンロードして実行します（認証不要）。
2. このインストーラは**自己完結**です。`tsuzuri-win.exe`、`tsuzuri_tsf.dll`、
   `llama-server.exe`（llama.cpp b13712 公式 Windows CPU x64 ビルド）と必要な DLL、
   VC++ ランタイム DLL、モデル `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` を同梱します。
3. 初回インストール時に、同梱の `llama-server.exe` とモデルを指す
   `%APPDATA%\tsuzuri\tsuzuri.toml` を生成します（既存の設定は上書きしません）。
   設定なしで `nihongo` →「日本語」などの変換ができます。
4. インストーラと実行ファイルは**未署名**のため、SmartScreen の警告が出ることがあります。
   「詳細情報」→「実行」で続行してください。

詳細は `README-WINDOWS.md`（インストール後に `%ProgramFiles%\Tsuzuri` にも配置）を参照してください。

## 同梱モデル

- 名前: `zenz-v3.2-small-tsuzuri-typo`（フル微調整 `full_c2`、GGUF Q8_0、98,973,216 bytes）
- SHA-256: `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`
- ベース: [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small)（Keita Miwa / Miwa-Keita、CC BY-SA 4.0）
- 変更点: 全 90,450,432 パラメータのフル微調整（LoRA ではない。base → big 396,448 対 × 1 epoch lr 8e-5 → cont 298,574 対 × 1 epoch lr 6e-5 → cont 298,574 対 × 1 epoch lr 4e-5 = `full_c2`）→ マージ → GGUF Q8_0 量子化。目的はローマ字タイポ修復。
- 評価（held-out 200 文、Q8_0、temperature 0）: clean CER **1.32%** / typo1 **5.37%** / typo2 **10.87%** / typo10 **26.14%**、p95 30字 clean **18.9ms** / typo1 **20.4ms**
- 学習データ: [zenz-v2.5-dataset](https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset)（`train_wikipedia.jsonl` CC BY-SA 4.0、`train_llm-jp-corpus-v3.jsonl` ODC-BY 1.0 / Common Crawl ToU）
- ライセンス: **CC BY-SA 4.0**（派生モデルも同ライセンス。クレジット・変更明示・ShareAlike が必要。Tsuzuri 本体の MIT/Apache-2.0 は適用されない）。全文は `LICENSE-CC-BY-SA-4.0.txt` とインストール先の `%ProgramFiles%\Tsuzuri\LICENSE-CC-BY-SA-4.0.txt`。
- 詳細: `MODEL_CARD.md` / `NOTICES.txt`
- 対応するソース: `tsuzuri-zenz-finetune-source-20261225.tar.gz`（学習・データ生成スクリプト、full 微調整の設定・ログ、評価結果）

## 同梱コンポーネントとライセンス

- Tsuzuri 本体コード: MIT OR Apache-2.0（`LICENSE-MIT` / `LICENSE-APACHE`）
- llama.cpp b13712（CPU x64 公式ビルド、`llama-server.exe` と DLL）: MIT（`LICENSE-llama.cpp-MIT.txt`）
- LLVM OpenMP ランタイム（`libomp.dll`）: Apache-2.0 with LLVM Exceptions（`LICENSE-LLVM-OpenMP.txt`）
- Microsoft VC++ ランタイム DLL（`msvcp140.dll` / `vcruntime140.dll` / `vcruntime140_1.dll`）: Microsoft の再配布条項に従う

## Release 資産

- `Tsuzuri-Setup-<version>.exe`（モデル・llama.cpp 同梱のインストーラ）
- `tsuzuri-win.exe` / `tsuzuri_tsf.dll`（単体コピー）
- `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`（単体モデル。インストーラ同梱と同じもの）
- `MODEL_CARD.md` / `NOTICES.txt` / `LICENSE-MIT` / `LICENSE-APACHE` / `LICENSE-CC-BY-SA-4.0.txt`
- `LICENSE-llama.cpp-MIT.txt` / `LICENSE-LLVM-OpenMP.txt`
- `tsuzuri-zenz-finetune-source-20261225.tar.gz`（モデルの対応ソース）
- `latest.json` / `latest.json.sig`（自動更新マニフェストと Ed25519 署名）
- `SHA256SUMS.txt`（上記すべての SHA-256）

モデルはインストーラに同梱するほか、Release の単体資産としても添付します（認証不要）。
`model_download_url` には
`https://github.com/Fogrexon/tsuzuri/releases/latest/download/zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`
を設定できます。

## 自動更新

各 Release に `latest.json`（`version`, `notes`, `pub_date`,
`windows-x86_64: {url, sha256, size, signature}`）と `latest.json.sig` を添付します。
署名は Ed25519、公開鍵は `packaging/updater/ed25519-public-key.txt`
（生 32 バイト base64: `kNkSLJQUf/n70yj7cNzMYWSJdo8NOb5wOurmVC7sYaY=`）。
マニフェスト URL は
`https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json`。
