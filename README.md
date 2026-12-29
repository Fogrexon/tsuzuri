# Tsuzuri（つづり）

Windows 向けローマ字→直接日本語変換入力ツール（Rust 製）。
決定論的なローマ字→ひらがな変換と、差し替え可能なかな漢字変換エンジン（ローカル `llama.cpp` サイドカー / OpenAI 互換 API / オフラインダミー）を分離したマルチ crate 構成です（先行実装 `togatoga/karukan` の構成を手本にしています）。

## 構成図

### Crate 構成

```text
tsuzuri (Cargo workspace)
├── crates/tsuzuri-core   # OS 非依存コア（Linux で cargo test 可・Windows 依存ゼロ）
│   ├── romaji.rs         # 重み付き格子 DP ローマ字→ひらがな変換（3候補・疑わしい判定）
│   ├── romaji_variants.rs# 明示的な異綴り表（ヘボン/訓令・n/m・長音・促音・小書き分離）
│   ├── english_dict.rs   # 組み込み英単語・主要IT/ブランド語辞書（SCOWL由来、英字候補優先判定）
│   ├── learning.rs       # ユーザー学習辞書（確定したローマ字→日本語を優先・無効化可）
│   ├── sidecar.rs        # llama.cpp サイドカー自動起動・死活監視/再起動・SHA-256 検証付き自動DL
│   ├── updater.rs        # 署名付き自動更新コア（latest.json/sig Ed25519検証・SHA-256・SemVer・ロールバック）
│   ├── state.rs          # 入力状態機械 (Empty -> Composing -> Converting)
│   ├── key_layout.rs     # 共有 ToUnicodeEx レイアウト変換境界（JIS/US/UK 等、win/tsf 共通）
│   ├── converter.rs      # ConversionEngine trait + FixedDummyEngine / LocalLlamaEngine
│   ├── config.rs         # tsuzuri.toml / 環境変数ローダー（既定URL・モデル名なし）
│   └── frontend.rs       # OS フロントエンド境界 trait (TextOutputSink / InputFrontend)
├── crates/tsuzuri-win    # Phase 1 最小縦串フロントエンド（#[cfg(windows)] 分離）
│   ├── win32_hook.rs     # WH_KEYBOARD_LL + ToUnicodeEx 配列追従 + SendInput(KEYEVENTF_UNICODE) + 試験用注入受理
│   ├── key_layout.rs     # tsuzuri-core::key_layout 再エクスポート＋JIS/US 単体試験
│   ├── candidate_ui.rs   # Win32 非アクティブ常駐ポップアップ候補ウィンドウ（GDI）
│   ├── tray_ui.rs        # Win32 タスクトレイ常駐アイコン（有効/無効・設定・更新確認/通知・サイドカー状態・終了）
│   ├── updater_win.rs    # Win32 自動更新ランタイム（起動時/24h確認・UAC `/S` 適用・版確認・ロールバック）
│   ├── settings_ui.rs    # Win32 設定画面（%APPDATA%\tsuzuri\tsuzuri.toml 編集・保存・更新設定）
│   ├── settings_model.rs # OS 非依存の設定フォーム検証・TOML 永続化・リモート警告判定
│   ├── ui_layout.rs      # ポップアップ画面内クランプ・3候補/疑わしい/[学習]レイアウト計算
│   ├── hook_policy.rs    # 自己送信署名 (dwExtraInfo)・注入判定・JSONL トレース
│   ├── single_instance.rs# Win32 名前付き Mutex による二重起動防止
│   └── simulator.rs      # 非 Windows でも縦串検証できる CLI シミュレータ (--sim)
└── crates/tsuzuri-tsf    # Phase 2 TSF TIP COM in-proc DLL（cdylib + rlib）
    ├── guid.rs           # CLSID_TSUZURI_TIP / GUID_TSUZURI_PROFILE / DisplayAttribute GUIDs
    ├── display_attr.rs   # OS 非依存の未確定下線属性仕様（Composing=点線 / Converting=太実線）
    ├── bridge.rs         # TSF 向け OS 非依存ブリッジ (TsfTipCore / TsfEditCollector / ToUnicodeEx 境界)
    ├── popup_model.rs    # TSF 候補ポップアップの表示判定・レイアウト・画面クランプ
    ├── popup_win.rs      # #[cfg(windows)] TSF 向け非アクティブ GDI 候補ポップアップウィンドウ
    └── com_tip.rs        # #[cfg(windows)] ITfTextInputProcessor / ITfKeyEventSink / ITfDisplayAttributeProvider / ITfEditSession / COM exports
```

