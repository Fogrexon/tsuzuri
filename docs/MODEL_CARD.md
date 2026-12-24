# 微調整モデルカード: `zenz-v3.2-small-tsuzuri-typo-lora-r16`

Tsuzuri 用に **zenz-v3.2-small** を LoRA 微調整した派生モデル（タイポ修復）の
ライセンス・変更点・学習データ・配布情報です。ライセンスは **CC BY-SA 4.0**
（Creative Commons Attribution-ShareAlike 4.0 International）です。

- 状態: 2026-12-24 時点の最終候補（入力調査の評価結果 `REPORT.md` §13 の big_c）。
  最終確定・モデル名・SHA-256 が変わった場合は本カードと Release 資産を更新する。
- 配布: リポジトリ `Fogrexon/tsuzuri` の **private GitHub Release** に添付する
  モデル資産（公開リポジトリ・外部公開はしない）。

## 配布資産

| 項目 | 値 |
|---|---|
| 資産名 | `zenz-v3.2-small-tsuzuri-typo-lora-r16-Q8_0.gguf` |
| 形式 | GGUF（llama.cpp 用、Q8_0、GPT-2 12 層・768 hidden・12 heads・vocab 6000） |
| サイズ | 98,973,216 bytes |
| SHA-256 | `85971f5edc25c4109531087f11b227f62c0cb66a77bd684b645bc61d29699110` |
| ライセンス | CC BY-SA 4.0（全文: `licenses/CC-BY-SA-4.0.txt`） |
| インストーラ同梱 | なし（別資産として配布。インストーラはモデルを含まない） |

派生アダプタ・マージ済みモデルも同じ派生モデルなので CC BY-SA 4.0:
`lora_big_c/adapter_model.safetensors`（9,449,344 bytes, SHA-256
`443f409cc9cdd3b3ad9d62ad9208958f786493e14f0a59e5d9471899263afb0f`）、
`merged_fp16/model.safetensors`（180,915,752 bytes, SHA-256
`35937dae33e69128bdeeb32b43f1db72944276e32b665d7907069e84328f69f9`）。

## ベースモデル（出典・クレジット）

- 名前: **zenz-v3.2-small**
- 作者: Keita Miwa（Miwa-Keita）
- 配布元: <https://huggingface.co/Miwa-Keita/zenz-v3.2-small>
- ライセンス: **CC BY-SA 4.0**
  <https://creativecommons.org/licenses/by-sa/4.0/>
- ベースモデル自体のベース: ku-nlp/gpt2-small-japanese-char（同じく CC BY-SA 4.0）
  <https://huggingface.co/ku-nlp/gpt2-small-japanese-char>

## 変更点（本派生モデル）

- **目的**: ローマ字タイポ由来のひらがな誤り（DP 通過後の読み）を含む入力から、
  正しいかな→漢字変換結果を得るためのタイポ修復。入出力形式は zenz 標準の
  `\uEE00` + カタカナ読み + `\uEE01` → 正解文 + `</s>`。
- **方法**: ベースモデル zenz-v3.2-small に対する LoRA 微調整。
  r=16, alpha=32, dropout=0.05, target=`c_attn`/`c_proj`/`c_fc`（全 12 層）、
  学習可能パラメータ 2,359,296。AdamW（lr 2e-4 → 継続学習 1.2e-4、cosine、warmup 3%、
  wd 0.01）、bf16、実効 batch 64、max_len 160。
- **学習**: 基本データ 119,430 対で 2 epoch → big データ 398,235 対で 2 epoch →
  未使用文の継続データ 298,574 対で 1 epoch（`out_big_c` = 本配布モデル）。
  その後、マージ済み fp16 を GGUF に変換し Q8_0 に量子化。EOS は実モデルに合わせて
  id=3（`</s>`）に統一。
- **評価**（held-out 200 文、llama.cpp b13678、temperature 0）:
  clean CER 1.42%、typo1 CER 7.16%（ベース 10.97%）、
  typo2 CER 13.71%、p95 30 字 17.6ms（clean）。
  詳細は `/home/fogrex/work/tsuzuri-bench/REPORT.md` §13。

