# Tsuzuri（つづり）Windows 実機テスト計画

最終更新: 2026-12-29 / 担当: 入力試験

仕様の正本は `docs/SPEC.md`。本書は SPEC 第5章の合格条件を**Windows 実機で確かめるための手順と合否基準**を定める。
文言が衝突した場合は SPEC を優先し、本書を直す。

> **実施状況（2026-12-29 更新）**: Windows 実機（GitHub Actions `windows-latest` の対話デスクトップ）で
> T-01〜T-08（低レベルフック）と T-09（TSF TIP）を実施した。T-01〜T-08・T-13・T-19 は 80 項目中 PASS 79 / FAIL 0 / SKIP 1
> （VSCode がランナーに無い、run 52426923943、commit ef973c0）、T-07 は 91 本すべて PASS で欠け 0。
> **T-09 は JIS 配列（TSF-19）・未確定下線（TSF-20）・英単語候補/F10（TSF-21〜25）を含む 25 項目中 PASS 25 / FAIL 0 / SKIP 0**（2026-12-29、run 52426923943、commit ef973c0）、詳細は 4.1.4。
> **T-13（JIS キーボード配列の記号入力）は 4 チェックすべて PASS**（run 51923984068、commit 4be3aaf）。
> **T-11I（同梱インストーラ経路）は 25 項目中 PASS 25 / FAIL 0 / SKIP 0**（2026-12-27、run 52138398065、commit ea897e8。T-18-01/02 の連続文・非復唱テストを追加後の再実行。DLL ロック対策後のインストーラを main からビルドして検証）。
> **T-12（自動アップデート）は 11 項目中 PASS 11 / FAIL 0 / SKIP 0**（2026-12-29、run 52426923943、commit ef973c0）。ロック中 TSF DLL のロールバック・ハッシュ検証修正（`afea0e5`）で T-12-06/09/11 が PASS（4.1.7）。
> **T-10（タスクトレイ常駐・設定画面）は 19 項目中 PASS 18 / FAIL 0 / SKIP 1**（2026-12-28、run 52304713966、commit 99a2371。バージョン表示の T-10-18 PASS、ツールチップの T-10-19 は OS API で取得できず SKIP）、詳細は 4.1.5。
> **T-11（実モデル: llama.cpp b13712 + 最終 GGUF）は 16 項目中 PASS 16 / FAIL 0 / SKIP 0**（2026-12-27、run 52138398065、commit ea897e8）、詳細は 4.1.6。
> **T-14〜T-17（IME 競合・Backspace・フォーカス・二重入力）は 26 項目中 PASS 25 / FAIL 1**（2026-12-29、run 52425185682、commit a8abded。T-14-05 の MS-IME A モードは PASS、T-14-01 はフックの IMM 問い合わせ 25ms タイムアウトで 1 キーだけ `process_in_hook` になり FAIL、詳細は 4.1.8）。
> **T-18（連続文の非復唱・実モデル）は 2 項目中 PASS 2 / FAIL 0 / SKIP 0**（2026-12-27、run 52138398065、commit ea897e8）。フック・TSF とも文A→文B の連続確定で A の復唱なし、詳細は 4.1.9。
> **T-19（英単語候補・F10 即時英字確定）はフック 9 チェックすべて PASS**（2026-12-29、run 52426923943、commit ef973c0）。TSF は TSF-21〜25 で PASS（上記 T-09 25/25）。詳細は 4.1.10。
> **回帰（T-01〜T-13 / TSF-01〜25）**: 2026-12-29 の run 52426923943（commit ef973c0、実装 `c8d54d6`・`e589903` を含む）で T-01〜T-08・T-13・T-19 は 80 項目中 PASS 79 / FAIL 0 / SKIP 1（VSCode なし）。TSF は 25/25 PASS、T-12 も 11/11 PASS。T-03 は 4 番目の英字候補（`4:nihongo`）を含む 4 候補に期待値を更新した。T-10 は run 52304713966（commit 99a2371）で 19 項目中 PASS 18 / SKIP 1（ツールチップ）。

---

## 0. 前提

| 区分 | 内容 |
|---|---|
| OS | Windows 11 23H2 以降（x64）。CI は `windows-latest` |
| 対象アプリ | メモ帳（Win11 版 Notepad）、VSCode、Chromium 系ブラウザ（Edge/Chrome の `textarea`） |
| 変換エンジン | `local-llm`（llama.cpp サイドカー）と `fixed-dummy` の 2 種 |
| 入力経路 | `WH_KEYBOARD_LL` フック → ローマ字→ひらがな DP → 変換 → `SendInput(KEYEVENTF_UNICODE)` |
| 記録 | 各試験の生ログ（JSONL）と判定サマリ（CSV）。スクリーンショットは失敗時のみ |

CI（`windows-latest`）でも実機試験を回せることを確認済み（2026-12-24）: ランナーは対話デスクトップ
session 2（console Active）で動き、`WH_KEYBOARD_LL` フック・`SendInput`・WinForms エディタ・
メモ帳・Edge が動作した。ハーネスは PowerShell 7（`pwsh -STA`）で実行し、スクリプトは UTF-8 BOM 付きで保存する
（Windows PowerShell 5.1 の BOM なし UTF-8 は文字化けする）。

---

## 1. 試験項目一覧

| ID | 項目 | 対象 | 自動化 | 合否基準（要約） |
|---|---|---|---|---|
| T-01 | 起動・常駐・フック導入 | 全アプリ | 一部 | 二重起動しない／常駐し、終了で入力が素の状態に戻る |
| T-02 | ローマ字→ひらがな基本変換 | メモ帳 | 可 | 20 例すべて期待どおりのひらがな。未知の並びでも必ず何か返る |
| T-03 | 候補 3 つ・`Tab`/`↑↓` 切替 | メモ帳 | 可 | 日本語候補が常に 3 つ（英単語入力では英字候補も追加され、`nihongo` は `4:nihongo`）。`Tab`/`↓` で前進、`↑` で後退、巡回する |
| T-04 | `Esc` で確定取消 | メモ帳 | 可 | 候補表示中の `Esc` で生ローマ字に戻る。アプリ側に変換後が残らない。変換中の Backspace は読みから 1 かな削除して構成中へ戻る（SPEC 5.3） |
| T-05 | `Enter` 確定でアプリに日本語が出る | メモ帳/VSCode/ブラウザ | 可 | 3 アプリで文字化け・脱落・二重挿入なし。カーソル位置が確定位置 |
| T-06 | タイポ補正の目視確認 | メモ帳 | 半自動 | 異綴り・n/m・促音・小書きが正しく救済。疑わしいフラグが立つ |
| T-07 | **高速入力のキー取りこぼし**（SPEC 5.3） | エディタ＋3 アプリ | 可 | 200 文字 × 10 反復で欠け 0・余剰 0・順序入れ替わり 0 |
| T-08 | 英数切替 | 3 アプリ | 可 | 切替後 1 打鍵目から正しいモード。和英混在で欠け・混入なし |
| T-09 | **TSF TIP 実機 E2E**（`tsuzuri_tsf.dll`） | メモ帳/VSCode/Edge | 可 | 登録・言語プロファイル設定後に TIP がアプリへロードされ、確定・Esc 取消・候補選択・候補表示・学習辞書・JIS 配列・未確定下線が実機で成立する |
| T-10 | **タスクトレイ常駐・設定画面** | デスクトップ常駐 | 可 | `--settings` の画面表示・設定の保存/再読込/キャンセル、既定値なし・リモート送信注意の表示、トレイ登録・メニュー・モード切替・設定起動・終了が実機で成立する。設定画面のタイトル・ラベル・更新ステータスとトレイメニュー・ツールチップに現在版が表示される |
| T-11 | **実モデル E2E**（llama.cpp + 最終 GGUF） | 検証エディタ／メモ帳 | 可（opt-in） | 固定版の llama-server.exe と最終 GGUF を SHA-256 検証して取得し、サイドカー有効の tsuzuri-win で実モデル変換（nihongo→日本語、ashita→明日）・/metrics 増加・TSF 経由の実モデル変換が成立する。同梱インストーラ経由（T-11I）も別途検証 |
| T-12 | **自動アップデート E2E** | インストール済みアプリ／TSF | 可（必須ゲート） | 旧→新の自己更新（署名・SHA-256 検証）、設定・学習辞書の保持、更新後の TSF 変換、ロールバック drill、auto_apply の挙動が成立する |
| T-13 | **JIS キーボード配列の記号入力** | 検証エディタ／メモ帳（TSF） | 可 | US 配列のベースライン（`@` `_`）に加え、KBD106.DLL の JIS 配列で `_ @ [ ] : ; - ^ \` が `_@「」:;ー^\` と崩れずに確定し、JIS でもローマ字変換ができる |
| T-14〜T-17 | **IME 競合・Backspace・フォーカス・二重入力** | 検証エディタ／メモ帳（TSF） | 可（opt-in） | MS-IME と Tsuzuri TIP / 低レベルフックの競合で二重入力がない、MS-IME A モードではフックが処理する、変換中/確定後の Backspace の区別、フォーカス変更・マウスクリック・外部削除（Ctrl+A+Delete）で前の文が混入しない、構成中の Left/Delete/Ctrl+A で未確定を破棄して素通し、前のフォームの文が反復しない |
| T-18 | **連続文の非復唱（実モデル）** | 検証エディタ／メモ帳（TSF） | 可（real-model opt-in） | 実モデル（zenz-v3.2-small-tsuzuri-typo）で同一入力欄・フォーカス移動なしに文A→文B を連続確定し、B に A の文が混入・復唱されない（A は全体で 1 回のみ）。フックと TSF の両方 |
| T-19 | **英単語候補・F10 即時英字確定** | 検証エディタ／メモ帳（TSF） | 可 | `google`+Space で `google`/`Google` が候補（日本語候補も保持）、Tab/↓ で選択、Enter で確定。`google`+Enter 直接確定、`google`+日本語の混在、F10 で生 ASCII 即時確定（辞書外・ローマ字・変換中）、未入力時は素通し |

T-01〜T-06, T-08, T-09 は SPEC 5.1 / 3.3 の受け入れ確認。T-07 が本計画の追加項目（SPEC 5.3）。
T-10 は後から追加されたタスクトレイ常駐・設定画面機能の実機確認（計画の追加項目）。

---

## 2. T-07 高速入力のキー取りこぼし検証

### 2.1 ねらい

打鍵が速いときに、**キーが 1 文字も欠けないこと**を測る。
これは「ローマ字のタイプミス補正」（SPEC 5.2、DP が誤りを救う話）とは**別問題**。
対象は「打ったのに消える」現象であり、補正で救ってよい類のものではない。

### 2.2 試験マトリクス

| 軸 | 水準 |
|---|---|
| 入力速度 | 25 文字/秒（目標の 20〜30 の中央）、50 文字/秒、100 文字/秒 |
| 文字列 | ローマ字 200 文字。`-Seed` 固定で毎回同一（再現可能） |
| 反復 | 各条件 10 回 |
| 変換エンジン | `local-llm`、`fixed-dummy` |
| IME モード | `Direct`（素通し）、`Hiragana`（変換込み） |
| 受け側 | テスト用エディタ（自前ウィンドウ）、メモ帳、VSCode、ブラウザ |
| 追加負荷 | 間隔 0 のバースト送信（キュー限界の確認。合否対象外・記録のみ） |

最小の合格判定セットは「エディタ × 2 エンジン × 3 速度 × 10 反復 = 60 本」。
3 アプリは同条件を 3 反復ずつ追加で回す（アプリ差の検出用）。

### 2.3 合否基準

各 1 本（200 文字）について、次をすべて満たすこと。

1. 欠け文字数 = 0
2. 余剰文字数 = 0
3. 順序入れ替わり = 0
4. 送信イベント数 = `SendInput` の受理数（200 文字 × down/up + 確定 Enter 2 = 402）
5. フック受信（keydown）数 = 201（200 文字 + 確定 Enter 1）。ログが取れる場合のみ

合格は**全条件・全反復で 0**。1 本でも欠けが出たら FAIL とし、2.6 の切り分けを実施して原因を特定する。
「ほぼ 0」「99.9% 通った」は合格にしない。

補助指標（合否には使わないが必ず記録）: 打鍵開始から最終文字が出るまでの時間、1 文字あたり最大遅延、変換待ちで滞留した文字数。

### 2.4 計測方法（3 系統の突合）

| 系統 | 取得元 | 何が分かるか |
|---|---|---|
| 送信側 | `SendInput` の戻り値（挿入された `INPUT` 数） | OS が受け付けたか。フックに届く前の欠け |
| フック側 | `--test-trace-log` の JSONL（`hook_key` の `seq`/`run_keys`/`consumed`、`summary`） | フックが受けたか。DP/送出前の欠け |
| 受信側 | アプリ／テスト用エディタから読み出したテキスト | 最終的に文字が出たか |

突合の読み方（イベント数は keydown/keyup の 2 倍。**キー数は 200 文字＋Enter＝201**）:

- `送信 > 受理` → **SendInput / OS 側**の問題（UIPI・セッション分離・キュー溢れ）
- `受理 = 送信(402)` だが `フック受信 < 201` → フックの受理判定・`translate_vk` で落ちたキーがある
  （トレースの `decision` が `ignore_*` の行を見る。テストモード OFF や `-SendMode unicode` の疑い）
- `フック受信 = 201` だが受信文字列に欠け → **DP 処理の追いつき遅れ**か**送出側の取りこぼし**
- 受信文字列が期待と違う（欠け無しのままで位置ズレ等）→ **変換・同期・挿入位置**の問題
- すべて一致 → 取りこぼしなし（PASS）

200 文字を打ったあと、**`Enter` を 1 回送って確定させる**（Tsuzuri は変換結果を確定操作で
アプリへ出すため）。この Enter は 200 文字には数えず、送信イベント数には含める。
確定しない場合、受信欄は空のままで「欠け 200」と区別が付かない。

Direct モードなら期待値は送信したローマ字そのもの、Hiragana モードなら変換後の文字列になる。
どちらで測ったかを 1 行に残す（`docs/TESTS.md` 2.9 の 1）。

受信側の読み出しは、テスト用エディタならコントロールのテキストを直接読む。
メモ帳/VSCode/ブラウザは `Ctrl+A` → `Ctrl+C` → クリップボードを読む（試験前に空にする）。

### 2.5 文字列差分の判定

送信した文字列（期待）と受信した文字列（実際）を文字単位で LCS 対応付けし、次を数える。

- **欠け**: 期待にあって対応が付かない文字
- **余剰**: 実際にあって対応が付かない文字
- **順序入れ替わり**: 多重集合が同じで並びだけ違う場合の、位置が食い違う文字数

ログには最初の不一致位置と、その前後 12 文字（`^` で位置指し）を残す。全 200 文字を目で追わなくて済むようにする。

### 2.6 切り分け（欠けが出たとき）

| 症状 | 原因候補 | 追加で見るもの |
|---|---|---|
| 送信受理数が足りない | SendInput 失敗、UIPI、対象が管理者権限 | `GetLastError`、対象プロセスの整合性レベル |
| 受理したがフック受信が少ない | フックコールバックの処理落ち、フックのタイムアウトで OS が外した | フック受信の連番の欠番、`LowLevelHooksTimeout` |
| フック受信は足りるが受信文字が少ない | DP の追いつき遅れ、変換待ちで次の打鍵を飲む | 1 文字あたり遅延の推移、打鍵終了後に遅れて出る文字の有無 |
| 文字数は合うが順序・位置が違う | 送出の同期不良、確定前に次の打鍵を処理 | 挿入位置のログ、候補確定と打鍵の時系列 |
| 特定アプリだけで起きる | アプリ側の入力処理、IME との競合 | メモ帳で再現するか、IME オフで変わるか |

各切り分けは「再現手順 1 行 + 観測値」で記録する。原因が実装側なら、入力実装へ具体的な再現条件を渡す。

### 2.7 速度の与え方（pacing の精度）

- 25 / 50 文字/秒は `Stopwatch` のスピン待ちで間隔を作る（`Start-Sleep` は分解能 15ms 程度で 100 文字/秒に足りない）。
- 100 文字/秒（10ms 間隔）は実測間隔をログに残し、中央値が目標 ±20% に収まっていることを確認する。外れていたら「その速度では測れていない」と記録する。
- バーストは 1 回の `SendInput` に 400 イベント（200 文字 × down/up）を詰めて送り、その後に確定 Enter を送る。

### 2.8 試験用フックモードと妥当性ゲート（重要）

通常起動では、フックは `LLKHF_INJECTED` 付きの入力をすべて捨てる
（`crates/tsuzuri-win/src/hook_policy.rs` の `evaluate_hook_event`）。
自分が出す `SendInput` を取り込まないための正しい防御だが、**このまま本試験を回すと打鍵は
Tsuzuri を通らずアプリへ素通しされ、「欠け 0」という中身のない PASS が出る**。

そのため実装に試験専用の**注入受理モード**と**JSONL トレース**が入った（commit `fed575d`、すべて既定 OFF）。

#### 2.8.1 試験用オプション（すべて既定 OFF）

| 用途 | CLI | 環境変数 | `tsuzuri.toml` |
|---|---|---|---|
| 外部注入を受理 | `--test-accept-injected` | `TSUZURI_TEST_ACCEPT_INJECTED=1` | `[test] accept_injected = true` |
| トレース有効 | `--test-trace` | `TSUZURI_TEST_TRACE=1` | `[test] trace_enabled = true` |
| トレース出力先 | `--test-trace-log <path>` | `TSUZURI_TEST_TRACE_LOG=<path>` | `[test] trace_log_path = "..."` |

- 受理されるのは `dwExtraInfo` が自己署名でない外部注入。ハーネスの `SendInput` は `dwExtraInfo = 0` なので受理される。
- Tsuzuri 自身の送出には `dwExtraInfo = TSUZURI_SENDINPUT_SIGNATURE`（`0x5453_5A52`）を刻印し、
  **モードに関係なく常に自己除外**する。注入受理モードでも自分の出力を入力として取り込まない（ループしない）。
- 環境変数は `1|true|yes|on` で有効、`0|false|no|off` で無効。
- `--test-trace-log <path>` は `--test-trace` を含む（指定だけで有効）。出力先未指定でトレース有効なら stderr へ出る。
  **ハーネスから読むには必ずファイルパスを指定する。**
- 実装側の単体試験: `hook_policy.rs` に受理判定・署名自己除外・トレースの試験がある
  （入力実装の報告では `cargo test --workspace` 45 passed。本担当は開発機に cargo が無く未実行）。

#### 2.8.2 起動と実行例

```powershell
# 端末 A: 注入受理＋JSONL トレース有効で Tsuzuri を起動
cargo run -p tsuzuri-win -- --test-accept-injected --test-trace-log .\tsuzuri-trace.jsonl

