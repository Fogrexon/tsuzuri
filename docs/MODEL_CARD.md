# モデルカード: `zenz-v3.2-small-tsuzuri-typo`

Tsuzuri 用に **zenz-v3.2-small** をフル微調整した派生モデル（ローマ字タイポ修復）です。
ライセンスは **CC BY-SA 4.0**（Creative Commons Attribution-ShareAlike 4.0 International）です。

- 状態: **最終採用モデル**（W1156 採用 / W1168 確定、2026-12-25）。構成名 **full_c2**。
- 既定モデル: 総指揮決定により、最も良い微調整モデルを Tsuzuri の既定（推奨）モデルとする。
  本モデルがそれに該当する。`jinen-v2-small` はフォールバック候補。
  （Tsuzuri のコードはモデル名をハードコードせず、`tsuzuri.toml` / 環境変数で指定する。）
- 配布: **v0.3.0 以降の Windows インストーラに同梱**して配布する
  （`%ProgramFiles%\Tsuzuri\models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`）。
  インストーラはリポジトリ `Fogrexon/tsuzuri` の **private GitHub Release** の資産。
  公開リポジトリ化・外部公開はしない。

## 配布資産

| 項目 | 値 |
|---|---|
| 資産名 | `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` |
| 形式 | GGUF（llama.cpp 用、Q8_0、GPT-2 12 層・768 hidden・12 heads・vocab 6000） |
| サイズ | 98,973,216 bytes |
| SHA-256 | `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04` |
| ライセンス | CC BY-SA 4.0（全文: `licenses/CC-BY-SA-4.0.txt`） |
| インストーラ同梱 | **あり（v0.3.0 以降）**。インストール先の `models\` に配置。単体の GGUF 資産は v0.3.0 以降の Release に添付しない |
| 単体資産 | v0.2.0 の private Release に `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` として添付済み（旧方式・残置） |

参考: マージ済み HF fp16 形式の派生モデル
`merged_full_c2/model.safetensors`（180,915,752 bytes, SHA-256
`b74c7913a53fd366bc602656dae2115e3b53ee7d6e093494c23866fefeee0369`）も
同じ派生モデルであり CC BY-SA 4.0 です（学習作業場所に保存。Release 資産には含めません）。

### 配布方法とダウンロード上の制約

v0.3.0 以降のインストーラはモデルを同梱するため、インストーラを入手すればモデルの
ダウンロードは不要です（インストーラ自体の入手には private リポジトリへのアクセスが必要）。
v0.2.0 以前の private Release の単体資産は **認証なしではダウンロードできません**
（GitHub のログインまたはリポジトリの読み取り権限が必要）。Tsuzuri のサイドカー自動
ダウンロードは `model_download_url` / `TSUZURI_SIDECAR_MODEL_URL` で URL を設定できますが、
認証ヘッダーを付与する機能はないため、private Release の URL を直接指定してもダウンロード
できません。認証付きで手動ダウンロードして `model_path` に置くか、承認された到達可能な場所に
ホスティングしてください（公開・ホスティングは総指揮/ユーザーの承認が必要）。
手動で配置した場合は `model_sha256` による SHA-256 検証を推奨します。

## ベースモデル（出典・クレジット）

- 名前: **zenz-v3.2-small**
- 作者: Keita Miwa（Miwa-Keita）
- 配布元: <https://huggingface.co/Miwa-Keita/zenz-v3.2-small>
- ライセンス: **CC BY-SA 4.0** <https://creativecommons.org/licenses/by-sa/4.0/>
- ベースモデル自体のベース: ku-nlp/gpt2-small-japanese-char（同じく CC BY-SA 4.0）
  <https://huggingface.co/ku-nlp/gpt2-small-japanese-char>

## 変更点（本派生モデル）

- **目的**: ローマ字タイポ由来のひらがな誤りを含む入力（DP 通過後の読み）から、
  正しいかな→漢字変換結果を得るためのタイポ修復。入出力は zenz 標準の
  `\uEE00` + カタカナ読み + `\uEE01` → 正解文 + `</s>`（id 3）。
- **方法**: ベースモデル zenz-v3.2-small の**全パラメータをフル微調整**（LoRA ではない）。
  学習可能パラメータ 90,450,432（全パラメータ）。LoRA 適用なし。
- **学習手順**（full_c2 = 採用モデル）:
  1. ベース → `train_tok_big.jsonl` 396,448 対 × 1 epoch（lr 8e-5、seed 48）→ `out_full`
  2. `out_full/merged_last` → `train_tok_cont.jsonl` 298,574 対 × 1 epoch（lr 6e-5、seed 49）→ `out_full_c`
  3. `out_full_c/merged_last` → `train_tok_cont.jsonl` 298,574 対 × 1 epoch（lr 4e-5、seed 50）→ `out_full_c2`（**採用**）
  共通設定: bs 64、cosine + warmup 3%、bf16 autocast、max_len 160、EOS=3。
  追加の cont 1 epoch（lr 3e-5、`full_c3`）は train CER 2.22% まで fit したが
  held-out typo1 5.78% に悪化（過学習）したため不採用。
- **量子化**: マージ済み HF fp16 を llama.cpp b13678 で GGUF に変換し Q8_0 に量子化。
  GGUF メタデータ: `general.architecture=gpt2`, `tokenizer.ggml.pre=gpt-2`,
  `eos_token_id=3`, `bos_token_id=2`, `padding_token_id=1`, `file_type=7 (Q8_0)`。

## 学習データ（出典・クレジット）

- データセット: **zenz-v2.5-dataset**（作者: Keita Miwa / Miwa-Keita）
  <https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset>
- 使用ファイル（取得スクリプトにより Hugging Face から取得）:
  - `train_wikipedia.jsonl`（日本語版 Wikipedia 2024-02 アーカイブ由来）— **CC BY-SA 4.0**
  - `train_llm-jp-corpus-v3.jsonl`（llm-jp-corpus-v3 の Common Crawl 由来部分）—
    **ODC-BY 1.0 および Common Crawl terms of use**（データセット README の記載に基づく）
- 素材: 72 区間（各 4MiB）の Wikipedia と 24 区間（各 4MiB）の llm-jp-corpus から合計
  724,987 行（重複排除後）。
- 学習対は上記の正解カナに `eval/typos.py` で合成タイポを注入して生成
  （正解かな→ローマ字→タイポ注入→DP 通過後かな→正解文）。
  最終モデルの学習に使った SFT 対は big 396,448 対（seed 20261225）と
  cont 298,574 対（seed 20261226, offset 398,900）の計 695,022 対。
- 評価用 200 文（`eval/eval.jsonl` とその注入版）は学習から除外し、
  完全一致・正規化一致・部分文字列でリーク検査済み。

## 評価

held-out 200 文、llama.cpp b13678、GGUF Q8_0、temperature 0、段階入力:

| 指標 | 値 |
|---|---|
| clean CER | **1.32%** |
| typo1 CER | **5.37%** |
| typo2 CER | **10.87%** |
| typo10 CER | **26.14%** |
| typo1 exact match | 57.0% |
| p95 20 字（clean / typo1） | 14.1ms / 15.6ms |
| p95 30 字（clean / typo1） | 18.9ms / 20.4ms |

ベースモデル（HF 公式 → Q8_0）: clean 1.68% / typo1 10.97% / typo2 19.68% / typo10 38.72%。
参考 jinen-v2-small: clean 1.19% / typo1 11.31%。
ベース比 typo1 −5.60pt。合格判定は clean ≤1.5% PASS / p95 30 字 ≤40ms PASS /
GGUF 動作 PASS / typo1 ≤5.0% は 5.37% で +0.37pt 未達だが、jinen との clean 差 0.13pt より
typo 改善が大きいため既定モデルに採用（総指揮決定）。

## ライセンスと ShareAlike

本派生モデル（GGUF とマージ済み HF fp16、および中間の微調整重み）は、ベースモデルと
学習データのライセンスに従い **CC BY-SA 4.0** で提供されます。CC BY-SA 4.0 の
ShareAlike 条件を満たすため、本派生モデルを配布・再配布する場合は:

1. 出典表示: ベースモデル名・作者（Keita Miwa）、配布 URL、ライセンス（CC BY-SA 4.0）を表示する。
2. 変更の明示: 本カードの「変更点」にあるフル微調整と GGUF Q8_0 量子化を明記する。
3. 継承: 派生モデルを改変・再配布する場合も CC BY-SA 4.0（または互換ライセンス）で提供する。
4. ライセンス全文: `licenses/CC-BY-SA-4.0.txt` を同梱または参照できるようにする。

Tsuzuri のソースコードのライセンス（MIT OR Apache-2.0）は本モデルには適用されません。

### 表示テンプレート

> 本モデル **zenz-v3.2-small-tsuzuri-typo** は、Keita Miwa 氏（Miwa-Keita）の
> [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small)（CC BY-SA 4.0）を
> ベースに、同氏の [zenz-v2.5-dataset](https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset)
> 由来の学習データから合成したタイポ修復対で、全パラメータをフル微調整した派生モデルです。
> 学習データのうち `train_wikipedia.jsonl` は CC BY-SA 4.0、`train_llm-jp-corpus-v3.jsonl` は
> ODC-BY 1.0 および Common Crawl terms of use に基づきます。
> 変更点: 全パラメータのフル微調整（ローマ字タイポ修復）と GGUF Q8_0 量子化。
> 本派生モデルも **CC BY-SA 4.0** で提供されます。

## 対応するソース（学習スクリプト・データ生成・full 微調整設定）

学習・データ生成・GGUF 変換・評価スクリプトと full 微調整の設定ログは、リポジトリの
`packaging/models/tsuzuri-zenz-finetune-source-20261225.tar.gz` に置き、Release 資産にも
同じ tarball を添付しています（作業場所は
`/home/fogrex/work/tsuzuri-bench/finetune/` と `eval/`）。主な内容:

- `setup_pod.sh` … 学習環境の構築（torch/transformers/peft、llama.cpp b13678）
- `patch_llama_convert.py` … zenz の BPE pre-tokenizer を llama.cpp 変換スクリプトで扱うパッチ
- `fetch_source.py` / `fetch_more.py` … ベースモデルとデータセット素材の取得
  （データ本体は再配布せず取得スクリプトのみ）
- `prepare_data.py` … タイポ注入・SFT 対生成・リーク検査（`eval/typos.py`, `eval/dp.py`,
  `eval/romaji.py` に依存）
- `train_lora.py` … `--full-ft` で全パラメータ学習（LoRA 学習も同スクリプトで対応）
- `artifacts/results/train_log_full_*.json` … full_ep1 / full_c / full_c2 / full_c3 の設定と学習ログ
- `artifacts/results/prep_stats_*.json` … 学習データの内訳・リーク検査結果
- `artifacts/results_w1156/*.json` … 最終モデルと比較候補の評価結果
- `convert_gguf.sh` / `eval_ft.py` … GGUF 化と held-out 評価
- `LICENSE_NOTES.md`, `README.md` … ライセンス表記と再現手順
- `MODEL_CARD.md`, `NOTICES.txt`, `LICENSE-CC-BY-SA-4.0.txt` … 本カード・表記・ライセンス全文

full_c2 の再現コマンドは `finetune/README.md` の「最終モデル（full_c2）の再現コマンド」を参照。
