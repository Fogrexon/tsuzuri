# キー取りこぼし試験ハーネス（tools/win/keydrop）

SPEC 5.3（200 文字の高速入力で欠けがないこと）を測るための Windows 用スクリプト。
試験計画と合否基準の正本は `docs/TESTS.md`。

> **状態: 雛形（Windows 実機では未実行）**。
> 差分判定ロジックだけは Linux の PowerShell 7.4.6 で実測済み（末尾「実測記録」）。

## 1. 事前に必要なもの

1. **パススルー（計測）モード**。Tsuzuri が打鍵を変換してアプリへ出すため、素のままだと
   受け側には変換後のひらがな/漢字が入り、送信したローマ字と比べられない。
   実装に「変換せず素通しする」経路（例 `--passthrough-trace`）を用意してもらい、
   その状態で本ハーネスを回す。無い場合の代替は 5 章。
2. **非管理者で実行**。管理者権限で動くウィンドウには UIPI で入力が届かない。
3. **対話デスクトップ**。サービス／セッション 0 では `SendInput` もフックも動かない。
4. **STA**。テスト用エディタとクリップボードを使うため `powershell.exe -STA`（PS 5.1 は既定で STA）。
5. **送り方の使い分け**。`KEYEVENTF_UNICODE` で注入した入力は、`WH_KEYBOARD_LL` では
   `vkCode = VK_PACKET (0xE7)` として届く。フックが VK コードで文字を組んでいる場合、
   Unicode 送信はキーとして認識されない。**フックの受信数を見る試験は `-SendMode vk`**、
   アプリへの到達だけを見るなら `unicode`。どちらで測ったかを記録する（バーストは常に Unicode）。

6. **注入キーを処理する試験モード（未実装・要相談）**。現状のフックは
   `LLKHF_INJECTED` 付きの入力を捨てる（`win32_hook.rs`）。そのため、このまま回すと
   打鍵は Tsuzuri を通らず素通しされ、**欠け 0 の中身のない PASS** になる。
   ハーネスは実行前に「`kakikukeko` を送って変換されるか」を確かめ、
   素通しなら終了コード 2 で止まる（`-SkipSmokeCheck` で回避可）。
   必要な実装は `docs/TESTS.md` 2.8。

## 2. 動かす

```powershell
# 0) どこでも動く自己試験（Windows API を触らない）
pwsh -NoProfile -File .\Invoke-KeyDropTest.ps1 -SelfTest

# 1) 実行計画だけ見る（送信しない）
pwsh -NoProfile -File .\Invoke-KeyDropTest.ps1 -DryRun -Rates 25,50,100 -Repeat 10

# 2) テスト用エディタへ 3 水準 × 10 反復
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -Engine fixed-dummy -Rates 25,50,100 -Repeat 10

# 3) メモ帳へ（ウィンドウタイトルは正規表現）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target notepad -WindowTitle 'メモ帳|Notepad' -Rates 50 -Repeat 3

# 4) フックの受信数まで突合する（実打鍵に近い仮想キー送信）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -SendMode vk -Rates 50 -Repeat 3 -AppLog .\tsuzuri.log -HookPattern 'hook received keys=(\d+)'

# 5) Direct（素通し）モードで測る。先に手動で Ctrl+Space を押して DIRECT にしておく
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -ImeMode direct -Rates 25,50,100 -Repeat 10

# 6) Hiragana モードで変換後と比べる（期待値は --sim で作る）
pwsh -NoProfile -Command "Import-Module .\KeyDrop.Diff.psm1 -Force; New-RomajiCorpus -Length 200 -Seed 20261224 -IncludeSpace | Set-Content .\corpus.txt -NoNewline"
#   corpus.txt を tsuzuri-win --sim に流し、確定結果を expected.txt に保存しておく
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 `
    -Target self -ImeMode hiragana -ExpectedFile .\expected.txt -Rates 25,50,100 -Repeat 10