# 端末 B: ハーネス（vk 送り・トレース突合あり）
powershell.exe -STA -NoProfile -File .\tools\win\keydrop\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -Rates 25,50,100 -Repeat 10 `
    -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'
```

- 先に Tsuzuri を起動してからハーネスを実行する（ログファイルが無いとフック数 -1 ＝突合スキップ）。
- `-SendMode vk` は必須（Unicode 注入は `VK_PACKET` で届き `translate_vk` が扱わない。2.9 の 5）。
- LLM 変換はフック内で同期実行される。`-SettleMs`（既定 5000）が変換タイムアウト（既定 5000）より
  短いと、トレースが書かれる前に読み終えて突合が空になる。LLM 条件では `-SettleMs` を長めにする。

#### 2.8.3 トレース JSONL の読み方

1 イベント 1 行。`event` は `hook_key`（フックが受けた keydown）と `send_input`（Tsuzuri 自身の確定送出）。

| フィールド | 意味 |
|---|---|
| `hook_key`: `seq` / `run_keys` | 累積受信数 / 直近 Enter 以降の受信数。**Enter の行は 201 を書いた後に 0 へリセット** |
| `hook_key`: `vk` / `scan` / `flags` / `extra_info` | 受けたキー。`decision` は `accept_physical` / `accept_external_injected` / `ignore_self_injected` / `ignore_external_injected` |
| `hook_key`: `consumed` | フックが飲み込んだか（`PassThrough` なら false） |
| `send_input`: `sent_events` / `accepted_events` / `unicode_chars` | Tsuzuri が確定で出した Unicode 送出（**ハーネスの入力とは別物**） |
| 共通: `summary` | `hook received keys=<run_keys> send_input_accepted=<n> unicode_chars=<m>` |

- 1 反復 = ローマ字 200 文字（keydown 200）＋確定 Enter（1）＝ **201**。Enter 行の `run_keys` が 201。
  ハーネスの `HookPattern 'hook received keys=(\d+)'` は反復ごとの増分の最終値＝201 を拾う。
- トレースは「フックが受けた側」。送信側（ハーネスの CSV `Accepted`）と並べて 2.6 で切り分ける。

#### 2.8.4 妥当性ゲート（ハーネスが自動で行う）

ハーネスは試験前に `kakikukeko` を 10 文字＋Enter で送り、変換されているかを確かめる
（`-SkipSmokeCheck` で回避可）。満たさなければ **終了コード 2 で停止**する。

1. 受信が空 → 測定不能（起動・フック・確定のいずれかが動いていない）
2. 受信が `kakikukeko` のまま → 測定不能（`--test-accept-injected` が付いていない、または `-SendMode unicode`）
3. 受信がひらがな/漢字 → 有効。本試験へ進む

`Direct` モードで測るとき（2.9 の 1）は期待が逆になるため `-ImeMode direct` を付ける
（素のローマ字がそのまま出れば有効、変換されていたら測定不能）。

### 2.9 前提条件・要確認事項

1. **どのモードで測るか（2 水準で行う）**。実装は `Ctrl+Space`（または半角/全角キー）で
   `Direct`（素通し）と `Hiragana`（変換）を切り替える。切替は**手動**で行う
   （ハーネスはモード切替を送らない。テストモード中は注入した `Ctrl+Space` も受理されるが、
   手動で確実に合わせる）。
   - **Direct**: 打鍵はそのままアプリへ渡る（`ImeAction::PassThrough`）。受信文字列 = 送信文字列に
     なるので、**文字列レベルの差分がそのまま使える**。フック／OS／`SendInput` 側の取りこぼしを
     直接検出できる。まずはこちらで 0 欠けを確認する。
   - **Hiragana**: DP・変換・確定まで含む。アプリに出るのは変換後なので、期待値は
     `-ExpectedFile` に用意した確定結果（同じ文字列を `tsuzuri-win --sim` に流したもの）と比べるか、
     フックのトレースログと突合する。変換器の正しさに依存する点に注意。
   - ハーネスには `-ImeMode direct|hiragana` で「いまどちらか」を伝え、妥当性ゲートの期待値を変える。
     どちらで測ったかをレポートに必ず書く。
2. **CI の対話セッション**。`windows-latest` でグローバルフックとフォアグラウンド入力が動くかは未検証。不可なら実機で回す。
3. **管理者権限の差**。管理者として動くウィンドウには UIPI で入力が届かない。試験は非管理者で統一する。
4. **IME**。Windows の IME をオフにした状態を基本とし、オン条件は別途（T-08 の一部）。
5. **`KEYEVENTF_UNICODE` はフックに `VK_PACKET`（0xE7）として届く**。
   `WH_KEYBOARD_LL` は注入された Unicode 入力を `vkCode = VK_PACKET`、`scanCode = 文字コード` で渡す。
   Tsuzuri のフックが VK コードだけを見て文字を組み立てている場合、この入力は**キーとして認識されない**。
   そのため「フックが受けたか」を測るときは、送り方を仮想キー（`-SendMode vk`）にする。
   Unicode 送信は「アプリに文字が届くか」の確認用と割り切る。どちらで測ったかをレポートに書く。

### 2.10 T-09 TSF TIP（`tsuzuri_tsf.dll`）の実機 E2E 手順

低レベルフックの `tsuzuri-win` とは別に、TSF TIP COM DLL が実アプリで本当に入力できるかを、受信した
文字列で判定する（`tools/win/acceptance/Invoke-TsfE2E.ps1`、PowerShell 5.1 + 対話デスクトップ）。

1. `cargo build -p tsuzuri-tsf --release` → `regsvr32 /s target\release\tsuzuri_tsf.dll`
   - 確認: `HKLM\SOFTWARE\Classes\CLSID\{7D3A6A21-…}\InprocServer32` が DLL を指す、
     `HKLM\SOFTWARE\Microsoft\CTF\TIP\{7D3A6A21-…}\LanguageProfile\0x00000411\{7D3A6A22-…}` が存在。
2. TIP を言語プロファイルとして設定する（Windows PowerShell 5.1 の International コマンドレット）:
   - `InputMethodTips = 0411:{CLSID}{ProfileGUID}`（例: `0411:{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}`）。
   - `New-WinUserLanguageList ja-JP` の `InputMethodTips` をクリアして上記 1 つにし、`Set-WinUserLanguageList -Force`。
     続けて `Set-WinDefaultInputMethodOverride -InputTip <同上>`。
   - 確認: `Get-WinUserLanguageList` にその tip が入る。
3. メモ帳（classic `notepad.exe`）を起動してフォーカスし、`Get-Process notepad` の `Modules` に
   `tsuzuri_tsf.dll` がロードされていることを確認する（＝ TIP がそのプロセスで有効）。
4. `SendInput`（仮想キー）でローマ字を打鍵し、確定は **WM_GETTEXT（Edit コントロールの文字列）と
   Ctrl+A→Ctrl+C のクリップボード**の両方で読む（構成中の文字は Edit に入らないため、判定は確定後に行う）。
