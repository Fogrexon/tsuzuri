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
│   ├── learning.rs       # ユーザー学習辞書（確定したローマ字→日本語を優先・無効化可）
│   ├── state.rs          # 入力状態機械 (Empty -> Composing -> Converting)
│   ├── converter.rs      # ConversionEngine trait + FixedDummyEngine / LocalLlamaEngine
│   ├── config.rs         # tsuzuri.toml / 環境変数ローダー（既定URL・モデル名なし）
│   └── frontend.rs       # OS フロントエンド境界 trait (TextOutputSink / InputFrontend)
├── crates/tsuzuri-win    # Phase 1 最小縦串フロントエンド（#[cfg(windows)] 分離）
│   ├── win32_hook.rs     # WH_KEYBOARD_LL + SendInput(KEYEVENTF_UNICODE)
│   └── simulator.rs      # 非 Windows でも縦串検証できる CLI シミュレータ (--sim)
└── crates/tsuzuri-tsf    # Phase 2 用予約 crate（将来 TSF TIP COM in-proc DLL を実装）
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

1. `tsuzuri.example.toml` を `tsuzuri.toml` にコピーして編集（または `--config <path>` / `TSUZURI_CONFIG` でパス指定）
2. 環境変数で指定（設定ファイルより優先）:
   - `TSUZURI_ENDPOINT`: OpenAI 互換 API のベース URL（例: ローカル `llama.cpp` サイドカーなら `http://127.0.0.1:8080`）
   - `TSUZURI_MODEL`: エンドポイント側で提供されているモデル名
   - `TSUZURI_PROMPT_FORMAT`: `chat`（既定・OpenAI 互換 `/v1/chat/completions`）または `jinen_zenz`（karukan / jinen-v2 / zenz-v3.2 互換 `/v1/completions` 特殊トークン形式）
   - `TSUZURI_API_KEY`: 認証が必要な場合の Bearer トークン（設定ファイルに直書きせず環境変数推奨。ログには出力しません）
   - `TSUZURI_TIMEOUT_MS`: HTTP タイムアウト（既定 `5000`）
   - `TSUZURI_ENTER_BEHAVIOR`: `convert_and_commit`（既定）または `commit_hiragana`
   - `TSUZURI_LEARNING_ENABLED`: 学習辞書の有効/無効（`true` / `false`、既定 `true`）
   - `TSUZURI_LEARNING_PATH`: 学習辞書の保存先パス（未指定時は OS のユーザーデータディレクトリ）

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
   - `Tab` / `↑` / `↓`: 候補切替（`Composing` 中は重み付き格子 DP の3候補切替、`Converting` 中は変換候補切替）
   - `Space` / `変換`: 変換開始・次候補へ移動
   - `Enter`: 変換して確定（`Composing` 時、`Shift+Enter` または `無変換` でひらがなのまま確定）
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

## 現状の制限・未実装事項

- **TSF TIP 未実装**: 現在は Phase 1 試作（`WH_KEYBOARD_LL` + `SendInput(KEYEVENTF_UNICODE)`）のみ。`crates/tsuzuri-tsf` は設計と境界の予約 crate のみで、COM in-proc DLL（`ITfTextInputProcessor` / `ITfKeyEventSink` / `ITfDisplayAttributeProvider`）は次フェーズ。
- **インライン未確定表示・候補ウィンドウ UI 未実装**: 現在の `tsuzuri-win` は未確定文字列（preedit）および候補一覧をコンソール（stderr）に表示するのみで、キャレット追従のポップアップ UI は未実装。
- **llama.cpp サイドカーの自動起動・死活監視未実装**: `LocalLlamaEngine` は起動済み OpenAI 互換エンドポイントへの HTTP クライアントのみを提供。サイドカープロセスのライフサイクル管理（起動・停止・ヘルスチェック）は未実装。
- **GBNF 文法ファイルの直接指定**: 現在は OpenAI 互換 `response_format` (`json_schema`) を使用。`llama.cpp` 独自 `grammar` フィールドの併用オプションは未実装。
- **キーボード配列対応**: `win32_hook.rs` の VK→文字変換は基本的な英数・主要記号の最小実装（JIS 配列固有の記号配置や `ToUnicodeEx` による厳密な配列追従は未実装）。
- **Windows 実機でのキーフック動作テスト未実施**: 開発機（Linux）上でのビルド・テストおよびクロスチェックまでを実施済み。