### データフロー

```text
[物理キー入力]
      │
      ▼
[Frontend: tsuzuri-win (WH_KEYBOARD_LL) / 将来 tsuzuri-tsf (ITfKeyEventSink)]
      │  OS 非依存 KeyEvent
      ▼
[tsuzuri-core::ImeSession]
      ├── 1. RomajiLattice（重み付き格子 DP・モデル不使用）
      │        "nihongo" ──▶ "にほんご"（3候補 + suspicious 判定）
      ├── 2. 変換トリガ（Enter / Space / 変換キー）
      │        ConversionRequest { reading, left_context, max_candidates, raw_romaji? }
      ▼
[ConversionEngine trait]
      ├── FixedDummyEngine（未設定時フォールバック・オフラインテスト用）
      └── LocalLlamaEngine（ひらがな読みを決定論的にカタカナ化してからモデルへ送信）
            ├── prompt_format = "chat"       : POST /v1/chat/completions + JSON Schema（既定）
            └── prompt_format = "jinen_zenz" : POST /v1/completions (\uEE02<文脈>\uEE00<カタカナ>\uEE01)
      │
      ▼  ImeAction::Commit / Updated
[TextOutputSink]
      ├── tsuzuri-win : SendInput(KEYEVENTF_UNICODE) で任意アプリへ確定文字列を送信
      └── tsuzuri-tsf : 将来 ITfComposition / ITfRange::SetText / ITfDisplayAttributeProvider
```

## 設定方法

Tsuzuri のコード内には **既定のエンドポイント URL・既定のモデル名を一切ハードコードしていません**。
以下のいずれかで設定してください。

1. Windows ではタスクトレイアイコンの右クリック → **「設定を開く...」** または `tsuzuri-win --settings` で GUI 設定画面から `%APPDATA%\tsuzuri\tsuzuri.toml` を編集・保存できます。
   手動で書く場合は `tsuzuri.example.toml` を `%APPDATA%\tsuzuri\tsuzuri.toml`（またはカレントの `tsuzuri.toml`、`--config <path>` / `TSUZURI_CONFIG`）へコピーして編集します。
2. 環境変数で指定（設定ファイルより優先）:
   - `TSUZURI_ENDPOINT`: OpenAI 互換 API のベース URL（例: ローカル `llama.cpp` サイドカーなら `http://127.0.0.1:8080`）
   - `TSUZURI_MODEL`: エンドポイント側で提供されているモデル名
   - `TSUZURI_PROMPT_FORMAT`: `chat`（既定・OpenAI 互換 `/v1/chat/completions`）または `jinen_zenz`（karukan / jinen-v2 / zenz-v3.2 互換 `/v1/completions` 特殊トークン形式）
   - `TSUZURI_USE_LEFT_CONTEXT`: 入力中のフォーム（TSF `ITfContext`）のカーソル直前テキストを左文脈（`\uEE02` スロット）として渡すか（`true` / `false`、既定 **`false`**。内部への前文蓄積は行わず、TSF のみフォーム現在値から取得・低レベルフックは常に空。現行の `zenz-v3.2-small-tsuzuri-typo` は左文脈なし学習のため既定 OFF、左文脈付きモデル時のみ `true`）
   - `TSUZURI_API_KEY`: 認証が必要な場合の Bearer トークン（設定ファイルに直書きせず環境変数推奨。ログには出力しません）
   - `TSUZURI_TIMEOUT_MS`: HTTP タイムアウト（既定 `5000`）
   - `TSUZURI_ENTER_BEHAVIOR`: `convert_and_commit`（既定）または `commit_hiragana`
   - `TSUZURI_ENGLISH_CANDIDATES`: ASCII 英単語・直接英字候補の有効/無効（`true` / `false`、既定 `true`）
   - `TSUZURI_LEARNING_ENABLED`: 学習辞書の有効/無効（`true` / `false`、既定 `true`）
   - `TSUZURI_LEARNING_PATH`: 学習辞書の保存先パス（未指定時は OS のユーザーデータディレクトリ）
   - `TSUZURI_SIDECAR_ENABLED` / `TSUZURI_SIDECAR_BIN` / `TSUZURI_SIDECAR_MODEL_PATH` / `TSUZURI_SIDECAR_MODEL_URL` / `TSUZURI_SIDECAR_MODEL_SHA256` / `TSUZURI_SIDECAR_PORT`: `llama.cpp` サイドカー自動管理・モデル自動ダウンロード設定（既定 OFF）