5. 判定項目（TSF-01〜TSF-18、`report.md` 参照）:
   - 登録 / 言語プロファイル設定 / アプリへの DLL ロード
   - `nihongo` + Enter → **日本語**（メモ帳・Edge・VSCode）
   - Space → Down → Enter → 2 番目の候補 **にほんご**（候補切替がコアで動く）
   - Esc → Enter → 取消で生ローマ字 **nihongo** / Esc ×2 → 入力破棄
   - **候補ポップアップの可視化**: Space の前後で、可視トップレベルウィンドウ（EnumWindows）と
     アプリの UIA サブツリーを比較し、候補 UI が新たに現れるか（＋スクリーンショットを保存）
   - 学習辞書 `%APPDATA%\tsuzuri\learning.json` に `nihongo → 日本語` が記録され、再入力で優先される
   - **JIS 配列（TSF-19）**: メモ帳で `_ @ [ ] : ; - ^ \` のキーを送り、Shift+Enter で `_@「」:;ー^\` が確定すること。ランナーの `00000411` は既定で KBDJPN.DLL（US 配列と同じ VK マップ）を指すため、試験前に `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\00000411` の `Layout File` を `KBD106.DLL` に切り替え、終了時に元へ戻す
   - **未確定下線（TSF-20）**: `GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER`（`{046B8C80-1647-40F7-9B21-B93B81AABC1B}`）の Category 登録を確認し、構成中（点線）・変換中（実線）のスクリーンショット `tsf-underline-composing.png` / `tsf-underline-converting.png` を保存する
   - **VSCode**（`-CodeExePath` にポータブル版 `Code.exe` を渡した場合）: Code.exe への DLL ロード、`nihongo` + Enter → 日本語、Space で候補ポップアップ、Space → Down → Enter → にほんご、学習辞書への記録と学習優先、Esc → Enter → 生ローマ字 nihongo。VSCode フェーズの前後に学習辞書をリセットし、`--user-data-dir` / `--extensions-dir` を一時フォルダにして独立性を保つ。
6. 終了時に言語リストを元に戻し `regsvr32 /u /s` で登録解除する（`-KeepRegistered` で残す）。

注意:
- TSF DLL はアプリのプロセス内で動く。設定（`TSUZURI_*` 環境変数・`%APPDATA%\tsuzuri\tsuzuri.toml`）は
  起動したアプリの環境を継承する。テストは `TSUZURI_*` を消して固定ダミー（未設定時フォールバック）で行う。
- 学習辞書は `%APPDATA%\tsuzuri\learning.json` の既定パスを使う。テスト開始時に消しておく。
- 候補ポップアップの判定は「新たな可視ウィンドウ」または「UIA のリスト/リスト項目に候補文字が入る」の
  観測。観測できなければ FAIL とする（テストが通らない機能を PASS にしない）。
  実測ではクラス名 `TsuzuriTsfCandidatePopup`・タイトル `Tsuzuri: 1:日本語 2:にほんご 3:ニホンゴ` の
  非アクティブ化ウィンドウが Space 後に新規出現し、UIA にも Pane として同じ文字列が観測された（4.1.4）。


### 2.11 T-10 タスクトレイ常駐・設定画面の実機 E2E 手順

`tsuzuri-win.exe --settings`（設定画面）と常駐モード（トレイ）を、実際のウィンドウ・コントロール・
シェル登録・設定ファイルで検証する。PowerShell 5.1 + 対話デスクトップで `Invoke-TraySettingsE2E.ps1` を実行する。

1. 既存の `tsuzuri-win` が無いことを確認し、`%APPDATA%\tsuzuri\tsuzuri.toml` をバックアップして消す
   （スクリプトが終了時に復元する）。
2. `--settings` で起動し、`TsuzuriSettingsWindowClass` / タイトル `Tsuzuri 設定` の可視ウィンドウと
   全コントロール（Edit 101〜111、Combo 103/113、Check 105/112、Button 201/202、ラベル一式）を確認。
3. 未設定時の初期値が空（リモート URL・モデル・API キー・サイドカーパス等）で、既定値が埋め込まれていないこと、
   sidecar OFF / learning ON / combo 0 であること、リモート送信注意と推奨例のラベルが見えることを確認。
4. 値を変更（リモート URL・モデル・jinen_zenz・ダミー API キー・sidecar 有効/各パス/ポート/追加引数・
   commit_hiragana・learning OFF）して保存 → 確認ダイアログの保存先・注意・再起動案内を確認 →
   `%APPDATA%\tsuzuri\tsuzuri.toml` の内容（全項目と未変更項目の保持）を検査。
5. `--settings` を再実行し、非秘密項目が表示され API キー欄が ES_PASSWORD でマスクされていること、
   無編集のまま保存し直しても API キー等が保持されること（ラウンドトリップ）を確認。別の起動でキャンセルし、
   exit 0・設定ファイルのハッシュ不変を確認。
6. 常駐起動（`--config tray-test.toml`）で非表示の `TsuzuriTrayHostClass` ウィンドウとプロセス生存、
   トレイアイコンがシェルに登録されていること（`Shell_NotifyIconGetRect` が `S_OK` で画面内の矩形）を確認。
7. トレイの右クリック通知（`WM_APP+101` に `WM_RBUTTONUP`）を送ってメニューを開き、項目
   （`id=1001` 現在のモードに応じた文言、`1002` 設定を開く、区切り、`1004` 終了）を確認して Escape で閉じる。
8. `WM_COMMAND 1001` を送って あ→DIRECT→あ とメニュー表示が変わることを確認。`1002` で同プロセスの設定画面が開き、
   保存先表示が `--config` の `tray-test.toml`・学習 OFF を反映し、1.2 秒後も可視のままであること、
   キャンセル後も常駐プロセスとトレイが生存し設定ファイルが不変であることを確認。
9. `1004` で終了し、exit 0・ウィンドウ消滅・`Shell_NotifyIconGetRect` の失敗（解除）・プロセス消失を確認。

注意:
- トレイの右クリック通知・メニューコマンドは、実マウスではなくトレイホストウィンドウへのメッセージ
  （Shell が通知領域クリックで送るものと同じコールバックメッセージ）と `WM_COMMAND` で駆動する。
  `Shell_NotifyIconGetRect` はシェルへの実登録を直接確認するもの。設定画面の値変更はコントロールへの
  `WM_SETTEXT` / `BM_SETCHECK` / `CB_SETCURSEL` で行い、保存・キャンセルは `WM_COMMAND` で起動する。
- API キーはダミー値のみ使用し、実キーは使わない。外部 URL は届かない `.invalid` ドメインで、外部通信は行わない。
- パスワード付き Edit（ES_PASSWORD）の内容は他プロセスから `WM_GETTEXT` で読めない（空が返る）ため、
  再読込後の API キーは「マスク表示（ES_PASSWORD スタイル）」と「無編集で保存し直しても値が保持されること」で確認する。


### 2.12 T-11 実モデル E2E の手順（llama.cpp + 最終 GGUF）

stub/dummy ではなく、配布用の実 `llama-server.exe` と最終 GGUF（`zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`）で
Windows 実機の変換を確かめる。`windows-acceptance.yml` の `real-model` ジョブ（`run_real_model=true` の opt-in、既定 OFF）が実行する。

やること（CI ワークフロー + `Invoke-RealModelE2E.ps1`）:
1. llama.cpp **b13712** の Windows CPU x64 ビルド `llama-b13712-bin-win-cpu-x64.zip` を公式リリース
   `https://github.com/ggml-org/llama.cpp/releases/download/b13712/llama-b13712-bin-win-cpu-x64.zip` から取得し、
   SHA-256 `6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a` を検証して展開する
   （`llama-server.exe` の SHA-256 は実行時にログへ記録）。
2. モデルを GitHub API `GET /repos/Fogrexon/tsuzuri/releases/tags/v0.2.0` で資産 ID を引き、
   `GET /repos/Fogrexon/tsuzuri/releases/assets/<id>` に `Accept: application/octet-stream` と
   `Authorization: Bearer $GITHUB_TOKEN` を付けてダウンロードし、SHA-256
   `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`・98,973,216 bytes を検証する
   （トークンはログへ出さない）。
3. `tsuzuri-win.exe --config <作った TOML> --test-accept-injected --test-trace-log <trace>` を起動する。
   設定は `[engine]` の `model`・`prompt_format = "jinen_zenz"`、`[sidecar]` の `enabled = true`・
   `binary_path=<llama-server.exe>`・`model_path=<gguf>`・`model_sha256`・`port=<空きポート>`・
   `extra_args = ["--ctx-size","512","--metrics","--no-webui"]`・`startup_timeout_ms=120000`、
   `[learning]` の `enabled = false`。
4. 実測:
   - `/health` 200、`/v1/models` に GGUF がロードされている（`n_vocab=6000`, `n_ctx=512`, `n_params=90450432`）
   - `llama-server.exe` が tsuzuri-win の子プロセスとして起動し、コマンドラインにモデルパス・`--port`・`--metrics` がある
   - テスト用エディタに `nihongo` + Enter → **日本語**、`ashita` + Enter → **明日**（FixedDummy の辞書に無い語）
   - `llama-server` の `/metrics` の `llamacpp:prompt_tokens_total` / `llamacpp:n_decode_total` が変換ごとに増加
   - `ashita` + Enter を 5 回反復し、すべて「明日」で成功。Enter→確定の所要時間を記録し p50 / p95 を参考値として出す
   - トレイの終了コマンド（`WM_COMMAND 1004`）で tsuzuri-win が exit 0、子 llama-server も終了しポートが閉じる
5. TSF 経由（`-TsfDllPath` 指定時）: tsuzuri-win 停止後にテスト自身が `llama-server.exe` を単独起動し
   （`--ctx-size 512 --metrics --no-webui`）、`regsvr32 /s tsuzuri_tsf.dll` → ja-JP の入力プロファイル設定 →
   メモ帳を `TSUZURI_ENDPOINT=http://127.0.0.1:<port>`, `TSUZURI_MODEL=zenz-v3.2-small-tsuzuri-typo`,
   `TSUZURI_PROMPT_FORMAT=jinen_zenz`, `TSUZURI_LEARNING_ENABLED=false` の環境で起動して
   `nihongo` + Enter → **日本語**、`ashita` + Enter → **明日** を確認する。
   llama-server の stderr ログに推論ログ（`prompt eval time` 等）が出ること、`/metrics` が増えることも確認する。
   終了時に言語リスト復元・`regsvr32 /u`・notepad と llama-server を停止する。

注意:
- サイドカーの llama-server は実装で `Stdio::null` として起動される（`crates/tsuzuri-core/src/sidecar.rs`）ため、
  サイドカー自身の stdout/stderr ログは収集できない。実モデルが応答した証跡は `/metrics` の増加・
  `/v1/models`・子プロセス・`engine="LocalLlama"` のログ・FixedDummy に無い語（`ashita`→`明日`）の変換結果で判定する。
  TSF フェーズの llama-server はテストがリダイレクト付きで直接起動するため stderr ログも確認できる。
- CPU ランナーの速度は参考値（合否は機能面中心）。実モデルの広範な変換品質・速度評価は本項目の対象外。
- 秘密鍵/API キーは使わない。GITHUB_TOKEN は標準の `${{ github.token }}`（contents: read）のみでログへ出さない。


### 2.13 T-11 インストーラ経路（T-11I）の手順

自己完結インストーラ（`Tsuzuri-Setup-0.3.0.exe`、108,119,594 bytes、SHA-256
`1dfdedb34a89f0e224b4ff038f227cd471bbecf0c908251a8ef4bb9af3d9e0a5`）を実機で入れ、
手動設定なしで同梱の `llama-server.exe` + 最終 GGUF が動くことを確認する。
`windows-acceptance.yml` の `real-model` ジョブ（`run_real_model=true`）で、
GitHub API（private Release、`${{ github.token }}`）から資産を取得して実行する。

1. 前提: 管理者権限、既存の `tsuzuri-win` / `llama-server` なし。`%APPDATA%\tsuzuri\tsuzuri.toml` と
   `learning.json` を退避して削除（終了時に復元）。既存インストールがあればアンインストール。
2. `Tsuzuri-Setup-0.3.0.exe /S` を実行し exit 0 を確認（マシン単位で `%ProgramFiles%\Tsuzuri`、HKLM 登録、TSF DLL 登録）。
3. 同梱物（`tsuzuri-win.exe` / `tsuzuri_tsf.dll` / `llama-server.exe` / DLL / VC++ ランタイム / `models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` /
   ドキュメント・ライセンス）の存在、GGUF のサイズ 98,973,216 bytes と SHA-256、`llama-server.exe` の SHA-256
   `f73f616139e260b58e1d66f5621f739fb866d039e986bc04aed04d8eaa54bf42` を確認。
4. 初回に生成される `%APPDATA%\tsuzuri\tsuzuri.toml` の内容を確認:
   `[engine] model = "zenz-v3.2-small-tsuzuri-typo"`, `prompt_format = "jinen_zenz"`,
   `endpoint = "http://127.0.0.1:18080"`, `timeout_ms = 30000`、
   `[sidecar] enabled = true`, `binary_path = '<install>\llama-server.exe'`, `model_path = '<install>\models\...gguf'`,
   `model_sha256`, `host = "127.0.0.1"`, `port = 18080`, `extra_args = ["--ctx-size","512","--metrics","--no-webui","-t","4"]`,
   `startup_timeout_ms = 120000`。
5. インストール済み `tsuzuri-win.exe` を `--config` なし・`TSUZURI_*` 環境変数なしで起動（テスト用に
   `--test-accept-injected --test-trace-log` のみ付与）し、`/health` 200、子 `llama-server.exe` が
   インストール先の exe とモデルで起動（`/v1/models` の `n_vocab=6000`）、`engine="LocalLlama"` を確認。
6. 検証エディタで `nihongo` + Enter → **日本語**、`ashita` + Enter → **明日**、`/metrics` の
   `prompt_tokens_total` / `n_decode_total` 増加、反復 p50/p95、30 字（カタカナ 30 字）の
   `/v1/completions` 応答 p50/p95（参考値、300ms 目標は合否条件にしない）を記録。
7. 同じ生成設定・同梱 TSF DLL で、メモ帳の TSF 経由 `nihongo`→日本語、`ashita`→明日、`learning.json` への記録を確認。
8. トレイ終了（`WM_COMMAND 1004`）で exit 0・子 `llama-server.exe` 終了・ポート 18080 閉鎖を確認。
9. アップグレード: 設定に印（`# sentinel-t11i-upgrade`）を付け、同じインストーラを `/S` で再実行 →
   exit 0、設定・学習辞書のハッシュ不変、TSF 再登録、DisplayVersion 0.3.0。
10. アンインストール: `uninstall.exe /S` → exit 0、同梱物・TSF CLSID/TIP・Uninstall キー削除、
    `%APPDATA%\tsuzuri\tsuzuri.toml` と `learning.json` は残ることを確認。

注意:
- インストーラは TSF TIP を登録するが、ja-JP の入力プロファイル設定はインストーラではなくテストが行う（TSF E2E と同じ）。
- TSF の実モデルは、tsuzuri-win が起動して同梱サイドカー（18080）が動いている状態で、生成設定の
  `endpoint = "http://127.0.0.1:18080"` を TSF が使うことで成立する（TSF bridge 自身はサイドカーを起動しない）。
- アンインストールで `tsuzuri_tsf.dll` が explorer.exe / powershell.exe 等にロードされていると
  `Delete` が失敗して DLL が残る（2026-12-26 実測。入力発布へ修正依頼済み）。


### 2.14 T-12 自動アップデート E2E の手順

`windows-acceptance.yml` の `update` ジョブ（**必須ゲート**、`run_*` 入力ではスキップされない）が実行する。
旧版（0.3.0）と新版（0.3.1）のインストーラを CI でビルドし、テスト用 Ed25519 鍵で署名した
`latest.json` / `latest.json.sig` をローカル HTTP サーバで配信して、アプリの updater を通しで検証する。

1. 旧版・新版・壊した版（NSIS で exit 1 にするだけの exe）のインストーラを用意し、`updater_e2e_sign.py keygen` で
   使い捨て Ed25519 鍵を作る。`manifest` サブコマンドで installer の SHA-256・size・signature と
   `latest.json.sig` を生成する（本番の署名鍵は使わない）。
2. 旧版を `/S` でインストールし、`%APPDATA%\tsuzuri\tsuzuri.toml` に `[update] auto_check=true, auto_apply=false,
   manifest_url=http://127.0.0.1:18081/update-new/latest.json, public_key_override=<テスト公開鍵>` を追記。
3. 旧版アプリを起動し、バックグラウンド確認（起動 3 秒後）が新版を見つける（ログ `new verified Tsuzuri update available`）が、
   `auto_apply=false` のためインストール版は旧版のままであることを確認。TSF で `nihongo`→日本語 を確定し
   `learning.json` を作る（更新前の状態）。
4. トレイの `WM_COMMAND 1006`（「v0.3.1 に更新...」）で手動適用 → 署名・SHA-256 検証、ヘルパー経由の `/S`、
   新版の起動を確認。インストール版 0.3.1、exe の SHA-256 が新版ビルドと一致、設定・学習辞書のハッシュ不変、
   新版アプリで TSF `nihongo`→日本語・`ashita`→明日 を確認。
5. ロールバック drill: `[update] manifest_url` を `update-broken/latest.json`（version 0.3.2、壊した installer）に
   変えてアプリを再起動 → 確認 → `WM_COMMAND 1006` → インストーラ exit 1 → ヘルパーがロールバックし
   「Tsuzuri アップデート失敗（ロールバック）」ダイアログを出す。ダイアログを OK で閉じ、旧版のまま・exe/DLL が
   戻ること・設定/学習辞書が不変であることを確認。
6. `auto_apply=true` の確認: 旧版を再インストールし、`[update] auto_apply=true` / 新版マニフェストに設定して起動 →
   手動操作なしで 0.3.1 に更新されることを確認。