## 学習データ（出典・クレジット）

- データセット: **zenz-v2.5-dataset**（作者: Keita Miwa / Miwa-Keita）
  <https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset>
- 使用ファイル:
  - `train_wikipedia.jsonl`（日本語版 Wikipedia 2024-02 アーカイブ由来、**CC BY-SA 4.0**）:
    24 区間（4MiB × 24）から 176,927 行、追加 48 区間から 350,727 行を採用。
  - `train_llm-jp-corpus-v3.jsonl`（**ODC-BY 1.0 および Common Crawl terms of use**、
    llm-jp-corpus-v3 の Common Crawl 由来部分。データセット README の記載による）:
    24 区間（4MiB × 24）から 197,658 行を採用。
- 素材合計 724,987 行（評価用 200 文は完全一致・正規化一致・部分文字列のリーク検査で除外）。
- 正解かなをローマ字化し、`eval/typos.py` の `inject_rate` でタイポ（1 文 1 個・2 個、
  10% 文に 1 個）を注入して DP（`eval/dp.py`）通過後の読みを作り、標準タスクの SFT 対
  （合計 816,239 対）を合成。詳細は `REPORT.md` §13.2。

## ライセンスと ShareAlike

本派生モデル（GGUF・LoRA アダプタ・マージ済み重み）はベースモデルおよび学習データの
ライセンスに従い **CC BY-SA 4.0** で提供されます。CC BY-SA 4.0 の ShareAlike 条件を
満たすため、本派生モデルを配布・再配布する場合は:

1. 出典表示: ベースモデル名・作者（Keita Miwa）、配布 URL、ライセンス（CC BY-SA 4.0）を表示する。
2. 変更の明示: 本ファイルの「変更点」にある LoRA 微調整と量子化を明記する。
3. 継承: 派生モデルを改変・再配布する場合も CC BY-SA 4.0（または互換ライセンス）で提供する。
4. ライセンス全文: `licenses/CC-BY-SA-4.0.txt` を同梱または参照できるようにする。

Tsuzuri のソースコードのライセンス（MIT OR Apache-2.0）は本モデルには適用されません。

### 表示テンプレート

> 本モデル `zenz-v3.2-small-tsuzuri-typo-lora-r16` は、Keita Miwa 氏（Miwa-Keita）の
> [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small)（CC BY-SA 4.0）を
> ベースに、同氏の [zenz-v2.5-dataset](https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset)
> から合成したタイポ修復対で LoRA 微調整（r=16）し、GGUF Q8_0 に量子化した派生モデルです。
> 変更点: タイポ修復 LoRA (r=16) の適用と量子化。本派生モデルも CC BY-SA 4.0 で提供されます。

## 対応するソース（学習スクリプト・データ生成）

学習・変換・評価スクリプトとデータ生成手順は、Release 資産の
`tsuzuri-zenz-finetune-source-20261224.tar.gz` に同梱しています（および作業場所
`/home/fogrex/work/tsuzuri-bench/finetune/` と `eval/`）。主なファイル:

- `setup_pod.sh` … 学習環境の構築（torch/transformers/peft、llama.cpp）
- `fetch_source.py` / `fetch_more.py` … ベースモデルとデータセット素材の取得
  （Hugging Face の上記リポジトリから取得。データ本体は再配布せず取得スクリプトのみ）
- `prepare_data.py` … タイポ注入・SFT 対生成・リーク検査（`eval/typos.py`, `eval/dp.py`,
  `eval/romaji.py` に依存）
- `train_lora.py` … LoRA 学習（`--epochs`, `--lr`, `--init-adapter` 等で big_c まで再現）
- `convert_gguf.sh` / `patch_llama_convert.py` … マージ済み HF → GGUF → Q8_0 量子化
- `eval_ft.py` / `eval_dev.py` … held-out 評価
- `LICENSE_NOTES.md`, `README.md` … ライセンス表記と再現手順
