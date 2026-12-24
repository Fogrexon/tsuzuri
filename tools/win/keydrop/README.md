# キー取りこぼし試験ハーネス（tools/win/keydrop）

SPEC 5.3（200 文字の高速入力で欠けがないこと）を測るための Windows 用スクリプト。
試験計画と合否基準の正本は `docs/TESTS.md`。

> **状態: Windows 実機では未実行**。
> 差分判定ロジックとトレースの読み取りは Linux の PowerShell 7.4.6 で実測済み（末尾「実測記録」）。
> 実装側の試験用フックモード（`--test-accept-injected` / `--test-trace-log`）は commit `fed575d` で利用可能。

## 1. 事前に必要なもの

1. **注入受理＋トレース有効で Tsuzuri を起動する**。通常起動ではフックが `LLKHF_INJECTED` の
   入力を捨てるため、ハーネスの `SendInput` は Tsuzuri を通らない（`docs/TESTS.md` 2.8）。
   既定 OFF の試験専用オプションを付けて起動する。

   ```powershell
   cargo run -p tsuzuri-win -- --test-accept-injected --test-trace-log .\tsuzuri-trace.jsonl
   ```

   | 用途 | CLI | 環境変数 | `tsuzuri.toml` |
   |---|---|---|---|
   | 外部注入を受理 | `--test-accept-injected` | `TSUZURI_TEST_ACCEPT_INJECTED=1` | `[test] accept_injected = true` |
   | トレース有効 | `--test-trace` | `TSUZURI_TEST_TRACE=1` | `[test] trace_enabled = true` |
   | トレース出力先 | `--test-trace-log <path>` | `TSUZURI_TEST_TRACE_LOG=<path>` | `[test] trace_log_path = "..."` |

   - Tsuzuri 自身の送出は `dwExtraInfo = TSUZURI_SENDINPUT_SIGNATURE`（`0x5453_5a52`）付きで、
     モードに関係なく常に自己除外される。ハーネスの入力は `dwExtraInfo = 0` なので外部注入として受理される。
   - `--test-trace-log <path>` はトレースも有効にする。**出力先を指定しないと stderr に出るだけで、
     ハーネス（`-AppLog`）からは読めない。**
   - 環境変数は `1|true|yes|on` で有効、`0|false|no|off` で無効。
2. **`-SendMode vk` で送る（既定）**。`KEYEVENTF_UNICODE` の注入は `WH_KEYBOARD_LL` に
   `vkCode = VK_PACKET (0xE7)` で届き、`translate_vk` の対象外。`vk` は通常の仮想キー
   （必要なら Shift 付き）で送る。`unicode` は「アプリに文字が届くか」の確認用に残している。
3. **非管理者で実行**。管理者権限で動くウィンドウには UIPI で入力が届かない。
4. **対話デスクトップ**。サービス／セッション 0 では `SendInput` もフックも動かない。
5. **STA**。テスト用エディタとクリップボードを使うため `powershell.exe -STA`（PS 5.1 は既定で STA）。
6. **どの IME モードで測るか**。`Ctrl+Space`（または半角/全角キー）を**手動で**押して切り替える
   （ハーネスはモード切替を送らない）。
   - `Direct`（`-ImeMode direct`）: 打鍵は素通しでアプリへ渡る。受信文字列 = 送信文字列なので
     文字列レベルの差分がそのまま使える。まずはこちらで 0 欠けを確認する。
   - `Hiragana`（`-ImeMode hiragana`、既定）: DP・変換・確定込み。受信は変換後になるため、
     トレース突合（`-AppLog`）か、`-ExpectedFile` に変換後の期待文字列を渡して比べる。
7. **妥当性ゲート**（ハーネス内蔵）。先に `kakikukeko` を送って変換されるかを確かめ、
   空・素通しのままなら**終了コード 2** で止まる（`-SkipSmokeCheck` で回避可）。
   注入受理モードを付け忘れていても、ここで止まるので中身のない PASS は出ない。

## 2. 動かす