### プロンプト形式別 `tsuzuri.toml` 設定例

#### 例 A: `jinen_zenz` 形式（推奨: `zenz-v3.2-small-tsuzuri-typo` Q8_0 / フォールバック例: `jinen-v2-small` Q8_0）

`zenz-v3.2-small-tsuzuri-typo`・`jinen-v2-small` はカタカナ読み入力（`\uEE02<左文脈>\uEE00<カタカナ読み>\uEE01`）を前提とするため、`prompt_format = "jinen_zenz"` を指定します（ライセンスはいずれも **CC-BY-SA-4.0**）。

- 推奨既定モデル例: `zenz-v3.2-small-tsuzuri-typo`（Q8_0 GGUF、`98,973,216 B`、SHA-256: `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`）
- フォールバック候補例: `jinen-v2-small`（Q8_0 GGUF）

> **モデルの入手と自動ダウンロード**: v0.3.0 以降の Windows インストーラは、モデル（`zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`）と `llama-server.exe` を同梱し、初回インストール時にそれらを指す設定を自動生成するため、通常は手動設定もダウンロードも不要です。自分で設定する場合は、公開 Release の単体資産を `model_download_url` に指定できます（例: `https://github.com/Fogrexon/tsuzuri/releases/latest/download/zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`）。認証は不要です。

```toml
[engine]
endpoint = "http://127.0.0.1:18080"
model = "zenz-v3.2-small-tsuzuri-typo-Q8_0"   # llama-server 側で提供するモデルIDを指定
prompt_format = "jinen_zenz"
use_left_context = false                      # 左文脈なし学習モデルのため既定 false（左文脈付きモデル時のみ true）

[sidecar]
enabled = true
binary_path = "C:\\tools\\llama.cpp\\llama-server.exe"
model_path = "C:\\Users\\<user>\\AppData\\Local\\tsuzuri\\models\\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf"
model_download_url = "https://github.com/Fogrexon/tsuzuri/releases/latest/download/zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf"
model_sha256 = "6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04"
host = "127.0.0.1"
port = 18080
extra_args = ["--ctx-size", "512"]
```

フォールバック候補として `jinen-v2-small`（Q8_0）を使う場合は、`model` / `model_path` / `model_sha256` を `jinen-v2-small` 側の値に差し替えて指定します。

#### 例 B: `chat` 形式（OpenAI 互換 `/v1/chat/completions` + JSON Schema）

```toml
[engine]
endpoint = "http://127.0.0.1:8080"   # リモート URL 指定時は打鍵内容が外部送信されます
model = "<エンドポイント側のモデルID>"
prompt_format = "chat"
```

> **未設定時の挙動**: `endpoint` または `model` が未設定の場合、起動ログにその旨を出力し、ネットワーク不要の `FixedDummy` エンジンにフォールバックします。
>
> **プライバシーに関する注意（リモート設定時）**: `localhost` / `127.0.0.1` / `::1` 以外のリモート URL を設定した場合、**打鍵内容（入力した読み・直前の文脈）が外部サーバーへ送信されます**。起動時にも警告ログを表示します。外部送信を避けたい場合はローカルの `llama.cpp` サイドカーを使用してください。

## 開発・テスト（Linux）

```bash
# ワークスペース全体のコンパイルチェック（Windows 依存は #[cfg(windows)] で分離済み）
cargo check --workspace

# コア crate の単体テスト（ローマ字→ひらがな・状態機械・設定・パーサ）
cargo test -p tsuzuri-core

# Linux 上で CLI シミュレータを使って縦串動作を確認（FixedDummy）
cargo run -p tsuzuri-win -- --sim
```

Windows 向けクロスコンパイルチェック（`x86_64-pc-windows-gnu` ターゲットと `mingw-w64` が導入済みの場合）:

```bash
cargo check --workspace --target x86_64-pc-windows-gnu
```

## Windows での試し方