7. 後片付け: アプリ・HTTP サーバ停止、`uninstall.exe /S`、`%APPDATA%` を退避から復元。

注意:
- テスト用の鍵・マニフェストは毎回生成する使い捨てで、本番の `TSUZURI_UPDATE_SIGNING_KEY` / 公開鍵は使わない。
- インストーラのビルドには NSIS（`choco install nsis`）と llama.cpp b13712 / GGUF のダウンロードが必要。
- 2026-12-26 の初回実行では、TSF DLL が explorer.exe / powershell.exe にロードされていると
  **アップグレードで `tsuzuri_tsf.dll` が上書きされず旧 DLL のまま残り、ロールバックの DLL コピーも失敗する**ことが判明した（4.1.7）。


### 2.15 T-14〜T-17 IME 競合・Backspace・フォーカス・二重入力 E2E の手順

`windows-acceptance.yml` の `ime-interaction` ジョブ（`run_ime_interaction=true` の opt-in）で
`tools/win/acceptance/Invoke-ImeInteractionE2E.ps1` を実行する。入力実装の IME 競合・二重入力・
Backspace 修正（`afea0e5`）後に実行し、2026-12-27 に 13/13 PASS（4.1.8）。

テスト環境の注意:
- ランナーの MS-IME は英数モードで起動するため、T-14 の MS-IME ケースは編集コントロールへ
  `VK_CONVERT`（変換キー）を送ってひらがなモードに切り替えてから打鍵する（`ImmGetContext` は
  TSF 専用コントロールで NULL のため使わない）。
- 「フック」ケースはこの PowerShell スレッドを en-US 配列（`00000409`）に一時切替して低レベルフックが
  キーを処理する状態にする（ja-JP のままだと Tsuzuri TSF TIP が処理してしまう）。終了時に元へ戻す。
- TSF ケースは子プロセスのメモ帳が Tsuzuri TIP を継承するよう、フック段より先に実行する。

1. **T-14 IME 競合**
   - フック（tsuzuri-win）動作中 + **MS-IME** アクティブ（ja-JP の既定 tip）のメモ帳で
     `nihongo`+Space+Enter → MS-IME の変換だけが動き、Tsuzuri 候補ポップアップが出ず、
     trace の `consumed=true` が 0（フックは素通し）。
   - フック + **Tsuzuri TSF TIP** が両方有効なメモ帳で `nihongo`+Enter → `日本語` が 1 回だけ
     （二重入力・二重変換なし、trace の `consumed=true` が 0）。
   - Tsuzuri TIP のみ / MS-IME のみでも同様に確認。
2. **T-15 Backspace**
   - 変換中（候補表示中）: `nihongo`+Space+Backspace+Shift+Enter → `にほん`（読みから 1 文字消えて
     ひらがな入力に戻る）。フックと TSF の両方。
   - 確定後: `nihongo`+Enter → `日本語`、Backspace → `日本`（アプリ側で 1 文字削除。フックの trace は
     `consumed=false`）。フックと TSF の両方。
3. **T-16 フォーカス変更**: 2 欄エディタ（フック）／2 つのメモ帳（TSF）で、A に `ashita` を未確定のまま
   入力 → B へフォーカス移動 → B で `nihongo`+Enter → B は `日本語` のみ（A の `あした` が混入しない）。
   固定辞書に「あした」が無いため B は `nihongo`→`日本語` で変換継続を確認する。TSF では A に未確定の
   ひらがなが残る（フォーカス移動時に確定される通常挙動。B への混入が無いことを合否とする）。
4. **T-17 前のフォームの文章が二重に入らない**: A で `nihongo`+Enter → `日本語`、B へ移って
   `nihongo`+Enter → B は `日本語` のみ（前の文が反復・混入しない）。フックと TSF の両方。
   ユーザー報告「前の話の話の話…」の再現手順は、この A→B の連続入力（前の確定文が次の欄の変換に
   混入しないこと）として自動化する。修正前の実装で再現するかは実行時に確認する。
5. **T-16 マウスクリック／入力欄移動**: A を確定（または未確定）→ マウスクリックで別の入力欄
   （フックは 2 欄エディタの B、TSF は横並びにした 2 つのメモ帳の B）へ移動 → B で `nihongo`+Enter →
   B は `日本語` のみ（A の文が混ざらない）。フックは構成中に同じ入力欄の別位置をクリックするケースも確認
   （マウスフック `WH_MOUSE_LL` のリセット）。
6. **T-16 構成中の移動／編集キー**: A で `ashita` を未確定のまま `Left` / `Delete` / `Ctrl+A` を押す →
   未確定を破棄して素通し（フックは trace の `consumed=false`、TSF はインライン未確定が消える）→
   続けて `nihongo`+Enter → `日本語` のみ（前の未確定が混ざらない）。
7. **T-17 外部削除（全選択＋Delete）**: A で `nihongo`+Enter → `日本語` → `Ctrl+A` + `Delete` → 空 →
   `nihongo`+Enter → `日本語` のみ（A の文が混ざらない）。フックと TSF の両方。

### 2.16 T-18 連続文の非復唱（実モデル）E2E の手順

`windows-acceptance.yml` の `real-model` ジョブ（`run_real_model=true` の opt-in）内で
`Invoke-InstallerRealModelE2E.ps1` が実行する（T-11I に追加）。

1. インストール済みアプリ（同梱 llama-server + zenz-v3.2-small-tsuzuri-typo、`use_left_context` 既定 false）を起動する。
2. テスト用エディタで文A `kyouhaiitenkidesune`（今日はいい天気ですね）を入力し Enter で確定する。
3. 入力欄をクリア・フォーカス移動せず、続けて文B `ashitahaamegafuruyoteidesu`（明日は雨が降る予定です）を入力し Enter で確定する。
4. 合否: 確定後の全体テキストで A が 1 回だけ（`countA=1`）、B 部分が 4 文字以上、B に A が含まれない、
   2 回の変換で `/metrics` の prompt_tokens_total が増加する。
5. TSF 経路も同じ文A→文B を同一メモ帳で行う（クリア・フォーカス移動なし）。

注意: 固定辞書（FixedDummy）ではなく実モデルで検証する。文A・文B の実際の変換結果はモデル依存のため、
合否は「A が復唱されないこと」で判定し、実測テキストを記録する。

### 2.17 T-19 英単語候補・F10 即時英字確定 E2E の手順

フック経路は `Invoke-TsuzuriAcceptance.ps1`（T-19-01〜07）、TSF 経路は `Invoke-TsfE2E.ps1`（TSF-21〜25）で確認する。

1. `google` + Space → 候補に `1:google` / `2:Google` が先頭に出て、日本語候補も残る（フックは stderr、TSF は候補ポップアップ）。
   Enter で `google`、Tab/↓ で `Google` を選んで Enter で `Google`。
2. `google` + Enter の直接確定で `google`。続けて `nihongo` + Enter → `google日本語`（TSF は学習の影響を避けるため
   `python` + Enter → `python` に続けて `tenki` + Enter → `天気` で `python天気` を確認）。
3. `fogrex` + F10 → `fogrex`、`nihongo` + F10 → `nihongo`、`nihongo` + Space（変換中）+ F10 → `nihongo`。
4. 未入力時の F10 は素通し（TSF-25 で確認。フックの WinForms エディタは F10 でメニューループに入るため送らない）。

---

## 3. 自動化

計測ハーネスは `tools/win/keydrop/`、受入テストは `tools/win/acceptance/`。

| ファイル | 役割 |
|---|---|
| `tools/win/keydrop/KeyDrop.Diff.psm1` | 文字列生成・差分判定・合否判定（Windows 非依存。Linux の pwsh でも動く） |
| `tools/win/keydrop/Invoke-KeyDropTest.ps1` | `SendInput` 送出、テスト用エディタ、マトリクス実行、レポート出力（T-07） |
| `tools/win/keydrop/README.md` | ハーネスの引数・手順・ログ突合表 |
| `tools/win/acceptance/Invoke-TsuzuriAcceptance.ps1` | T-01〜T-06・T-08・T-13 の自動実行（エディタ／メモ帳／Edge、stderr の候補・RAW・`[? cost=]` を検証、JIS 配列の記号入力） |
| `tools/win/acceptance/Invoke-T07KeyDrop.ps1` | T-07 のオーケストレータ（IME 起動・停止、`--sim` で期待値生成、direct/hiragana/off-check、スタブ起動） |
| `tools/win/acceptance/stub_openai_server.py` | T-07 の LLM 変換待ち条件用 OpenAI 互換スタブ（遅延 ms 指定、読みをそのまま返す） |
| `tools/win/acceptance/Invoke-TsfE2E.ps1` | T-09 TSF TIP E2E（regsvr32、言語プロファイル、メモ帳/Edge/ポータブル VSCode 打鍵、候補 UI 観測、学習辞書、JIS 配列 TSF-19、後片付け） |
| `tools/win/acceptance/Invoke-TraySettingsE2E.ps1` | T-10 トレイ常駐・設定画面 E2E（`--settings` の画面・保存/再読込/キャンセル、トレイ登録・メニュー・モード切替・設定起動・終了） |
| `tools/win/acceptance/Invoke-RealModelE2E.ps1` | T-11 実モデル E2E（手動取得経路: サイドカー有効の tsuzuri-win で実 llama-server + 最終 GGUF を変換、/metrics・/v1/models・子プロセス・速度・トレイ終了、TSF 経由の実モデル変換も確認） |
| `tools/win/acceptance/Invoke-InstallerRealModelE2E.ps1` | T-11 インストーラ経路 E2E（T-11I）と T-18 連続文の非復唱: 同梱インストーラを /S で入れ、--config なし・TSUZURI_* なしで tsuzuri-win と TSF の実モデル変換、/metrics、30 字 p95、文A→文B の連続確定で A が復唱されないこと、アップグレードで設定保持、アンインストールで同梱物削除・%APPDATA% 保持を確認 |
| `tools/win/acceptance/Invoke-UpdaterE2E.ps1` | T-12 自動アップデート E2E（署名マニフェスト、手動適用、保持、TSF 変換、ロールバック drill、auto_apply） |
| `tools/win/acceptance/updater_e2e_sign.py` | T-12 用の使い捨て Ed25519 鍵生成と署名マニフェスト（latest.json / latest.json.sig）生成 |
| `tools/win/acceptance/Invoke-ImeInteractionE2E.ps1` | T-14〜T-17 IME 競合・Backspace・フォーカス・前フォームの二重入力 E2E（`ime-interaction` ジョブ、opt-in） |
| `tools/win/acceptance/README.md` | 受入テストの実行手順 |

CI ワークフロー `.github/workflows/windows-acceptance.yml`（`workflow_dispatch`）で上記を実行する
（`windows`・`tsf`・`tray-settings`・`real-model` の 4 ジョブ。`run_acceptance` / `run_tray` で `windows` /
`tray-settings` を個別に飛ばせる。`real-model` は `run_real_model=true` の opt-in で既定 OFF）
`keydrop.yml` は初期のハーネス自己試験用雛形（未使用）。
T-07 のコーパスは**空白なしの英小文字 200 文字**（既定）。空白は Hiragana モードでフックに飲み込まれ、
期待文字列と対応が取れないため（空白を含めるなら `-IncludeSpace`）。Direct モードでは確定 Enter が
複数行エディタに改行を残すので、ハーネスは末尾の CR/LF を差分から除く（`-TrimTrailingNewline` は自動）。

---

## 4. 実施記録

### 4.1 Windows 実機（windows-latest）での結果 — 2026-12-24〜2026-12-25

T-01〜T-08 の詳細は 4.1.1〜4.1.3、T-09（TSF）は 4.1.4、T-10（トレイ・設定画面）は 4.1.5、T-11（実モデル）は 4.1.6 に記載する。

