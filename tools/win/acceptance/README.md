# Tsuzuri 受入テスト（tools/win/acceptance）

`docs/TESTS.md` の T-01〜T-08 を Windows 実機で自動実行するスクリプト群。
CI では `.github/workflows/windows-acceptance.yml`（workflow_dispatch）が全部を回す。

| ファイル | 担当 |
|---|---|
| `Invoke-TsuzuriAcceptance.ps1` | T-01〜T-06・T-08。tsuzuri-win を注入受理モードで起動し、テスト用エディタ／メモ帳／Edge に打鍵して確定文字列と stderr（候補・RAW・`[? cost=]`）を検証する |
| `Invoke-T07KeyDrop.ps1` | T-07 のオーケストレータ。IME の起動・停止、`--sim` での期待値生成、ハーネス起動、`direct` / `hiragana` / `off-check` の実行、スタブ LLM の起動・停止 |
| `stub_openai_server.py` | T-07 の「変換待ちを挟む」条件用の OpenAI 互換スタブ（stdlib のみ）。遅延 ms を指定でき、プロンプトの「読み: カタカナ」をひらがなに戻して candidates として返す |
| `Invoke-TsfE2E.ps1` | T-09 TSF TIP E2E。`tsuzuri_tsf.dll` を登録→ja-JP の入力プロファイルに設定→メモ帳/Edge で打鍵し、確定・Esc・候補切替・候補ポップアップ・学習辞書を実測する（PowerShell 5.1 + 対話デスクトップ） |

## 実行（ローカル Windows）

前提: `cargo build -p tsuzuri-win --release` 済み、対話デスクトップ、`pwsh`（PowerShell 7）、
Edge 試験には Edge が必要。PowerShell 5.1 でも動くが、
スクリプトは UTF-8 BOM 付き（BOM を消さないこと）。

```powershell
# T-01〜T-06, T-08（テスト用エディタ・メモ帳・Edge。VSCode は無ければ SKIP）
pwsh -NoProfile -STA -File .\tools\win\acceptance\Invoke-TsuzuriAcceptance.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\acceptance

# T-07: Direct モード（ハーネスが Ctrl+Space で切り替え）
pwsh -NoProfile -STA -File .\tools\win\acceptance\Invoke-T07KeyDrop.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\t07-direct -Mode direct

# T-07: Hiragana モード（期待値は --sim で生成）
pwsh -NoProfile -STA -File .\tools\win\acceptance\Invoke-T07KeyDrop.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\t07-hiragana -Mode hiragana

# T-07: Hiragana モード + OpenAI 互換スタブ（200ms 遅延）
#   python が PATH にあること。スタブの起動・停止はスクリプトが行う。
pwsh -NoProfile -STA -File .\tools\win\acceptance\Invoke-T07KeyDrop.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\t07-hiragana-llm `
    -Mode hiragana -StubPort 18080 -StubDelayMs 200