```powershell
# 端末 A: 注入受理＋JSONL トレース有効で Tsuzuri を起動（既定 OFF のフラグ）
cargo run -p tsuzuri-win -- --test-accept-injected --test-trace-log .\tsuzuri-trace.jsonl

# 端末 B: ハーネス

# 0) どこでも動く自己試験（Windows API を触らない）
pwsh -NoProfile -File .\Invoke-KeyDropTest.ps1 -SelfTest

# 1) 実行計画だけ見る（送信しない）
pwsh -NoProfile -File .\Invoke-KeyDropTest.ps1 -DryRun -Rates 25,50,100 -Repeat 10

# 2) 本命: テスト用エディタへ 3 水準 × 10 反復（Hiragana、トレース突合あり）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -Rates 25,50,100 -Repeat 10 `
    -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'

# 3) Direct（素通し）モードで文字列比較。先に手動 Ctrl+Space を押して DIRECT にしておく
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -ImeMode direct -Rates 25,50,100 -Repeat 10 `
    -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'

# 4) メモ帳へ（ウィンドウタイトルは正規表現）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target notepad -WindowTitle 'メモ帳|Notepad' -SendMode vk -Rates 50 -Repeat 3 `
    -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'

# 5) Hiragana の受信文字列を期待値と突合（期待値は --sim で作る）
pwsh -NoProfile -Command "Import-Module .\KeyDrop.Diff.psm1 -Force; New-RomajiCorpus -Length 200 -Seed 20261224 -IncludeSpace | Set-Content .\corpus.txt -NoNewline"
#   corpus.txt を tsuzuri-win --sim に流し、確定結果を expected.txt に保存しておく
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -ImeMode hiragana -ExpectedFile .\expected.txt `
    -Rates 25,50,100 -Repeat 10 -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'

# 6) バースト（間隔 0、キュー限界の確認。合否対象外）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -Rates 0 -Repeat 3 -AppLog .\tsuzuri-trace.jsonl -HookPattern 'hook received keys=(\d+)'
```

VSCode・ブラウザも `-WindowTitle` を変えるだけで同じ手順。ブラウザは入力欄をクリックして
フォーカスを当ててから実行する（ウィンドウは前面化するが、フィールドのフォーカスまでは面倒を見ない）。

先に Tsuzuri を起動してからハーネスを実行する（ログファイルが無いとフック数は -1＝突合スキップ）。

## 3. 引数

| 引数 | 既定 | 意味 |
|---|---|---|
| `-Target` | `self` | `self`（テスト用エディタ）/ `notepad` / `vscode` / `browser` |
| `-WindowTitle` | 空 | `self` 以外で必須。`Get-Process` の MainWindowTitle に正規表現で一致させる |
| `-Engine` | `fixed-dummy` | 記録用ラベル（`fixed-dummy` / `local-llm`）。実際の切替は Tsuzuri 側で行う |
| `-ToggleIme` | - | 実行前に Ctrl+Space を 1 回送って IME モードを切り替える（Direct の自動化用。注入受理モードが必要） |
| `-IncludeSpace` | - | コーパスに語間の空白を含める。既定は英小文字のみ 200 文字（空白は Hiragana モードでフックに飲み込まれ、`--sim` の期待値と対応が取れないため） |
| `-ImeMode` | `hiragana` | `direct`（素通し）/ `hiragana`（変換込み）。妥当性ゲートの期待値が変わる |
| `-ExpectedFile` | 空 | 期待文字列のファイル。Hiragana モードで変換後の本文と比べるときに使う |
| `-SendMode` | `vk` | `vk` = 仮想キー＋必要なら Shift（フックが処理する）/ `unicode` = `KEYEVENTF_UNICODE`（`VK_PACKET` で届く） |
| `-Rates` | `25,50,100` | 文字/秒。`0` は 1 回の SendInput に全イベントを詰めるバースト |
| `-Length` / `-Seed` | 200 / 20261224 | 送る文字列の長さと生成 seed。同じ seed なら毎回同じ文字列 |
| `-Repeat` | 10 | 各速度の反復回数 |
| `-SettleMs` | 5000 | 打鍵後に文字が出るのを待つ上限（LLM 変換の完了待ち） |
| `-CommitKey` | `enter` | 200 文字のあとに送る確定キー（`enter` / `none`）。Tsuzuri は確定でアプリへ出す |
| `-SkipSmokeCheck` | - | 妥当性ゲート（変換されているかの事前確認）を飛ばす。自己試験用の裏口 |
| `-OutDir` | `./results` | 出力先 |
| `-AppLog` | 空 | Tsuzuri の JSONL トレースファイル（`--test-trace-log` の出力先） |
| `-HookPattern` | 空 | フック受信数をログから拾う正規表現（数字 1 つをグループ 1）。`'hook received keys=(\d+)'` |
| `-SelfTest` / `-DryRun` | - | Windows 非依存の自己試験／計画表示 |