- 実行: GitHub Actions `windows-latest`、workflow `windows-acceptance`（workflow_dispatch）
- 実行 commit: `d7ded2cb4daa8a73573a137fc988a7fd4f4babec`
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51506741682
- 生ログ: 上記 run の artifact `windows-acceptance-results`（`results/t07-direct`・`t07-hiragana`・`t07-hiragana-llm`・`t07-off-check`・`acceptance`）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`） / `runnervm8z2it\runneradmin` / 対話デスクトップ session 2（console Active） / interactive=True / 画面 1024x768 /
  PowerShell 7.6.11（`pwsh -STA`） / Rust 1.100.1 / 学習辞書 OFF（`TSUZURI_LEARNING_ENABLED=false`）。
  メモ帳あり、Edge あり、VSCode（`code`）なし。
- 再現: Actions → windows-acceptance → Run workflow（main）。ローカル Windows では 5 章のスクリプトを
  `pwsh -NoProfile -STA -File ...` で実行（`tools/win/acceptance/README.md`）。

#### 4.1.1 合否サマリ

受入テスト: **67 項目中 PASS 66 / FAIL 0 / SKIP 1（T-05 VSCode）**。

| ID | 合否 | 実測の要点 |
|---|---|---|
| T-01 | PASS | 起動・常駐、フックが注入を受理（trace 1,322 バイト）。二重起動は 2 つ目が終了（`HasExited=True`）。終了後は `abc` がそのまま出る（フック解除） |
| T-02 | PASS 20/20 | `niho…` 等 20 例すべて期待のひらがな（Shift+Enter のひらがな確定）。未知の並び `qzxjv` →「ああん」で非空 |
| T-03 | PASS 11/11 | 変換候補 4 つ（日本語／にほんご／ニホンゴ／英字 nihongo）、Tab の前進・巡回（3→4→1）、↓↑ の前進後退、↑ の先頭→末尾（4:nihongo）巡回。構成中も 3 候補を Tab/Shift+Tab で巡回。選択候補の確定一致 |
| T-04 | PASS 5/5 | 変換中 Esc → `RAW` で生ローマ字 → Enter で「nihongo」確定。Esc 2 回で破棄され変換後が残らない。変換中 Backspace で読みから 1 かな削除して Composing（`[Tsuzuri:あ] にほん`）、読みを追加して Enter で再変換（日本語） |
| T-05 | PASS 3/4 | テスト用エディタ・メモ帳・Edge で「nihongo」+ Enter →「日本語」。VSCode はランナーに `code` が無く **SKIP（未実施）** |
| T-06 | PASS 14/14 | 異綴り si/ti/tu/hu/zi、n/m shimbun、重複 nihhongo、置換 nihongp、転置系 arigatpu/watasih/nhiongo/nihogno の 12 例で `[? cost=…]`（疑わしい）表示と期待ひらがな。sim でも shimbun で `PREEDIT[?]` |
| T-07 | PASS（下記 4.1.2） | 4 条件・計 91 本すべて PASS。200 文字 × 3 速度 × 10 反復の 120 本で**欠け 0・余剰 0・順序入れ替わり 0** |
| T-08 | PASS 6/6 | Hiragana 中は素打鍵がアプリに出ない（Box 空）→ Ctrl+Space で Direct → `eisu` がそのまま出る → 戻して「eisu日本語」。未確定「か」ありで切替 →「か」確定 → Direct で「かabc」→ 戻して「かabc日本語」 |

#### 4.1.2 T-07（キー取りこぼし）詳細

| 条件 | 本数 | 合否 | 欠け/余剰/入替 | フック受信 | SendInput 受理 | 期待／受信文字数 |
|---|---|---|---|---|---|---|
| Direct + FixedDummy | 25/50/100 文字/秒 × 10 | PASS 30/30 | 各本 0/0/0 | 各本 201 | 各本 402 | 200 / 200 |
| Hiragana + FixedDummy（期待値は `--sim` が生成） | 同上 | PASS 30/30 | 各本 0/0/0 | 各本 201 | 各本 402 | 111 / 111 |
| Hiragana + OpenAI 互換スタブ（200ms 遅延、`local-llm` 経路） | 同上 | PASS 30/30 | 各本 0/0/0 | 各本 201 | 各本 402 | 111 / 111 |
| 負の対照: 注入受理 OFF（ゲートのみ） | 1 | PASS（ゲートが exit 2・「測定不能: 素のローマ字がそのまま出ている」） | — | — | — | — |

- 実測速度（送信 200 文字区間）: Direct 25.1 / 50.0–50.2 / 99.4–100.5、Hiragana 25.0–25.1 / 50.0–50.2 / 99.4–100.2、
  スタブ LLM 24.4–24.5 / 47.5–47.7 / 90.1–91.0 文字/秒。最大間隔は Direct 31–62ms、Hiragana 27–108ms、スタブ LLM 28–69ms。
- スタブは 32 リクエスト（30 本 + ゲート 1 + sim 1）を処理、エラーなし。
- **再現性の注意**: 1 つ前の run（51503297005）の Hiragana 100 文字/秒は 10 本中 1 本が実測 42.1 文字/秒に落ちた
  （欠けは 0）。同じ条件の今回（51506741682）は 99.4–100.2 に収まり再現しなかった。ランナーの負荷で
  実測速度がぶれるため、毎回 `ActualRate` を記録し、目標 −20% を下回った本は「その速度では測れていない」として扱う（2.7）。
- **`local-llm` は実モデルではない**。CI に llama.cpp サイドカーとモデルが無いため、OpenAI 互換スタブ
  （200ms 遅延、読みをひらがなに戻してそのまま候補として返す）で「変換エンジン呼び出しを挟んだときの
  取りこぼし・同期」だけを確認した。実モデルの品質・速度は未実施（入力調査・入力実装の領域）。

#### 4.1.3 実機で見つけて直した不具合

1. **確定（Enter）で RefCell パニック**（commit `f445f1d`、`crates/tsuzuri-win/src/win32_hook.rs:332`）
   - 症状: 確定の `SendInput` が同じスレッドのフックへ再入し `RefCell already borrowed` → `panic in a function that cannot unwind` でプロセス abort。trace は Enter 直前の 10 行で途切れる。
   - 修正: `84de905`（署名付き自己送出は `HOOK_STATE` を触らず `CallNextHookEx` を通す。借用は `try_borrow`）。修正後の再実行で T-07 Hiragana と受入テストが通った。
2. **二重起動を防いでいない**（T-01）
   - 症状: 1 つ目の起動中に 2 つ目を起動すると、2 つ目も生存しフックを二重登録する。
   - 修正: `edd0639`（Win32 名前付きミューテックスで単一インスタンス化。`--sim` は除外）。修正後の再実行で T-01 PASS。
3. テスト側の不備（実装の不具合ではない）
   - Direct モードの確定 Enter が複数行 TextBox に `\r\n` を残し「余剰 2」と判定 → ハーネスで末尾改行を除去（`18d0313`）。
   - T-03 候補表示の正規表現が非選択候補の `]` を要求していた → リテラル判定に修正（`e05c7f6`）。
   - T-04「Esc 2 回後の Enter は何も出さない」が、空になった後の Enter 素通し（改行）を誤判定 → 破棄直後の空欄と変換後非混入を判定（`e05c7f6`）。

#### 4.1.4 T-09 TSF TIP E2E の結果 — 2026-12-24（初回）/ 2026-12-25（候補ポップアップ追加後）

##### 2026-12-26（未確定下線 TSF-20 追加後）— PASS 20 / FAIL 0 / SKIP 0

- 実行: `windows-acceptance` workflow の `tsf` ジョブ
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51927291770
- 実行 commit: `2c2410d`（TSF-20 の Category GUID を BC1B に修正）
- 結果: **20 項目中 PASS 20 / FAIL 0 / SKIP 0**
- TSF-20: `HKLM\SOFTWARE\Microsoft\CTF\TIP\{CLSID}\Category\Category\{046B8C80-1647-40F7-9B21-B93B81AABC1B}\{CLSID}` が存在。
  メモ帳で `nihongo` 構成中のスクリーンショット（`tsf-underline-composing.png`）を拡大し「にほんご」の下に**点線**の下線、
  Space 変換中のスクリーンショット（`tsf-underline-converting.png`）で「日本語」の下に**太い実線**の下線が描画されていることを目視確認した。
  （TSF-20 の自動判定は Category 登録とスクリーンショット保存まで。下線の描画自体は画像で確認。）
- JIS 配列の原因調査（2026-12-26、入力実装 `5b49437` の共通化後）: ランナーの `00000411` は KBDJPN.DLL を指し、`i8042prt\Parameters` の `LayerDriver JPN` は未設定（空）。OS の `ToUnicodeEx(0x04110411)` は `Shift+2`→`@`、`Shift+OEM_7`→`"` など US 101 配列と同じ値を返す。UK `00000809`（kbduk.dll）に切り替えると `Shift+2`→`"`、`Shift+OEM_7`→`~` となり US と異なる（動的配列追従を実機確認）。`Layout File` を KBD106.DLL に切り替え、`00000411` が未ロードの状態で `LoadKeyboardLayout` すると JIS マップ（`@` `:` `_`）が返り、T-13/TSF-19 が PASS する。プローブが先に KBDJPN をロードすると KBD106 切替が効かないため、試験は切替を先に行う。
  COM プロバイダ照会（`ITfDisplayAttributeProvider::EnumDisplayAttributeInfo` で点線/実線の 2 属性を返すこと）は未実装（入力実装の推奨項目）。


##### 2026-12-26（JIS 配列 TSF-19 追加後）— PASS 19 / FAIL 0 / SKIP 0

- 実行: `windows-acceptance` workflow の `tsf` ジョブ（run_acceptance=false / run_tray=false）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51923984068
- 実行 commit: `4be3aaf`
- 結果: **19 項目中 PASS 19 / FAIL 0 / SKIP 0**（TSF-11 VSCode PASS、TSF-19 JIS 配列 PASS を追加）
- TSF-19 実測: メモ帳の HKL 0x4110411（KBD106.DLL に切替後）で `_ @ [ ] : ; - ^ \` → **`_@「」:;ー^\`**（edit / clipboard 一致）。
  ランナーの `00000411` は既定で KBDJPN.DLL（US 配列と同じ VK マップ）だったため、試験前に Layout File を KBD106.DLL に
  切り替え（終了時に KBDJPN.DLL へ復元）、ToUnicodeEx が JIS マップを返すことを確認した（プローブ: `VK_OEM_1(0xBA)→:`,
  `VK_OEM_3(0xC0)→@`, `VK_OEM_2(0xE2)+Shift→_`）。
- 低レベルフック側の T-13 も同じ KBD106 切替で **4/4 PASS**（run 51923984068 の `windows` ジョブ）。
- 再確認（2026-12-26、`5b49437` の共通 key_layout 後）: run 51928301665 の `tsf` ジョブで **20/20 PASS**（TSF-19 PASS、hkl=0x4110411、`_@「」:;ー^\`）。
- 回帰確認（2026-12-27、IME 競合・Backspace・フォーカス修正 `afea0e5` 後）: run 52101078995 の `tsf` ジョブで **20/20 PASS**（TSF-19 JIS 配列・TSF-20 未確定下線を含む）。


##### 2026-12-26（ポータブル VSCode 追加後）— PASS 18 / FAIL 0 / SKIP 0

- 実行: `windows-acceptance` workflow の `tsf` ジョブ（`run_acceptance=false -f run_tray=false`）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51913566090
- 実行 commit: `811483b`（テスト側の変更のみ。製品コードは `89c367d` のまま）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`）、session 2、runneradmin（admin）、PowerShell 5.1.26100、1024x768
- VSCode: **1.151.1 stable**（ポータブル zip、`https://update.code.visualstudio.com/1.151.1/win32-x64-archive/stable`、
  364,487,471 bytes、zip SHA-256 `4e6ab3d7468ea9c0aeb743c81a38af44031605be9e410f62d6f830ed5e46d75a`。
  `product.json` の commit は `5333c1dd678257d8b3d71cbd683e0923ad2d3d0d`）
- 生ログ: 上記 run の artifact `windows-tsf-results`（`report.md` / `results.json` / `diagnostics.txt` /
  `tsf-vscode-candidates.png` / `tsf-vscode-converted.png` / `tsuzuri-vscode-learning.json` 等）
- 結果: **18 項目中 PASS 18 / FAIL 0 / SKIP 0**（TSF-01〜TSF-10, TSF-12, TSF-13 は従来どおり PASS、TSF-11 は VSCode で PASS、TSF-14〜18 を追加）

| ID | 合否 | 実測 |
|---|---|---|
| TSF-11 | PASS | VSCode（ポータブル 1.151.1）: Code.exe に `tsuzuri_tsf.dll` ロード、`nihongo` + Enter → **日本語**（クリップボード）。タイトル `tsf-vscode-editor.txt - Visual Studio Code` |
| TSF-14 | PASS | VSCode: Space 変換で新規可視ウィンドウ 1 個 `TsuzuriTsfCandidatePopup`、タイトル `Tsuzuri: 1:日本語 2:にほんご 3:ニホンゴ` |
| TSF-15 | PASS | VSCode: Space → Down → Enter → **にほんご** |
| TSF-16 | PASS | VSCode での確定が `%APPDATA%\tsuzuri\learning.json` に記録（`entries.nihongo` に 日本語 と にほんご） |
| TSF-17 | PASS | VSCode: 学習後の `nihongo` + Enter → **にほんご**（学習優先） |
| TSF-18 | PASS | VSCode: `nihongo` + Esc + Enter → **nihongo**（取消で生ローマ字） |

補足:
- VSCode はポータブル版を CI で取得（SHA-256 検証）し、`--user-data-dir` / `--extensions-dir` を一時フォルダ、
  `--disable-workspace-trust --skip-welcome --skip-release-notes --disable-gpu --locale=en` で起動した。
  テキストは Ctrl+A→Ctrl+C のクリップボードで読んだ（Win32 Edit ではないため）。
- スクリーンショット `tsf-vscode-candidates.png` で、VSCode のエディタにインライン構成文字「あ にほんご」と
  候補ポップアップ（1. 日本語 [学習] / 2. にほんご [dummy] / 3. ニホンゴ [dummy]）が描画されていることを確認。
- VSCode フェーズの前に学習辞書を消して独立させた（メモ帳・Edge の学習結果は VSCode に持ち越さない）。
- **VSCode で TSF は動作した**（Electron の Chromium が TSF 経由の入力・候補ポップアップ・確定・取消を受け取った）。
  T-05（低レベルフックの tsuzuri-win を VSCode で）は未実施のまま（T-05 は別テスト）。

##### 2026-12-25（候補ポップアップ `ad74dc4` 追加後）— PASS 12 / FAIL 0 / SKIP 1

- 実行: `windows-acceptance` workflow の `tsf` ジョブ（`run_acceptance=false` で TSF のみ実行）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51822899342
- 実行 commit: `89c367d`（TSF 候補ポップアップは `ad74dc4`。その後に tray/settings と docs のコミットを含む）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`）、session 2、runneradmin（admin）、PowerShell 5.1.26100
- 生ログ: 上記 run の artifact `windows-tsf-results`（`report.md` / `results.json` / `diagnostics.txt` /
  `tsf-candidates-state.png` / `tsuzuri-learning.json`）
- 結果: **13 項目中 PASS 12 / FAIL 0 / SKIP 1（TSF-11 VSCode がランナーに無い）**

| ID | 合否 | 実測 |
|---|---|---|
| TSF-01 | PASS | `regsvr32 /s` exit 0。`InprocServer32` が `tsuzuri_tsf.dll`、CTF TIP LanguageProfile `0x00000411` 存在 |
| TSF-02 | PASS | ja-JP の `InputMethodTips` に `0411:{CLSID}{ProfileGUID}` を設定し `Get-WinUserLanguageList` に反映 |
| TSF-03 | PASS | メモ帳プロセスに `tsuzuri_tsf.dll` がロード |
| TSF-04 | PASS | メモ帳 `nihongo` + Enter → **日本語**（`WM_GETTEXT` とクリップボード一致） |
| TSF-05 | PASS | `nihongo` + Esc + Enter → **nihongo**（取消で生ローマ字確定） |
| TSF-06 | PASS | `nihongo` + Esc×2 + Enter → 空（変換後も生ローマ字も残らない） |
| TSF-07 | PASS | Space → Down → Enter → **にほんご**（候補 2 番目を確定） |
| **TSF-08** | **PASS** | **候補ポップアップを観測**: Space 前後で新規可視ウィンドウ 1 個 `TsuzuriTsfCandidatePopup`（タイトル `Tsuzuri: 1:日本語 2:にほんご 3:ニホンゴ`）、UIA にも Pane として同文字列が出現。スクリーンショット `tsf-candidates-state.png` でメモ帳のキャレット付近に 3 候補（`1. 日本語 [学習]` / `2. にほんご [dummy]` / `3. ニホンゴ [dummy]`、`Space/Tab/↑↓: 候補 Enter:確定 Esc:生ローマ字` の案内）が実際に描画されていることを確認 |
| TSF-09 | PASS | `%APPDATA%\tsuzuri\learning.json` に `nihongo → 日本語` を記録 |
| TSF-10 | PASS | Edge: `tenki` + Enter → **天気** |
| TSF-11 | SKIP | VSCode がランナーに無い |
| TSF-12 | PASS | 学習後の `nihongo` + Enter → **にほんご**（学習辞書が優先） |
| TSF-13 | PASS | `msedge` プロセスに `tsuzuri_tsf.dll` ロード |

補足:
- TSF-08 の PASS 条件は既存のまま「Space 前後で新規可視ウィンドウが出る、または UIA のリスト/リスト項目に
  候補文字が入る」で、実測は両方を満たした（ウィンドウ 1・UIA 1）。前回 FAIL だったのは候補 UI が未実装だったため。
- ポップアップの表示・非表示のライフサイクル詳細（確定・Esc×2・非アクティブ化で消えること、キャレット追従）は
  実装メモ（`crates/tsuzuri-tsf/src/popup_win.rs`）で確認したもので、E2E で個別にアサートしているのは
  「Space 時に出る」「Down→Enter で 2 番目が確定する」「Esc で取り消せる」まで。非アクティブ化での消失と
  キャレット追従の目視確認は未実施。
- 未実施は TSF-11（VSCode なし）のみ。言語バー UI の手動操作・リモートモデル（`local-llm`）での TSF 入力は未実施。

##### 2026-12-24（候補 UI 未実装時）

- 実行: `windows-acceptance` workflow の `tsf` ジョブ（`run_acceptance=false` で TSF のみ実行）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51534116852
- 実行 commit: `018e7b7`（TSF 実装は `0259e22` 以降、追加の TSF 修正コミットなし）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`）、session 2、runneradmin（admin）、PowerShell 5.1.26100
- 生ログ: 上記 run の artifact `windows-tsf-results`（`report.md` / `results.json` / `diagnostics.txt` /
  `tsf-candidates-state.png` / `tsuzuri-learning.json`）