# 7) バースト（間隔 0、キュー限界の確認。合否対象外）
powershell.exe -STA -NoProfile -File .\Invoke-KeyDropTest.ps1 -Target self -Rates 0 -Repeat 3
```

VSCode・ブラウザも `-WindowTitle` を変えるだけで同じ手順。ブラウザは入力欄をクリックして
フォーカスを当ててから実行する（ウィンドウは前面化するが、フィールドのフォーカスまでは面倒を見ない）。

## 3. 引数

| 引数 | 既定 | 意味 |
|---|---|---|
| `-Target` | `self` | `self`（テスト用エディタ）/ `notepad` / `vscode` / `browser` |
| `-WindowTitle` | 空 | `self` 以外で必須。`Get-Process` の MainWindowTitle に正規表現で一致させる |
| `-Engine` | `fixed-dummy` | 記録用ラベル（`fixed-dummy` / `local-llm`）。実際の切替は Tsuzuri 側で行う |
| `-ImeMode` | `hiragana` | `direct`（素通し）/ `hiragana`（変換込み）。妥当性ゲートの期待値が変わる |
| `-ExpectedFile` | 空 | 期待文字列のファイル。Hiragana モードで変換後の本文と比べるときに使う |
| `-SendMode` | `unicode` | `unicode` = `KEYEVENTF_UNICODE`（指定どおりの送り方）/ `vk` = 仮想キー＋Shift（フックが実打鍵として見る） |
| `-Rates` | `25,50,100` | 文字/秒。`0` は 1 回の SendInput に全イベントを詰めるバースト |
| `-Length` / `-Seed` | 200 / 20261224 | 送る文字列の長さと生成 seed。同じ seed なら毎回同じ文字列 |
| `-Repeat` | 10 | 各速度の反復回数 |
| `-SettleMs` | 5000 | 打鍵後に文字が出るのを待つ上限（LLM 変換の完了待ち） |
| `-CommitKey` | `enter` | 200 文字のあとに送る確定キー（`enter` / `none`）。Tsuzuri は確定でアプリへ出す |
| `-SkipSmokeCheck` | - | 妥当性ゲート（変換されているかの事前確認）を飛ばす。自己試験用の裏口 |
| `-OutDir` | `./results` | 出力先 |
| `-AppLog` / `-HookPattern` | 空 | フック受信数をログから拾うときの正規表現（数字 1 つをグループ 1） |
| `-SelfTest` / `-DryRun` | - | Windows 非依存の自己試験／計画表示 |

## 4. 出力

| ファイル | 中身 |
|---|---|
| `results/summary.csv` | 1 行 1 本。rate, rep, 受信文字, 欠け, 余剰, 入替, 実測速度, 最大間隔, 判定 |
| `results/runs.jsonl` | 同内容の生ログ（追記用） |
| `results/report.md` | 人間用の表 |

終了コードは 0 = 全 PASS、1 = FAIL あり、2 = 実行環境の問題（妥当性ゲート不成立を含む）。
FAIL のときは最初の不一致位置と前後 12 文字を `^` 付きで表示する。

## 5. ログとの突合（パススルーが無い場合の代替）

`-AppLog` に Tsuzuri の入力トレースログを渡し、`-HookPattern` で「フックが受けたキー数」を拾う。
パターン例（実装のログ形式に合わせて調整する。**未確認**）:

```powershell
-HookPattern 'hook received keys=(\d+)'
```

突合の読み方は `docs/TESTS.md` 2.4・2.6。要点だけ:

| 関係 | 疑うところ |
|---|---|
| 送信 > 受理 | SendInput / OS（UIPI・セッション・キュー溢れ） |
| 受理 > フック受信 | フックコールバックの処理落ち・タイムアウトで OS が外した |
| フック受信 > 受信文字 | DP の追いつき遅れ、送出側の取りこぼし |
| 数は合うが文字列が違う | 変換・同期・挿入位置 |

受信側の文字列比較が変換後の値になってしまう場合は、**受信文字数の一致**（フック受信数と
受信文字数）だけを判定に使い、文字種の正しさは T-02/T-05 に任せる。

## 6. 自動化が動かないときの手動手順

1. Tsuzuri をパススルー（または入力トレース有効）で起動する。
2. テスト用エディタ（メモ帳でもよい）を開き、カーソルを置く。
3. `-DryRun` で出した 200 文字の文字列を、指定速度で人手または別ツールで打つ。
   - 25 文字/秒 = 40ms 間隔、50 = 20ms、100 = 10ms。人間には無理なので、
     自動化できるのはこのハーネスか AutoHotkey 等の送信ツールだけ。手動でやる場合は
     「バースト（可能な限り速く）」条件のみ意味がある。
4. 打ち終わったら受信欄を全選択してコピーし、`-Expected` 相当の文字列と差分を取る。
   差分の判定は `Compare-KeyDropText` を直接呼べばよい:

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
- **現状の実装では、このハーネスは「測れない」**。`LLKHF_INJECTED` を持つ入力をフックが
  捨てるため（1 章 6）。実装側の試験モード待ち。
- 100 文字/秒は OS のタイマー分解能に近い。実測速度（`ActualRate`）が目標 ±20% を外れたら
  「その速度では測れていない」と記録する。
- 管理者権限のウィンドウ、セッション 0、画面ロック中は対象外。

## 8. 実測記録

2026-12-24 / Linux（Debian 13）+ PowerShell 7.4.6（使い捨て Pod 内、dsh-pscheck-1798072309）

| 内容 | 結果 |
|---|---|
| `-SelfTest`（14 項目: 文字列生成・同一・欠け・重複・入れ替え・切り詰め・空・合否判定・表示） | 14/14 PASS |
| ランダム変異 401 ケース（欠け/重複/転置/置換/切り詰め/先頭欠落を 0〜3 個合成）と独立実装（Python）の突合 | 401 ケースで不一致 0 |
| `-DryRun`（25/50/100/burst、10 反復） | 計画どおりの間隔・本数を出力 |
| フック受信数のログ読み取り（増分読み・不一致時 -1） | 増分 200 → 199 の読み取りを確認 |
| 妥当性ゲートの判定（空・素通し・変換済み） | 分岐の実装を確認（実機では未実行） |

**Windows 実機での入力試験は未実施。** 上の記録は判定ロジックの検証であって、
Tsuzuri の取りこぼし試験の結果ではない。