## 4. 出力

| ファイル | 中身 |
|---|---|
| `results/summary.csv` | 1 行 1 本。rate, rep, 受信文字, 欠け, 余剰, 入替, 実測速度, 最大間隔, 判定 |
| `results/runs.jsonl` | 同内容の生ログ（追記用） |
| `results/report.md` | 人間用の表 |

終了コードは 0 = 全 PASS、1 = FAIL あり、2 = 実行環境の問題（妥当性ゲート不成立を含む）。
FAIL のときは最初の不一致位置と前後 12 文字を `^` 付きで表示する。

## 5. トレースログとの突合

Tsuzuri を `--test-trace-log <path>` で起動すると、1 イベント 1 行の JSONL が出る。
ハーネスに `-AppLog <path>` と `-HookPattern 'hook received keys=(\d+)'` を渡すと、
1 反復ごとに「前の反復以降に増えた行」だけを読み、最後に一致した `run_keys` を `HookCount` に記録する。

| `event` | 何を表すか | 主なフィールド |
|---|---|---|
| `hook_key` | フックが受けた keydown（1 キー 1 行） | `seq`, `run_keys`, `vk`, `scan`, `flags`, `extra_info`, `injected`, `decision`, `consumed`, `summary`, `ts_ms` |
| `send_input` | Tsuzuri 自身の確定送出（ハーネスの入力ではない） | `seq`, `run_keys`, `sent_events`, `accepted_events`, `unicode_chars`, `signature`, `summary`, `ts_ms` |
| 共通 | | `summary` = `hook received keys=<N> send_input_accepted=<N> unicode_chars=<N>` |

- `run_keys` は直近 Enter 以降の受信数。Enter の行は `run_keys=201`（200 文字＋Enter）を書いた後に
  0 へリセットされる。**1 反復の期待値は 201** で、ハーネスはこの最後の値（Enter 行）を拾う。
- 出力順は `send_input`（変換中の送出）→ Enter の `hook_key`（201）→ 内部リセット。
- トレースはフック内の同期処理で書かれる（変換完了後）。`-SettleMs` が変換より短いと、
  ハーネスが読み終えてしまう前にトレースが揃わないことがある。LLM 条件では長め（例 15000）にする。
- `decision` は `accept_physical` / `accept_external_injected` / `ignore_self_injected` /
  `ignore_external_injected`。テストモード OFF のとき外部注入は `ignore_external_injected` になり、
  フック数が 0 のままになる（＝ハーネスの妥当性ゲートで止まる）。

突合の読み方（`docs/TESTS.md` 2.4・2.6）。ハーネスの CSV 列と並べる:

| 関係 | 疑うところ |
|---|---|
| `SentEvents > Accepted` | SendInput / OS（UIPI・セッション・キュー溢れ） |
| `Accepted = 402` だが `HookCount < 201` | 受理判定・`translate_vk` で落ちた（`decision` が `ignore_*`／`-SendMode unicode`） |
| `HookCount = 201` だが受信文字列に欠け | DP の追いつき遅れ、送出側の取りこぼし |
| 数は合うが文字列が違う | 変換・同期・挿入位置 |

受信側の文字列比較が変換後の値になってしまう場合（Hiragana）は、まず `HookCount` と
受信文字数で取りこぼしを見て、文字種の正しさは T-02/T-05 に任せる。

## 6. 自動化が動かないときの手動手順

1. Tsuzuri を起動する。手打鍵は `LLKHF_INJECTED` が付かないので試験モードは不要。
   Direct モードで文字列をそのまま比べるなら `Ctrl+Space` で DIRECT にしておく。
   （別ツールから `SendInput` で流し込むなら、Tsuzuri を `--test-accept-injected` 付きで起動する。）