- 結果: **13 項目中 PASS 11 / FAIL 1 / SKIP 1**

| ID | 合否 | 実測 |
|---|---|---|
| TSF-01 | PASS | `regsvr32 /s` exit 0。`InprocServer32` が `tsuzuri_tsf.dll`、CTF TIP LanguageProfile `0x00000411` 存在 |
| TSF-02 | PASS | ja-JP の `InputMethodTips` に `0411:{CLSID}{ProfileGUID}` を設定し `Get-WinUserLanguageList` に反映 |
| TSF-03 | PASS | メモ帳プロセスに `tsuzuri_tsf.dll` がロード |
| TSF-04 | PASS | メモ帳 `nihongo` + Enter → **日本語**（`WM_GETTEXT` とクリップボード一致） |
| TSF-05 | PASS | `nihongo` + Esc + Enter → **nihongo**（取消で生ローマ字確定） |
| TSF-06 | PASS | `nihongo` + Esc×2 + Enter → 空（変換後も生ローマ字も残らない） |
| TSF-07 | PASS | Space → Down → Enter → **にほんご**（候補 2 番目を確定。候補列はコアで動作） |
| TSF-08 | **FAIL** | **候補ポップアップ未観測**。Space 前後で可視ウィンドウ新規 0・UIA 新規 0。スクリーンショットはインラインの構成文字「日本語」のみで一覧なし（TSF に候補 UI が未実装） |
| TSF-09 | PASS | `%APPDATA%\tsuzuri\learning.json` に `nihongo → 日本語` を記録 |
| TSF-10 | PASS | Edge: `tenki` + Enter → **天気** |
| TSF-11 | SKIP | VSCode がランナーに無い |
| TSF-12 | PASS | 学習後の `nihongo` + Enter → **にほんご**（学習辞書が優先） |
| TSF-13 | PASS | `msedge` プロセスに `tsuzuri_tsf.dll` ロード |

補足:
- Edge で最初 `nihongo` を試したところ `にほんご` が確定した。TSF-07 で `にほんご` を確定したため学習辞書が
  `nihongo → にほんご` を最優先にした結果（TSF-12 で確認）。仕様どおりの学習優先なので、Edge のテストは
  学習の影響を受けない `tenki` に変更した。
- 候補 UI 以外（登録・言語プロファイル・キー受理・構成・確定・Esc・候補切替・学習・Edge）は実測 PASS。
  **低レベルフックへ戻す必要はなく、不足は TSF の候補 UI（候補一覧の可視化）だけ**と判断する。
- 候補 UI は入力実装へ `delegate_work`（再現: run 51534116852 の TSF-08）で依頼し、`ad74dc4` で実装された。
  再実行（run 51822899342）で TSF-08 は PASS になった（上記 2026-12-25）。

- 英単語候補・F10 追加後（2026-12-29、run 52426923943、commit `ef973c0`）: **25/25 PASS**
  （TSF-21 google 候補表示→google 確定、TSF-22 Down→Google、TSF-23 python+tenki→python天気、TSF-24 F10、TSF-25 未入力 F10 素通し）。
  既存の TSF-19（JIS 配列）・TSF-20（未確定下線）も PASS。

#### 4.1.5 T-10 タスクトレイ常駐・設定画面 E2E の結果 — 2026-12-25

- 実行: `windows-acceptance` workflow の `tray-settings` ジョブ（`run_acceptance=false -f run_tray=true`。TSF も同時実行）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51826852265
- 実行 commit: `5e0016d`（実装は `df7466c` のトレイ常駐＋Win32 設定画面）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`）、session 2、runneradmin（admin）、PowerShell 5.1.26100、1024x768
- 生ログ: 上記 run の artifact `windows-tray-settings-results`（`report.md` / `results.json` / `diagnostics.txt` /
  `t10-*.png` / `*.stdout.log` / `*.stderr.log`）
- 結果: **17 項目中 PASS 17 / FAIL 0 / SKIP 0**

| ID | 合否 | 実測 |
|---|---|---|
| T-10-01 | PASS | `--settings` で可視ウィンドウ `TsuzuriSettingsWindowClass`（タイトル `Tsuzuri 設定`、640x610）が開く |
| T-10-02 | PASS | コントロール一式: Edit 101/102/104/106〜111、Combo 103/113、Check 105/112、ボタン 201「保存」/202「キャンセル」、ラベル 12 種、保存先表示 `%APPDATA%\tsuzuri\tsuzuri.toml` |
| T-10-03 | PASS | 未設定時は全 Edit が空、sidecar 105=0、learning 112=1、combo 103=0/113=0（既定値の埋め込みなし） |
| T-10-04 | PASS | リモート送信注意ラベル（外部サーバーへ送信・オフライン FixedDummy）と推奨例ラベル（zenz-v3.2-small-tsuzuri-typo 等）が可視・ウィンドウ内 |
| T-10-05 | PASS | リモート URL・ダミー API キー等を設定し保存 → MessageBox「Tsuzuri 設定」に保存先・外部送信注意・再起動案内。OK で確認 |
| T-10-06 | PASS | 保存→OK 後に設定プロセスが exit 0 で終了 |
| T-10-07 | PASS | `%APPDATA%\tsuzuri\tsuzuri.toml` に全項目（endpoint/model/prompt_format=jinen_zenz/api_key/sidecar 有効・パス3種・URL・SHA-256・port=18080・extra_args/commit_hiragana/learning=false）が反映、timeout_ms=5000・max_candidates=5 は保持 |
| T-10-08 | PASS | `--settings` 再実行で非秘密項目が復元表示、API キー欄は ES_PASSWORD（マスク、`EM_GETPASSWORDCHAR=0x2A`）、無編集で再保存しても API キー・endpoint・extra_args が保持（ラウンドトリップ） |
| T-10-09 | PASS | 設定画面をキャンセルで閉じると exit 0、設定ファイルのハッシュ不変 |
| T-10-10 | PASS | 常駐起動で非表示の `TsuzuriTrayHostClass` ウィンドウ（タイトル `Tsuzuri Tray Host`）生成、プロセス生存 |
| T-10-11 | PASS | `Shell_NotifyIconGetRect(hWnd, uID=1)` が `hr=0`（S_OK）、矩形 790,720,822,768 が画面内 |
| T-10-12 | PASS | トレイの右クリック通知でメニュー（`#32768`）が表示。項目 id=1001「日本語入力を無効化（現在: あ）」、id=1002「設定を開く...」、区切り id=0、id=1004「終了」を確認、Escape で閉じる |
| T-10-13 | PASS | `WM_COMMAND 1001` で あ→DIRECT→あ とメニュー表示が変化 |
| T-10-14 | PASS | `WM_COMMAND 1002` で同 PID に `TsuzuriSettingsWindowClass` が出現。保存先表示が `--config` の `tray-test.toml`、学習チェック OFF、1.2 秒後も可視、プロセス生存 |
| T-10-15 | PASS | トレイから開いた設定画面をキャンセルで閉じても常駐プロセス・トレイホスト生存、`tray-test.toml` は不変 |
| T-10-16 | PASS | `WM_COMMAND 1004` で exit 0、トレイホスト消滅、`Shell_NotifyIconGetRect` は `hr=0x80004005`（解除）、プロセス消失 |
| T-10-17 | PASS | 起動失敗・UI 消失・ハングなし（全ウィンドウ検出・メニュー閉鎖・全プロセス自発終了） |

補足:
- 設定画面の見た目は `t10-settings-default.png` / `t10-settings-filled.png` / `t10-settings-reloaded.png` /
  `t10-tray-settings.png` で目視確認。注意書き・推奨例は複数行で欠けなく表示され、リモート設定保存時は
  MessageBox に注意と再起動案内が出た（`t10-saved-messagebox.png`）。
- メニュー表示は `t10-tray-menu.png`、トレイ登録の矩形とデスクトップは `t10-tray-desktop.png` /
  `t10-tray-icon-area.png`。プロセスの stderr は全プロセスで空、stdout にエラーなし。
- 初回〜2 回目の実行（run 51824745640 / 51825482540）は製品ではなくテスト側の競合・TOML パーサ・
  パスワード欄の読み戻し方法で FAIL していた。テストを修正して 3 回目で全 PASS（製品コードの変更はなし）。
- テスト実行 commit は `5e0016d`。結果記録とドキュメント更新は別コミット（下記）。

##### T-10 再実行結果 — 2026-12-28（バージョン表示追加後）

- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/52304713966
- 実行 commit: `99a2371`（実装 `093b5cf`）
- 結果: **19 項目中 PASS 18 / FAIL 0 / SKIP 1**（SKIP は T-10-19 ツールチップ）
- T-10-01 PASS: タイトル `Tsuzuri 設定 — v0.3.2`（`tsuzuri-win --version` の `tsuzuri-win 0.3.2` と一致）、640x680、画面内。
- T-10-18 PASS: ID=117 `バージョン: v0.3.2`、ID=116 `現在: v0.3.2（未確認）`、両方ウィンドウ内、
  `TextFit` で `fits=True`（117: text=117x16 / client=595x22、116: text=156x16 / client=595x36）。
- T-10-12 PASS: メニュー先頭 id=1000 が `grayed=True` で `Tsuzuri v0.3.2`、次に区切り id=0、既存の 1001/1002/1004 も PASS。
- T-10-19 SKIP: トレイアイコン中心 (806,744) に 1.8 秒ホバーして `tooltips_class32` から取得を試みたが取得できず。
  OS API でトレイツールチップを直接読む手段がないため、文字列は `settings_model.rs` の単体試験で検証。
- 既存 17 項目はすべて PASS（T-10-01 のタイトル期待値を新タイトルに更新）。
- スクリーンショット: `t10-settings-default.png` でタイトル・バージョンラベル・更新ステータス・全コントロールが
  画面内に収まっていることを目視確認。`t10-tray-menu.png` で先頭のグレーの `Tsuzuri v0.3.2` と区切りを確認。

#### 4.1.6 T-11 実モデル E2E の結果 — 2026-12-25

- 実行: `windows-acceptance` workflow の `real-model` ジョブ（`-f run_acceptance=false -f run_tray=false -f run_real_model=true`。TSF ジョブも同時実行）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51830627143
- 実行 commit: `23bc770`（テストの判定修正後。製品コードの変更なし）
- llama.cpp: **b13712**、`llama-b13712-bin-win-cpu-x64.zip`（zip SHA-256 `6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a`、`llama-server.exe` SHA-256 `f73f616139e260b58e1d66f5621f739fb866d039e986bc04aed04d8eaa54bf42`）
- モデル: `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`（98,973,216 bytes、SHA-256 `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`）
- 環境: Windows Server 2025 Datacenter Build 26100（`windows-latest`）、session 2、runneradmin（admin）、PowerShell 5.1.26100、1024x768、CPU 推論
- 生ログ: 上記 run の artifact `windows-real-model-results`（`report.md` / `results.json` / `diagnostics.txt` / `t11-config.toml` / `t11-converted.png` / `t11-tsf-converted.png` / `t11-v1-models.json` / `t11-metrics-*.txt` / `t11-latency.csv` / `t11-tsf-metrics-*.txt` / `tsuzuri-stdout.log` / `tsuzuri-stderr.log` / `tsuzuri-trace.jsonl` / `tsf-llama.stderr.log`）
- 結果: **16 項目中 PASS 16 / FAIL 0 / SKIP 0**

| ID | 合否 | 実測 |
|---|---|---|
| T-11-01 | PASS | `llama-server.exe` 存在、GGUF 98,973,216 bytes・SHA-256 一致（`6cab...`） |
| T-11-02 | PASS | tsuzuri-win がサイドカー設定で起動・常駐し、stdout にフック起動ログ |
| T-11-03 | PASS | サイドカー healthy（`/health` 200 `{"status":"ok"}`、0.08 秒で ready）、ログに `engine="LocalLlama"`・`sidecar started and healthy`・ローカル OpenAI 互換エンドポイント初期化 |
| T-11-04 | PASS | 子プロセス `llama-server.exe`（`--ctx-size 512 --metrics --no-webui`、モデルパス・ポート付き）。`/v1/models` に実 GGUF（`n_vocab=6000`, `n_ctx=512`, `n_ctx_train=1024`, `n_params=90450432`） |
| T-11-05 | PASS | `/metrics` 取得（変換前 `prompt_tokens_total=0`, `n_decode_total=0`） |
| T-11-06 | PASS | テスト用エディタ `nihongo` + Enter → **日本語**（Enter→確定 462.4 ms） |
| T-11-07 | PASS | `/metrics` が `prompt_tokens_total 0→10`・`n_decode_total 0→4` に増加（`/metrics` が実モデル応答の証跡） |
| T-11-08 | PASS | `ashita` + Enter → **明日**（161 ms。FixedDummy の辞書に無い語なので実モデル変換の行動証拠） |
| T-11-09 | PASS | 2 回目の変換でも `prompt_tokens_total 10→23`・`n_decode_total 4→7` に増加 |
| T-11-10 | PASS | `ashita` を 5 回反復し 5/5 成功。参考速度 **p50=143.0 ms / p95=157.5 ms**（min 142.3 / max 157.5 ms） |
| T-11-11 | PASS | TSF DLL `regsvr32 /s` exit 0、ja-JP の InputMethodTips に Tsuzuri TIP 設定 |
| T-11-12 | PASS | TSF 経由（メモ帳、`tsuzuri_tsf.dll` ロード）`nihongo` + Enter → **日本語**（Enter→確定 98.3 ms） |
| T-11-13 | PASS | TSF 経由 `ashita` + Enter → **明日**（112.9 ms） |
| T-11-14 | PASS | TSF 用 llama-server の `/metrics` が `prompt_tokens_total 0→10→23` に増加、`tsf-llama.stderr.log` に推論ログ（`prompt eval time` 等） |
| T-11-15 | PASS | トレイ終了コマンド（`WM_COMMAND 1004`）で tsuzuri-win exit 0、子 llama-server 消滅、`/health` 接続不可 |
| T-11-16 | PASS | trace に `hook_key` と `send_input`（18,914 bytes）、metrics / v1-models / スクリーンショット保存、stdout のエラーなし |

