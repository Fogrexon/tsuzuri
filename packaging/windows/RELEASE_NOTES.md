## インストール（Windows 11 x64・管理者権限）

1. `Tsuzuri-Setup-<version>.exe` を実行します（private Release のため、ダウンロードには
   GitHub の認証が必要です）。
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
- `MODEL_CARD.md` / `NOTICES.txt` / `LICENSE-MIT` / `LICENSE-APACHE` / `LICENSE-CC-BY-SA-4.0.txt`
- `tsuzuri-zenz-finetune-source-20261225.tar.gz`（モデルの対応ソース）
- `SHA256SUMS.txt`（上記すべての SHA-256）

v0.3.0 以降、モデルはインストーラに同梱するため単体の GGUF 資産は添付しません
（v0.2.0 の Release には従来の単体 GGUF が残っています）。
private Release の資産は認証なしではダウンロードできません。サイドカーの
`model_download_url` / `TSUZURI_SIDECAR_MODEL_URL` は設定できますが認証ヘッダーには
未対応です。公開ホスティングは行いません。