2. テスト用エディタ（メモ帳でもよい）を開き、カーソルを置く。
3. `-DryRun` で出した 200 文字の文字列を、指定速度で人手または別ツールで打つ。
   - 25 文字/秒 = 40ms 間隔、50 = 20ms、100 = 10ms。人間には無理なので、
     自動化できるのはこのハーネスか AutoHotkey 等の送信ツールだけ。手動でやる場合は
     「バースト（可能な限り速く）」条件のみ意味がある。
4. 打ち終わったら受信欄を全選択してコピーし、期待値と差分を取る。
   Direct モードなら期待値は送信したローマ字そのもの:

```powershell
Import-Module .\KeyDrop.Diff.psm1 -Force
$expected = New-RomajiCorpus -Length 200 -Seed 20261224 -IncludeSpace
$actual = Get-Clipboard -Raw          # 受信欄を全選択コピーした後
Compare-KeyDropText -Expected $expected -Actual $actual
Format-KeyDropDiff -Expected $expected -Actual $actual
```

## 7. 既知の限界

- Windows 実機での通し実行は未実施。`SendInput` まわり（構造体サイズ・前景ウィンドウ・
  クリップボード）は実機で最初に一度確認すること。
- `-Target self` のエディタは単純な `TextBox`。リッチテキストや IME 有効状態の検証はしない。
- 注入受理モードを付けずに起動すると、ハーネスは**妥当性ゲートで止まる**（何も測らない PASS は出ない）。
- トレースは `--test-trace-log <path>` でファイル出力したときだけハーネスから読める（stderr は読めない）。
- 100 文字/秒は OS のタイマー分解能に近い。実測速度（`ActualRate`）が目標 ±20% を外れたら
  「その速度では測れていない」と記録する。
- 管理者権限のウィンドウ、セッション 0、画面ロック中は対象外。

## 8. 実測記録

2026-12-24 / Linux（Debian 13）+ PowerShell 7.4.6（使い捨て Pod 内）

| 内容 | 結果 |
|---|---|
| `-SelfTest`（14 項目: 文字列生成・同一・欠け・重複・入れ替え・切り詰め・空・合否判定・表示） | 14/14 PASS |
| ランダム変異 401 ケース（欠け/重複/転置/置換/切り詰め/先頭欠落を 0〜3 個合成）と独立実装（Python）の突合 | 401 ケースで不一致 0 |
| `-DryRun`（25/50/100/burst、10 反復） | 計画どおりの間隔・本数を出力 |
| フック受信数のログ読み取り（増分読み・不一致時 -1） | 増分 200 → 199 の読み取りを確認 |
| 2026-12-24 実装（`fed575d`）のトレース書式での読み取り: `hook_key` 200 行＋`send_input`＋Enter 行（`run_keys=201`） | 模擬 JSONL 2 反復で増分読み取りが `HookCount=201` / `201`、合否判定 PASS、OFF 相当（keys=0）では 0（実機の送出は未実施） |

## 9. Windows 実機での結果（2026-12-24）

GitHub Actions `windows-latest`（対話デスクトップ session 2、`pwsh -STA`）で実行した。
詳細は `docs/TESTS.md` 4.1、実行は `.github/workflows/windows-acceptance.yml`（run 51506741682、commit d7ded2c）。

| 条件 | 本数 | 結果 |
|---|---|---|
| Direct + FixedDummy | 25/50/100 文字/秒 × 10 | PASS 30/30。欠け 0・余剰 0・入れ替わり 0、`HookCount=201`・`Accepted=402` |
| Hiragana + FixedDummy（期待値 `--sim`、111 文字） | 同上 | PASS 30/30。同上 |
| Hiragana + OpenAI 互換スタブ（200ms 遅延） | 同上 | PASS 30/30。同上 |
| 注入受理 OFF（ゲートのみ） | 1 | 想定どおり exit 2（測定不能） |

Direct モードの確定 Enter は複数行 TextBox に改行（`\r\n`）を残すため、`-ImeMode direct` かつ
`-CommitKey enter` のときは受信文字列の末尾 CR/LF を差分から除く。
1 つ前の run（51503297005）では Hiragana 100 文字/秒の 1 本が実測 42.1 文字/秒に落ちた（欠け 0）が、
今回の run は 99.4–100.2 に収まり再現しなかった（ランナー負荷でぶれる。毎回 `ActualRate` を記録する）。