補足:
- 事前に Linux の使い捨て Pod（同じ llama.cpp b13712・同じ GGUF・CPU）で `\uee00ニホンゴ\uee01` → 日本語（約 0.1 秒）を
  確認し、フラグ（`--ctx-size 512 --metrics --no-webui`）とモデル形式の互換性を確かめてから CI に載せた。Pod は削除済み。
- 初回実行（run 51829316831、commit 46fd24e）は製品は正常で、テスト側の判定不備 4 件（ANSI 色コードでログ照合失敗、
  サイドカーの `Stdio::null` で llama ログが取れない、`Start-Process` の ExitCode 取得失敗）で FAIL だった。
  修正後の run 51830627143 で 16/16 PASS（製品コードの変更なし）。
- 成功したスクリーンショット: `t11-converted.png`（検証エディタに「日本語」）、`t11-tsf-converted.png`（メモ帳に「日本語」、`tsuzuri_tsf.dll` ロード）。

##### T-11 インストーラ経路（T-11I）の結果 — 2026-12-26

- 実行: `windows-acceptance` workflow の `real-model` ジョブ内 `Invoke-InstallerRealModelE2E.ps1`
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51923984068（installer テスト commit `4be3aaf`）
- インストーラ: `Tsuzuri-Setup-0.3.0.exe`（108,119,594 bytes、SHA-256 `1dfdedb3...d9e0a5`）
- 結果: **23 項目中 PASS 21 / FAIL 2 / SKIP 0**
  - PASS: サイレントインストール（exit 0、13.2 秒）、同梱物 24 種 + `ggml-cpu-*.dll` 14 種 + GGUF、
    GGUF / `llama-server.exe` の SHA-256、Program Files 配下・HKLM 登録・Users に書込み権限なし、
    TSF DLL 登録、生成 `tsuzuri.toml` の全項目、`--config` なし起動での `LocalLlama` 初期化、
    `/health` 200、子 `llama-server.exe`（同梱モデル・`-t 4`）、`/v1/models`（`n_vocab=6000`）、
    `nihongo`→**日本語**、`ashita`→**明日**、`/metrics` 増加、TSF 経由の同変換（DLL パス = インストール先）、
    TSF 学習辞書、トレイ終了で exit 0・子プロセス終了・ポート閉鎖、アップグレードで設定/学習辞書保持・TSF 再登録。
  - **参考値**: `ashita` のアプリ Enter→確定 p50=158.6 ms / p95=159.4 ms（5 回）、
    30 字（カタカナ 30 字）の llama-server 応答 p50=204.5 ms / **p95=388.4 ms**（10 回、300ms 目標は未達・合否対象外）。
  - **FAIL T-11I-22 / T-11I-23**: アンインストール（`uninstall.exe /S`、exit 0）後も
    `%ProgramFiles%\Tsuzuri\tsuzuri_tsf.dll` が残り、インストール先ディレクトリが消えない。
    TSF CLSID/TIP・Uninstall キー・exe/llama-server/GGUF は削除済み。アンインストール前に
    `tsuzuri_tsf.dll` をロードしていたのは `explorer.exe`・`powershell.exe`（テストスクリプト自身）・
    `SystemPropertiesPerformance.exe` だった（TSF TIP が ja-JP プロファイルで有効なため）。
    このため `Delete "$INSTDIR\tsuzuri_tsf.dll"` が失敗している。入力発布へ修正依頼（`Delete /REBOOTOK` 等）。
- 補足: 同じテストは run 51918727041 で 21/23（T-11I-16 のモジュールパス確認が読み込み前に走って FAIL、
  変換自体は成功）、run 51921016475 で 22/23（アンインストールが一時的に成功し、TSF モジュール確認を修正済み）。
  不安定だったのは TSF モジュールパス確認のタイミングと DLL ロック。前者はテスト側で変換後に再確認するよう修正した。
- **最終再実行（2026-12-26、DLL ロック対策 `54772b3` + VC ランタイム削除修正 `b0359b4` 後の main からビルドしたインストーラ）: 23/23 PASS**（run 51932110370、commit `979964a`）。
  アップグレード T-11I-21 PASS、アンインストール T-11I-22/23 PASS（残存は `tsuzuri_tsf.dll` と `vcruntime140.dll` が `Delete /REBOOTOK` で再起動時削除予約、`PendingFileRenameOperations` は `*1\??\...` 形式で記録）。
  30 字サーバ応答 p95 = **155.9 ms**（p50 111.8 ms、10 回）。手動 T-11（`Invoke-RealModelE2E.ps1`）も 16/16 PASS。
- 途中の再実行（2026-12-26、入力発布の DLL ロック対策 `54772b3` 後、run 51929011804、commit `16cb7ad`）: **21/23 PASS**。
  アップグレード T-11I-21 は新方式（`HKLM\Software\Tsuzuri\TsfDll` の登録実パス、ロック時は `tsuzuri_tsf-<version>.dll`）で PASS。
  T-11I-22/23 はアンインストール後に残ったのが `[tsuzuri_tsf.dll ; vcruntime140.dll]` のため FAIL。
  TSF DLL が explorer.exe にロードされると依存の `vcruntime140.dll` もインストール先からロードされ、
  uninstall の `Delete "$INSTDIR\vcruntime140*.dll"`（`/REBOOTOK` なし）が失敗して残る。入力発布へ報告（VC ランタイム DLL も `/REBOOTOK` にするよう依頼）。

##### T-12 自動アップデート E2E の結果 — 2026-12-26

- 実行: `windows-acceptance` workflow の `update` ジョブ（必須ゲート）
- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/51925673340
- 実行 commit: `cf5e8d2`（テスト: `64a04bc` / `fb95c5c`）
- 旧版 0.3.0 → 新版 0.3.1（テスト用にビルド）、壊した版 0.3.2（exit 1）、テスト用 Ed25519 鍵で署名
- 結果: **11 項目中 PASS 8 / FAIL 3 / SKIP 0**

| ID | 合否 | 実測 |
|---|---|---|
| T-12-01 | PASS | 3 インストーラ・署名ヘルパー・管理者権限 |
| T-12-02 | PASS | ローカル HTTP サーバで latest.json / latest.json.sig が 200 |
| T-12-03 | PASS | 旧版 0.3.0 の `/S` インストール exit 0、tsuzuri.toml 生成 |
| T-12-04 | PASS | 既定（auto_check=true / auto_apply=false）で新版を検出（ログ）するが自動適用しない（0.3.0 のまま・アプリ生存） |
| T-12-05 | PASS | 更新前に TSF で nihongo→日本語、learning.json 作成 |
| T-12-06 | **FAIL** | 手動適用で 0.3.1 へ更新・新版起動・exe SHA-256 一致・設定/学習辞書保持は PASS。**ただし `tsuzuri_tsf.dll` の SHA-256 が新版（c07d9967…）ではなく旧 DLL（204c9f96…）のまま**（TSF DLL が explorer/powershell にロードされ上書き失敗） |
| T-12-07 | PASS | config / learning.json のハッシュ不変 |
| T-12-08 | PASS | 更新後も TSF で nihongo→日本語、ashita→明日（旧 TSF DLL でも変換は動く） |
| T-12-09 | **FAIL** | ロールバック drill: 壊した版で exit 1 → ロールバックダイアログは出たが「**ロールバックにも失敗しました: 昇格ロールバックが終了コード 1 で失敗しました**」。原因は `tsuzuri_tsf.dll` のコピー失敗（ロード中）。exe は 0.3.1 のまま、設定/学習辞書は不変、アプリは再起動されず |
| T-12-10 | PASS | auto_apply=true で手動操作なしに 0.3.0 → 0.3.1 へ自動更新 |
| T-12-11 | **FAIL** | 後片付け: アンインストール後も `%ProgramFiles%\Tsuzuri`（tsuzuri_tsf.dll）が残る（T-11I-22 と同じ原因） |

補足: 失敗 3 件はすべて **TSF DLL が explorer.exe / powershell.exe にロードされている状態でのファイル置換** に起因する
（アンインストール残骸・アップグレードで DLL が旧版のまま・ロールバックの DLL コピー失敗）。入力発布（インストーラ）と
入力実装（updater のヘルスチェック）へ報告する。テスト用の署名鍵は使い捨てで、本番鍵は使っていない。

##### T-12 再実行結果 — 2026-12-27

- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/52101078995
- 実行 commit: `fed8d40`（実装 `afea0e5`）
- 結果: **11 項目中 PASS 11 / FAIL 0 / SKIP 0**
- T-12-06 PASS: 手動適用で 0.3.1 へ更新。登録実パス `C:\Program Files\Tsuzuri\tsuzuri_tsf-0.3.1.dll` の SHA-256 が新版と一致（`a90fe0cc…`）。
- T-12-09 PASS: 壊した 0.3.2（exit 1）の適用失敗後、旧版 0.3.1 の exe（`8234f980…`）と登録 TSF DLL（`tsuzuri_tsf-0.3.1.dll`、`a90fe0cc…`）へ復帰。
  「ロールバック」ダイアログ表示、アプリ再起動、config / learning.json 不変。
- T-12-11 PASS: アンインストール後の残存は `tsuzuri_tsf.dll` と `vcruntime140.dll` のみ（ロックされうる DLL、再起動時削除予約）。
- 前回 FAIL の 3 件（T-12-06/09/11）はすべて解消。

#### 4.1.7 未実施・残る制約

- **VSCode**: T-09（TSF）はポータブル VSCode 1.151.1 で実施済み（4.1.4）。T-05（低レベルフックの tsuzuri-win）の VSCode は未実施（テスト用エディタ・メモ帳・Edge で確認）。
- **実モデル（llama.cpp サイドカー）での T-07**: 未実施（OpenAI 互換スタブで代用）。
- **T-07 バースト（間隔 0）**: 合否対象外の補助条件。今回未実施。
- 管理者権限の対象ウィンドウ、Windows IME オン状態、画面ロック中: 未実施（2.9 の対象外）。
- 実行環境は Windows Server 系ランナー（`windows-latest`）の 1024x768 デスクトップ。Windows 11 デスクトップそのもの・Win11 版 Notepad では未確認。
- TSF: VSCode はポータブル 1.151.1 で TSF-11/14〜18 を実測 PASS（4.1.4）。JIS 配列は TSF-19（KBD106.DLL 切替）で PASS。未確定下線は TSF-20 で Category 登録とメモ帳の点線/実線を確認（VSCode・Edge での下線の目視は未実施）。候補ポップアップは `ad74dc4` で実装後、
  TSF-08 PASS を実測確認済み。言語バー UI の手動操作・既定以外の言語構成・リモートモデル（`local-llm`）での
  TSF 入力・ポップアップの非アクティブ化/キャレット追従の目視は未実施。VSCode はポータブル版の一時プロファイル
  での確認であり、インストール版・拡張機能ありの環境・Win11 実デスクトップは未確認。
- T-10: トレイツールチップ（T-10-19）は OS API で取得できず SKIP（ホバー試行も取得できず、文字列は単体試験のみ）。
  設定値はダミー値と `.invalid` のリモート URL で、実際の LLM エンドポイントへの送信・サイドカー起動は
  行っていない。設定保存・再起動後に新設定が入力動作へ反映されること（エンジン切替・サイドカー起動）は未検証
  （画面表示と再保存での保持まで）。トレイメニューは実マウスではなくコールバックメッセージ／`WM_COMMAND` で
  駆動し、トレイアイコンの実クリック・通知領域オーバーフロー操作は未実施。高 DPI・小さい画面でのレイアウト、
  Windows 11 実デスクトップでの見た目も未確認。
- T-11: 実モデル確認は Windows CPU ランナー（CPU ビルド、SIMD は自動選択）と llama.cpp b13712 の 1 版のみ。
  GPU 推論・他の llama.cpp バージョン・実モデルの広範な変換品質/速度（p95 は参考値）は未評価。入力は
  `nihongo` と `ashita` の 2 語のみ。TSF の実モデルはテストが llama-server を単独起動し `TSUZURI_ENDPOINT` で
  接続する方式で、TSF 側のサイドカー自動管理との組み合わせは未検証（TSF bridge はサイドカーを起動しない）。
  また T-11 は opt-in（既定 OFF）のため、通常の workflow_dispatch では実行されない。
  T-11I の直後に T-11 手動の TSF 言語プロファイル設定が反映されないことが一度あったため、設定を最大 6 回再試行し
  言語リストと CTF キーを diagnostics に記録するよう修正した（`11a0931`）。
- T-11I: 最終再実行で **25/25 PASS**（T-18-01/02 を含む。2026-12-27、run 52138398065、commit ea897e8。DLL ロック対策 + VC ランタイムの `Delete /REBOOTOK`）。ロックされた DLL は再起動時削除予約のためディスクに残る（許容）。
  同梱インストーラの v0.3.0 のみを検証（他バージョンのアップグレード経路は未実施）。30 字 p95 は参考値で目標 300ms 未達。
  テストは `real-model` ジョブ（opt-in）内で実行される。
- T-14〜T-17: **26 項目中 PASS 25 / FAIL 1**（2026-12-29、run 52425185682、commit a8abded、4.1.8）。FAIL は T-14-01 で、フックの IMM 問い合わせ 25ms タイムアウトにより 1 キーだけ `process_in_hook` になる製品側の一時的な競合（詳細は 4.1.8）。実行は `run_ime_interaction=true`（opt-in）。
  テスト環境の注意（2.15）: ランナーの MS-IME は英数モードで起動するため `VK_CONVERT` でひらがなモードへ切替。フック段は
  PowerShell スレッドを en-US 配列へ一時切替して検証。TSF 段は TIP 継承のためフック段より先に実行。TSF のフォーカス移動では
  A に未確定のひらがなが残る（B への混入なし。T-16 は B への混入のみ判定）。固定辞書に「あした」が無いため T-16 の B は
  `nihongo`→`日本語` で確認。IME 競合の検証はメモ帳のみで、Edge/VSCode での MS-IME 競合は未実施。