# T-07: 負の対照（テストモード OFF なら妥当性ゲートが exit 2 で止まること）
pwsh -NoProfile -STA -File .\tools\win\acceptance\Invoke-T07KeyDrop.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\t07-off-check -Mode off-check
```

`Invoke-T07KeyDrop.ps1` は終了コード 0=PASS、1=FAIL、2=環境/起動の問題。

## 設定・前提

- 学習辞書は無効（`TSUZURI_LEARNING_ENABLED=false`）にして候補順を固定する。
- `TSUZURI_ENDPOINT` / `TSUZURI_MODEL` / `TSUZURI_PROMPT_FORMAT` / `TSUZURI_ENTER_BEHAVIOR` / `TSUZURI_CONFIG` は
  スクリプト内で消してから起動する（`-StubPort` のときだけスタブを指す）。
- 妥当性ゲート（ハーネス内蔵）: 先に `kakikukeko` + Enter を送り、変換されることを確かめる。
  テストモード OFF や `-SendMode unicode` では「測定不能」で exit 2 になる。
- **T-07 の `local-llm` 条件は実モデルではない**。`stub_openai_server.py` による OpenAI 互換の
  スタブ（200ms 遅延、読みをそのまま返す）で、変換エンジン呼び出しを挟んだときの取りこぼし・同期
  だけを見る。実モデルの品質・速度は入力調査・入力実装の担当範囲。

## 結果の見方

- `results/t07-*/t07-summary.json`: モード・合否・`harness_exit`・IME 生存・失敗時の stderr 末尾
- `results/t07-*/harness/summary.csv`: 1 本ごとの欠け/余剰/入替・`HookCount`・`Accepted`・`ActualRate`
- `results/t07-*/tsuzuri-trace.jsonl`: `hook_key` / `send_input` の JSONL（フック受信の一次ログ）
- `results/acceptance/report.md`・`results.json`・`results.csv`: 受入テストの 1 項目ごとの判定

## 注意

- スクリプトは UTF-8 BOM 付きで保存する（Windows PowerShell 5.1 のため。BOM なしだと文字化けして構文エラー）。
- `Invoke-TsuzuriAcceptance.ps1` は IME を 1 プロセス起動し、途中でクラッシュした場合は以後の項目が
  連鎖的に FAIL になる（判定を読み解くときは最初の FAIL と `tsuzuri-stderr.log` の panic を見る）。
- テスト用エディタは複数行 TextBox（`AcceptsReturn=false`）だが、Direct モードの Enter 素通しは
  改行になる。T-04 の期待値は「改行のみ可」として扱っている。
- 直近の Windows 実機結果は `docs/TESTS.md` 4.1 章（2026-12-24、commit d7ded2c、run 51506741682）。


## T-09 TSF TIP E2E（`Invoke-TsfE2E.ps1`）

TSF の COM DLL `tsuzuri_tsf.dll` を実アプリ（メモ帳・Edge）で使う E2E。低レベルフックの T-01〜T-08 とは
別物で、`windows-acceptance.yml` の `tsf` ジョブが実行する。

```powershell
# ビルド（リポジトリルートで）
cargo build -p tsuzuri-tsf --release --locked

# 実行（Windows PowerShell 5.1 推奨。管理者で）
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-TsfE2E.ps1 `
    -DllPath .\target\release\tsuzuri_tsf.dll -OutDir .\results\tsf
```

やること:
1. `regsvr32 /s tsuzuri_tsf.dll` で登録し、CLSID と CTF TIP LanguageProfile を確認。
2. `New-WinUserLanguageList ja-JP` の `InputMethodTips` を `0411:{CLSID}{ProfileGUID}` にし、
   `Set-WinUserLanguageList -Force` と `Set-WinDefaultInputMethodOverride -InputTip <同 tip>` を設定。
3. メモ帳（classic）を起動し、`tsuzuri_tsf.dll` がロードされていることを確認して打鍵。
   - `nihongo` + Enter → 日本語 / `Space`→`Down`→`Enter` → にほんご / `Esc`+Enter → nihongo /
     `Esc`×2 → 破棄 / 候補ポップアップの可視ウィンドウ・UIA 差分 / 学習辞書 `%APPDATA%\tsuzuri\learning.json`
4. Edge をデータ URL（textarea オートフォーカス）で起動して `tenki` + Enter → 天気、DLL ロード確認。
5. 言語リストを元に戻して `regsvr32 /u /s`（`-KeepRegistered` で残す）。

結果: `results.json` / `report.md` / `diagnostics.txt` / `tsf-candidates-state.png` / `tsuzuri-learning.json`。
終了コードは 0=PASS、1=FAIL あり。CI では `-f run_acceptance=false` を付けると tsf ジョブだけ回る。

注意:
- TSF DLL はアプリのプロセス内で動き、アプリ起動時の環境変数と `%APPDATA%\tsuzuri\tsuzuri.toml` を読む。
  スクリプトは `TSUZURI_*` を消してから起動し、FixedDummy（未設定時フォールバック）で判定する。
- 学習辞書は共有される。`nihongo` を一度 `にほんご` で確定すると以後 `nihongo`+Enter は `にほんご` が優先される
  （TSF-12）。Edge のテストは学習の影響を受けない語（`tenki`）を使う。
- 候補ポップアップは可視ウィンドウ（EnumWindows）またはアプリの UIA サブツリーで観測できなければ FAIL。
- 最新の結果は `docs/TESTS.md` 4.1.4（2026-12-25、run 51822899342、commit 89c367d、候補ポップアップ実装 `ad74dc4` 後: PASS 12 / FAIL 0 / SKIP 1）。