1. Windows 環境（Rust ツールチェーン導入済み）でビルドして起動します。
   - オフライン最小確認（`FixedDummy` 使用）:
     ```powershell
     cargo run -p tsuzuri-win
     ```
   - ローカル `llama.cpp` サイドカー（`llama-server` 等を別途起動済み）と接続する場合:
     ```powershell
     $env:TSUZURI_ENDPOINT = "http://127.0.0.1:8080"
     $env:TSUZURI_MODEL = "<llama-serverにロードしたモデル名>"
     # jinen-v2-small / zenz-v3.2-small 等の特殊トークンモデルを使う場合は以下を指定:
     $env:TSUZURI_PROMPT_FORMAT = "jinen_zenz"
     cargo run -p tsuzuri-win
     ```
     （注: `jinen-v2-small`・`zenz-v3.2-small` は **CC-BY-SA-4.0** ライセンスです。配布時は表示・継承条件に従ってください。）
2. メモ帳などの任意アプリにフォーカスを移し、ローマ字を入力します（例: `nihongo` → `Enter` で「日本語」、`tsuzuri` → `Space` で候補選択 → `Enter` で確定）。
3. キー操作:
   - `半角/全角` または `Ctrl+Space` または `Alt+\``: 日本語入力 / 直接入力の切替
   - `Tab` / `↑` / `↓`: 候補切替（`Composing` 中は重み付き格子 DP の 3 候補＋英単語辞書一致時の `[英字]` 候補、`Converting` 中は変換候補切替）
   - `Space` / `変換`: 変換開始・次候補へ移動（英字入力時は `[英字]` 候補も含む）
   - `Enter`: 変換して確定（`Composing` 時、`Shift+Enter` または `無変換` でひらがなのまま確定）
   - `F10`: 入力中・変換中の生 ASCII 英字をそのまま即時確定（未入力時はアプリへ素通し）
   - `Backspace`: 入力中・変換中いずれも 1 文字削除（変換中は読みから 1 かな削除して入力中へ戻り、空になれば未入力へ。確定後はアプリへ素通し）
   - `Esc`: 確定取消・生ローマ字へ戻す（もう一度 `Esc` で入力破棄）
   - コンソールで `Ctrl+C`: フックを解除して終了

### 高速入力取りこぼし試験（T-07）向け試験用フックモード（既定 OFF）

通常起動時は安全のため `LLKHF_INJECTED` の注入入力をすべて無視します。
`tools/win/keydrop/Invoke-KeyDropTest.ps1` で自動試験を行う場合のみ、以下の試験フラグを指定してください（Tsuzuri 自身が出す `SendInput` は `dwExtraInfo = 0x54535a52` で署名され常に自己除外されます）。

```powershell
# Tsuzuri を注入受理＋JSONLトレース有効で起動
cargo run -p tsuzuri-win -- --test-accept-injected --test-trace-log .\tsuzuri-trace.jsonl

# 別ターミナルから keydrop ハーネスを実行（-SendMode vk で仮想キー送信）
powershell.exe -STA -NoProfile -File .\tools\win\keydrop\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -Rates 25,50,100 -Repeat 10 `
    -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'
```

環境変数 `TSUZURI_TEST_ACCEPT_INJECTED=1` / `TSUZURI_TEST_TRACE=1` / `TSUZURI_TEST_TRACE_LOG=<path>`、または `tsuzuri.toml` の `[test]` セクションでも指定できます。

## TSF TIP DLL（`tsuzuri-tsf`、Phase 2 最小縦串）

`crates/tsuzuri-tsf` は `tsuzuri-core` を再利用する COM in-proc DLL（`ITfTextInputProcessor` / `ITfKeyEventSink` / `ITfCompositionSink` / `ITfEditSession`）です。

```powershell
# Windows 向け DLL ビルド（Linux からのクロスビルドも --target x86_64-pc-windows-gnu で可）
cargo build -p tsuzuri-tsf --release