- T-12: 旧版 0.3.0 / 新版 0.3.1 はテスト用にビルドしたもの（公開 Release の 0.3.0 には updater が入っていないため）。
  署名はテスト用 Ed25519 鍵（`public_key_override`）で検証し、本番公開鍵での実更新は未実施。
  テスト用 manifest / installer はローカル HTTP サーバで配信。UAC はランナーが昇格済みのためプロンプトなしで実行された
  （UAC 対話の実機確認は未実施）。TSF DLL のロックに起因する 3 件の FAIL は 2026-12-27 の再実行で解消（11/11 PASS）。
  なお main の `Cargo.toml` が 0.3.1 に上がったため、旧版 0.3.0 ビルド前に明示的に 0.3.0 へ落とすよう
  workflow を修正した（`ede6e0b`）。T-12 は run 52138398065（commit ea897e8）でも 11/11 PASS。

#### 4.1.8 T-14〜T-17 IME 競合・Backspace・フォーカス・二重入力 E2E の結果 — 2026-12-27

- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/52425185682
- 実行 commit: `a8abded`（実装 `c8d54d6`・`e589903` を含む）
- 結果: **26 項目中 PASS 25 / FAIL 1 / SKIP 0**（FAIL は T-14-01 のみ）

| ID | 合否 | 実測 |
|---|---|---|
| T-14-00 | PASS | regsvr32 exit 0、tsuzuri-win フック起動（hookActive=True） |
| T-14-01 | **FAIL** | フック + MS-IME（あモード）: edit=[日本語] だが `I` キー 1 回が `process_in_hook` / consumed=true（`imm_ime_open=false`, `imm_conv_mode=null` の一時的な IMM 問い合わせ失敗）。他キーは `pass_through_external_ime`（open=true, conv=0x0019, converting=true） |
| T-14-02 | PASS | フック + Tsuzuri TIP: edit=[日本語]（1 回のみ）、consumed=false、`ime_conflict=pass_through_tsuzuri_tsf`、`tsuzuri_tsf_shm_active=true` |
| T-14-05 | PASS | 日本語環境 (0x0411) MS-IME A モード: edit=[日本語]、8 キーすべて consumed=true、`ime_conflict=process_in_hook`、`imm_ime_open=false`、`imm_conv_mode=null`、`imm_ime_converting=false`、`fg_lang_id=0x0411`、`fg_hkl=0x4110411`、`override=0x0411:ExternalTip` |
| T-14-03 | PASS | Tsuzuri TIP のみ: edit=[日本語] |
| T-14-04 | PASS | MS-IME のみ: edit=[日本語]、Tsuzuri 候補なし |
| T-15-01 | PASS | フック 変換中 Backspace: A=[にほん] |
| T-15-02 | PASS | フック 確定後 Backspace: 日本語→日本、consumed=false |
| T-15-03 | PASS | TSF 変換中 Backspace: [にほん] |
| T-15-04 | PASS | TSF 確定後 Backspace: 日本語→日本 |
| T-16-01 | PASS | フック A 未確定(ashita)→B: A=[] B=[日本語] |
| T-16-02 | PASS | TSF A 未確定(ashita)→B: A=[あした] B=[日本語] |
| T-17-01 | PASS | フック A=日本語 / B=日本語（反復なし） |
| T-17-02 | PASS | TSF A=日本語 / B=日本語（反復なし） |
| T-16-03 | PASS | フック マウスクリック A→B（確定後）: A=日本語 B=日本語 bFocused=True |
| T-16-04 | PASS | フック 構成中に同じ入力欄をクリック: A=日本語（あしたが混ざらない） |
| T-16-05 | PASS | フック 構成中に Left: A=日本語、trace consumed=false |
| T-16-06 | PASS | フック 構成中に Delete: A=日本語、trace consumed=false |
| T-16-07 | PASS | フック 構成中に Ctrl+A: A=日本語、trace consumed=false |
| T-16-08 | PASS | TSF マウスクリック A→B（確定後）: A=日本語 B=日本語 fgB=True |
| T-16-09 | PASS | TSF 構成中にマウスクリックで B へ: A=あした B=日本語 |
| T-16-10 | PASS | TSF 構成中に Left: 最終=日本語（afterLeft=空） |
| T-16-11 | PASS | TSF 構成中に Delete: 最終=日本語（afterDelete=空） |
| T-16-12 | PASS | TSF 構成中に Ctrl+A: 最終=日本語（afterCtrlA=空） |
| T-17-03 | PASS | フック 外部削除: before=日本語 selAfterCtrlA=3 cleared=[] selAfterDelete=0 after=日本語 |
| T-17-04 | PASS | TSF 外部削除: before=日本語 cleared=[] after=日本語 |

補足:
- テスト環境の注意は 2.15 を参照。MS-IME は `VK_CONVERT` でひらがなモードへ、フック段は en-US 配列へ一時切替。
- T-16 の TSF では A に未確定のひらがなが残る（フォーカス喪失時の `ClearComposition` が反映されないためと推測）。
  B への混入は無く、要求（前の欄の文が次へ入らない）は満たす。A を空にすることは合否条件にしない。
- 固定辞書に「あした」が無いため、T-16 の B は `nihongo`+Enter→日本語 で変換継続を確認。
- 初回実行（run 52099036383、`afea0e5`）はテスト側の問題で 9/13 PASS だった（MS-IME が英数モード、フック段が
  Tsuzuri TSF TIP に処理されていた、T-16 の期待値誤り）。テストを修正（`ef15dfa` / `fed8d40`）して 13/13 PASS。
- 言語プロファイル切替直後に新しいメモ帳を作ると前の TIP を継承して T-14-01 が空振りすることが一度あったため、
  切替後に 600ms 待つよう修正（`11a0931`）。
- マウスクリックは `SetCursorPos` + `mouse_event` の実マウス入力。TSF は 2 つのメモ帳を横並びにして B をクリック。
- WinForms テストエディタは Ctrl+A の SelectAll を標準で処理しないため、KeyDown で SelectAll を実装した
  （フックが Ctrl+A を素通しした時だけ発火。`selAfterCtrlA=3` で選択を確認）。
- TSF の構成中テキストは WM_GETTEXT では空に見える（`ITfComposition` は文書テキストとして取得できない）ため、
  before/after の空は参考値。合否は最終テキストが `日本語` のみであること（未確定が残れば混ざる）。
- 追加 12 ケースの初回実行（run 52139762445、commit 324c9fa）は T-17-03 のみ FAIL（`selAfterCtrlA=0`、
  テストエディタが Ctrl+A を処理していなかった）。テスト側を修正（`098a2c2`）して 25/25 PASS。
- **T-14-01 の FAIL（製品側の一時的な IME 競合）**: `c8d54d6` の実態ベース判定で、フックはキーごとに
  `SendMessageTimeoutW(IMC_GETOPENSTATUS / IMC_GETCONVERSIONMODE, 25ms)` を IME ウィンドウへ送る。
  MS-IME が前のキーを処理中だと 25ms を超えてタイムアウトし、`query_imm_status` が `(false, None)` を返して
  `process_in_hook` になる。保存した T-14 trace では `I` (0x49) の 1 キーだけ
  `ime_conflict=process_in_hook, imm_ime_open=false, imm_conv_mode=null, consumed=true`、前後の
  `N/H/O/N/G/O/Space/Enter` は `pass_through_external_ime, open=true, conv=0x0019, converting=true` だった。
  run 52312167363 では同じ原因で 4 キーが `process_in_hook` になり、確定結果が `人g` に崩れた。
  最終テキストが `日本語` でも `consumed=true` が 1 回出るため、T-14-01 は PASS にしていない。
  対策案: タイムアウト時に直前の変換中状態をキャッシュして使う / 再試行する / 失敗時は素通し側へ倒す。
- `Enable-MsImeHiragana` は `VK_CONVERT` 後に 1000ms 待つよう修正（`c8d54d6` 以降、モード切替が IMM に
  反映される前に打鍵すると数キーをフックが処理するため）。
- T-14-05 の A モードでは `VK_NONCONVERT` を送って MS-IME を半角英数にした。`imm_ime_open=false`,
  `imm_conv_mode=null` でも `imm_ime_converting=false` のため `process_in_hook` になり、`nihongo+Enter` は
  `日本語` に確定した（`consumed=8/8`）。

#### 4.1.9 T-18 連続文の非復唱（実モデル）E2E の結果 — 2026-12-27

- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/52138398065
- 実行 commit: `ea897e8`（実装 `061225a` の `use_left_context` 既定 false を含む）
- 対象: `real-model` ジョブ内 `Invoke-InstallerRealModelE2E.ps1`（T-11I-24/25 相当の T-18-01/02）
- 結果: **2 項目中 PASS 2 / FAIL 0 / SKIP 0**（T-11I 全体 25/25 PASS、T-11 手動 16/16 PASS）

| ID | 合否 | 実測 |
|---|---|---|
| T-18-01 | PASS | フック（テスト用エディタ）: A=[今日は良い天気ですね] → B=[明日は雨が降る予定です]、combined=[今日は良い天気ですね明日は雨が降る予定です]、countA=1、promptTokens=21 → 36 → 50 |
| T-18-02 | PASS | TSF（メモ帳）: A=[今日は良い天気ですね] → B=[明日は雨が降る予定です]、combined=[今日は良い天気ですね明日は雨が降る予定です]、countA=1、promptTokens=57 → 58 → 59 |

補足:
- 文A の読み `kyouhaiitenkidesune` に対する実モデルの出力は「今日は良い天気ですね」、文B は「明日は雨が降る予定です」。
  どちらも A の復唱は無く、B は A の文を含まない。
- T-11I の 25/25 PASS には T-18-01/02 を含む。T-11 手動（`Invoke-RealModelE2E.ps1`）も 16/16 PASS。
- 実モデルの変換結果はモデル依存のため、合否は「A が全体で 1 回だけ（復唱なし）」「B 部分が 4 文字以上」
  「metrics が A/B で増加」で判定し、実測テキストを記録する。

#### 4.1.10 T-19 英単語候補・F10 即時英字確定 E2E の結果 — 2026-12-29

- Run: https://github.com/Fogrexon/tsuzuri/actions/runs/52426923943
- 実行 commit: `ef973c0`（実装 `e589903` を含む）
- 結果: フック **9 チェックすべて PASS**（T-19-01〜07）、TSF **TSF-21〜25 すべて PASS**（TSF 全体 25/25）

| ID | 経路 | 実測 |
|---|---|---|
| T-19-01 | フック | google + Space → `[1:google] 2:Google 3:...`（日本語候補も残る）、Enter → google |
| T-19-02 | フック | Tab → `1:google [2:Google]`、Enter → Google |
| T-19-03 | フック | google + Enter → google |
| T-19-04 | フック | google 確定 + nihongo + Enter → google日本語 |
| T-19-05 | フック | fogrex + F10 → fogrex |
| T-19-06 | フック | nihongo + F10 → nihongo |
| T-19-07 | フック | nihongo + Space + F10 → nihongo |
| TSF-21 | TSF | google + Space → 候補 `1:google 2:Google 3:ごごぇ 4:ゴゴェ`、Enter → google |
| TSF-22 | TSF | google + Space + Down + Enter → Google |
| TSF-23 | TSF | python + Enter → python、tenki + Enter → 天気 → python天気 |
| TSF-24 | TSF | fogrex/nihongo/変換中 nihongo + F10 → それぞれ fogrex/nihongo/nihongo |
| TSF-25 | TSF | 未入力 F10 → 素通し（edit=[]） |

補足:
- T-03 は e589903 で `nihongo` の候補に `4:nihongo`（英字）が追加されたため、4 候補に期待値を更新（Tab 3→4→1、↑ は 4 へ）。
- T-19-08（フックの未入力 F10）は WinForms エディタが F10 でメニューループに入り `DoEvents` が返らないため削除。
  未入力 F10 の素通しは TSF-25 で確認した。
- T-19-01 の初回は stderr の選択候補が `[1:google]` と括弧付きなのにパターンを `1:google` にしていたため FAIL
  （テスト側のパターン誤り）。修正して PASS。

### 4.2 Linux 上の自己試験（2026-12-24）

2026-12-24 / Linux（Debian 13）+ PowerShell 7.4.6（使い捨て Pod `dsh-pscheck-1798072309` 内で実行、終了後に削除）。
**ここで測ったのは判定ロジックであって、Tsuzuri の取りこぼし試験そのものではない。**

| 対象 | 結果 |
|---|---|
| 差分判定の自己試験 14 項目（文字列生成・同一・1 文字欠け・重複・隣接転置・末尾切り詰め・空・合否判定・差分表示） | 14/14 PASS |
| ランダム変異 401 ケースと独立実装（Python）の突合（欠け/重複/転置/置換/切り詰め/先頭欠落を 0〜3 個合成） | 不一致 0 |
| エラー切り分け用の文字列生成（`-Seed` 固定で 200 文字・再現可能） | 同一 seed で同一文字列を確認 |
| `SendInput` 用の C# 構造体（`INPUT` 40 バイト・`KEYEVENTF_UNICODE` のフラグと `wScan`） | コンパイルと値の生成を確認 |
| `-DryRun` の計画出力（25/50/100/burst × 反復） | 間隔・本数が想定どおり |
| フック受信数のログ読み取り（増分だけを読む・見つからない場合 -1） | 200 → 199 の増分読み取りを確認 |
| 模擬 JSONL（`hook_key` 200 行＋`send_input`＋Enter 行）の読み取り | `HookCount=201` / 2 反復・OFF 相当 0 を確認 |
| スタブ OpenAI サーバ（`stub_openai_server.py`） | `py_compile`、`/v1/models` 200、`/v1/chat/completions` が 50ms 遅延で `{"candidates":["にほんご"]}` を返すことを確認 |
| 全 PS スクリプトの構文検査（AST） | 4 ファイル OK |

### 4.3 記録の書式（1 行 1 本）

```
日時 / 条件ID / アプリ / エンジン / 速度 / 反復 / 送信文字 / 受理 / フック受信 / 受信文字 / 欠け / 余剰 / 入れ替わり / 判定 / ログ
```

FAIL の行には、最初の不一致位置と前後 12 文字、切り分けの結論（2.6 のどれか）を付ける。