# 管理者権限コマンドプロンプトで COM / TSF プロファイル登録・解除（実機検証前）
regsvr32 target\release\tsuzuri_tsf.dll
regsvr32 /u target\release\tsuzuri_tsf.dll
```

## Windows インストーラ（v0.3.0 以降・自己完結）

[Releases](https://github.com/Fogrexon/tsuzuri/releases/latest) から `Tsuzuri-Setup-<version>.exe` を
ダウンロードして実行します（管理者権限が必要です。TSF TIP の COM 登録と `%ProgramFiles%` への
配置のため）。

- 同梱物: `tsuzuri-win.exe`、`tsuzuri_tsf.dll`、`llama-server.exe`（llama.cpp b13712 CPU ビルド）と
  必要な DLL、VC++ ランタイム DLL、モデル `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`、NOTICES /
  MODEL_CARD / LICENSE 類 / README / `tsuzuri.example.toml`。
- インストール先: `%ProgramFiles%\Tsuzuri`（モデルは `models\`）。
- 初回インストール時に、同梱の `llama-server.exe` とモデルの絶対パスを指す
  `%APPDATA%\tsuzuri\tsuzuri.toml` を生成します（`[sidecar] enabled = true`、
  `prompt_format = "jinen_zenz"`、`endpoint = "http://127.0.0.1:18080"`、`port = 18080`）。
  **既存の設定ファイルがある場合は上書きしません。**
- 同梱の `llama-server.exe` は `tsuzuri-win.exe` がサイドカーとして起動・監視します。
  リモートのエンドポイントを使う場合は設定画面で変更してください。
- アップグレードは同じ場所へ上書きし、設定・学習辞書を保持します。実行中の `tsuzuri-win.exe` と
  `llama-server.exe` は終了してから実行してください。TSF の DLL はロード中でも新しいファイルを
  別名で配置して登録を切り替えるため、TSF を使うアプリを閉じなくても更新できます
  （新しい DLL は新しく起動するアプリから使われ、旧 DLL は再起動時に削除されます）。
- アンインストールは同梱物（モデル・llama.cpp を含む）と TSF 登録を削除し、
  `%APPDATA%\tsuzuri`（設定・学習辞書）は残します。
- **SmartScreen 警告**: インストーラと実行ファイルにはコード署名がないため、ダウンロード直後の
  実行時に「Windows によって PC が保護されました」という SmartScreen 警告が出ることがあります。
  「詳細情報」→「実行」で続行できます。署名は今後の課題です。
- インストーラはモデルを同梱するため 100MB を超えます。同じ GGUF を Release の単体資産としても
  添付します（`model_download_url` の直リンク用）。ソース tarball・ライセンス類・
  `latest.json`（自動更新マニフェスト）も Release に添付します。
- 同梱する llama.cpp ビルドの選定理由・実測値は
  [packaging/windows/LLAMA_BUILD.md](packaging/windows/LLAMA_BUILD.md) を参照してください。

## 微調整モデル（フル微調整・タイポ修復）

入力調査が作成・確定したタイポ修復用の派生モデルです。**v0.3.0 以降の Windows インストーラに同梱**して
配布します（インストール先の `models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`）。同じ GGUF を
Release の単体資産としても添付します（`model_download_url` の直リンク用・認証不要）。
総指揮決定により、本モデルを Tsuzuri の既定（推奨）モデルとします
（`jinen-v2-small` はフォールバック候補。コード自体はモデル名を固定しません）。

- 名前: `zenz-v3.2-small-tsuzuri-typo`（構成 `full_c2` = フル微調整）
- 資産: `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`（98,973,216 bytes）
- SHA-256: `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`
- 状態: 最終採用（W1156 採用 / W1168 確定、2026-12-25）
- ベース: Keita Miwa 氏の [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small)（CC BY-SA 4.0）。
- 変更点: 全パラメータ（90,450,432）のフル微調整（LoRA ではない）→ マージ → GGUF Q8_0 量子化。
  base → big 396,448 対 × 1 epoch（lr 8e-5）→ cont 298,574 対 × 1 epoch（lr 6e-5）→
  cont 298,574 対 × 1 epoch（lr 4e-5）= `full_c2`。目的はローマ字タイポ由来の読み誤りを含む
  カタカナ入力からの変換修復。
- 評価（held-out 200 文、Q8_0、temperature 0）: clean CER **1.32%** / typo1 **5.37%** /
  typo2 **10.87%** / typo10 **26.14%**、p95 30 字 clean **18.9ms**・typo1 **20.4ms**
  （ベース: clean 1.68% / typo1 10.97%）。typo1 の目標 5.0% は +0.37pt 未達だが、
  jinen との clean 差 0.13pt より typo 改善が大きいため既定モデルに採用。
- 学習データ: [zenz-v2.5-dataset](https://huggingface.co/datasets/Miwa-Keita/zenz-v2.5-dataset)
  （`train_wikipedia.jsonl` CC BY-SA 4.0、`train_llm-jp-corpus-v3.jsonl` ODC-BY 1.0 / Common Crawl ToU）。
  合成タイポ対 695,022 対（big 396,448 + cont 298,574）で学習。
- ライセンス: **CC BY-SA 4.0**（派生モデルも同一ライセンスで提供。表示・ShareAlike が必要。
  Tsuzuri 本体の MIT/Apache-2.0 は適用されません）。
- 対応するソース: 学習・データ生成スクリプトと full 微調整設定のスナップショットを Release 資産
  `tsuzuri-zenz-finetune-source-20261225.tar.gz` に同梱（リポジトリの `packaging/models/` にもあり）。
- モデルの直リンク: `https://github.com/Fogrexon/tsuzuri/releases/latest/download/zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`
- **配布方法**: v0.3.0 以降のインストーラに同梱するため、インストーラを入手すれば認証なしで
  モデルが入る。Release の単体 GGUF 資産も認証なしでダウンロードでき、`model_download_url` /
  `TSUZURI_SIDECAR_MODEL_URL` にその直リンクを設定できる。

出典・変更点・データクレジット・評価値・対応するソース（学習スクリプト）の詳細は
[docs/MODEL_CARD.md](docs/MODEL_CARD.md) と [packaging/windows/NOTICES.txt](packaging/windows/NOTICES.txt)
を参照してください。ライセンス全文は [licenses/CC-BY-SA-4.0.txt](licenses/CC-BY-SA-4.0.txt) です。

## ライセンス

- **Tsuzuri のソースコード**: MIT OR Apache-2.0（`Cargo.toml` の宣言に合わせ、
  [LICENSE-MIT](LICENSE-MIT) と [LICENSE-APACHE](LICENSE-APACHE) を配置）。
- **モデル重み**: jinen-v2・zenz-v3.2（および本リポジトリの微調整モデル）は **CC BY-SA 4.0**。
  モデルの利用・再配布時は表示・ShareAlike の条件に従ってください。インストーラには微調整モデルを
  同梱し、[packaging/windows/NOTICES.txt](packaging/windows/NOTICES.txt)、
  [docs/MODEL_CARD.md](docs/MODEL_CARD.md)、`licenses/CC-BY-SA-4.0.txt` を配置しています。
- **同梱 llama.cpp / ランタイム**: `llama-server.exe`（llama.cpp b13712、MIT、`licenses/llama.cpp-MIT.txt`）、
  `libomp.dll`（LLVM OpenMP、Apache-2.0 with LLVM Exceptions、
  `licenses/LLVM-OpenMP-Apache-2.0-with-LLVM-exceptions.txt`）、Microsoft VC++ ランタイム DLL
  （`msvcp140.dll` / `vcruntime140.dll` / `vcruntime140_1.dll`、Microsoft の再配布条項に従う）。
  詳細は `packaging/windows/NOTICES.txt` を参照してください。
- **組み込み英単語辞書**: `crates/tsuzuri-core/data/english_words.txt` は Debian `wamerican`（SCOWL レベル 10〜50）由来の ASCII 英単語リストを使用しています。著作権表示およびパーミッシブライセンス全文は [crates/tsuzuri-core/data/SCOWL-COPYRIGHT.txt](crates/tsuzuri-core/data/SCOWL-COPYRIGHT.txt) を参照してください。
- Rust 依存クレートのライセンスは `Cargo.lock` の各バージョンを参照してください。

## 自動更新（リリース側）

タグ `v*` を push すると、GitHub Actions（`.github/workflows/ci.yml` の `release` ジョブ）が
ビルド・試験のあとに公開 Release を作り、自動更新用のマニフェストを生成・検証して添付します。

- マニフェスト: `https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json`
  （形式: `version`, `notes`, `pub_date`, `windows-x86_64: { url, sha256, size, signature }`）
- 署名: **Ed25519**。`windows-x86_64.signature` はインストーラのバイト列に対する署名、
  `latest.json.sig` は `latest.json` のバイト列に対する署名（いずれも標準 base64）。
- 公開鍵（アプリに埋め込む値、生 32 バイトの base64）:
  `kNkSLJQUf/n70yj7cNzMYWSJdo8NOb5wOurmVC7sYaY=`
  （リポジトリの `packaging/updater/ed25519-public-key.txt` / `.pem`）。
- 秘密鍵は GitHub Actions の secret `TSUZURI_UPDATE_SIGNING_KEY` にのみ置き、リポジトリには置きません。
- 形式・検証手順・生成スクリプトは [packaging/updater/README.md](packaging/updater/README.md) を参照。
  アプリ側（`crates/tsuzuri-core/src/updater.rs`・`crates/tsuzuri-win/src/updater_win.rs`）は
  `packaging/updater/ed25519-public-key.txt` をコンパイル時埋め込みとし、起動時（非同期）・
  24 時間ごと・トレイメニュー「更新を確認...」・設定画面から `latest.json` と `latest.json.sig`
  を取得→署名検証→インストーラ DL→`size` / `sha256` / `signature` 検証→既存 `tsuzuri-win.exe` /
  `tsuzuri-win.exe` / 登録中 TSF DLL（`HKLM\Software\Tsuzuri\TsfDll` で実パス解決）を
  `%LOCALAPPDATA%\tsuzuri\update-backup\` へ退避→一時ヘルパー経由で UAC 昇格 `/S` 実行→
  版・起動・登録 TSF DLL（存在・`InprocServer32`・SHA-256）確認→再起動（失敗時はロック中 DLL
  にも対応した別名退避 `tsuzuri_tsf-rollback-<n>.dll` を含め旧版へロールバック＋`TsfDll` 更新し
  明示エラー表示、`%APPDATA%\tsuzuri` の設定・学習辞書は保持）を行います。
- `tsuzuri.toml` の `[update]` 設定例:

```toml
[update]
auto_check = true                 # 起動時・check_interval_hours ごとに確認（既定 true）
auto_apply = false                # 検証済み更新の自動適用（既定 false: 手動適用）
manifest_url = "https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json"
check_interval_hours = 24
# public_key_override = ""        # ローカル・CI の E2E 専用（通常は空のまま）
```

## 現状の制限・未実装事項

- **低レベルフックの制限（SPEC §9 参照）**: `tsuzuri-win` は管理者権限アプリ（UIPI）・一部ゲーム/RDP/UAC 画面では動作せず、Chromium/Electron 等でキャレット座標が取れない場合はマウスカーソル付近へフォールバックします。前景ウィンドウで Tsuzuri TSF TIP または Microsoft IME 等の他 IME がアクティブな場合は自動で素通しし、ウィンドウ/入力欄フォーカス切替時は未確定状態と左文脈を破棄します。
- **自動更新の実機 E2E 未実施**: マニフェスト解析・Ed25519 署名検証・SHA-256 検証・SemVer 比較・ロールバック判定の Linux 単体テスト、公開 v0.3.0 `latest.json` / `latest.json.sig` に対する実署名検証、および Windows クロスビルドは通過済み。Windows 実機での UAC 昇格 `/S` 適用・再起動・ロールバック通し E2E は未実施。
- **TSF 側の未検証項目**: `crates/tsuzuri-tsf` には非アクティブ候補ポップアップ UI（`popup_win.rs`）および `ITfDisplayAttributeProvider`（未確定下線属性: Composing 点線 / Converting 太実線）を実装済み。`ITfDisplayAttributeProvider` の Windows 実機下線目視確認と、VSCode での TSF 自動化テスト（ランナー未導入）は未実施。
- **タスクトレイ常駐・設定画面の制限**: T-10 自動 E2E は PASS 済み（設定保存後の即時ホットリロードは未実装で再起動反映）。
- **GBNF 文法ファイルの直接指定**: `chat` 形式は OpenAI 互換 `response_format` (`json_schema`)、`jinen_zenz` 形式は `/v1/completions` 特殊トークン方式を使用。`llama.cpp` 独自 `grammar` フィールドの併用オプションは未実装。
- **キーボード配列対応**: `win32_hook.rs` / `tsuzuri-tsf` は前景スレッドのキーボードレイアウトに基づく `ToUnicodeEx` 追従へ移行済み（JIS 配列記号 `_ @ [ ] : ; - ^ \` 等の単体テスト通過済み。Windows 実機での JIS レイアウト E2E 確認は未実施）。
