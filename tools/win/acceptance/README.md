# Tsuzuri 受入テスト（tools/win/acceptance）

`docs/TESTS.md` の T-01〜T-11 を Windows 実機で自動実行するスクリプト群。
CI では `.github/workflows/windows-acceptance.yml`（workflow_dispatch）が `windows`・`tsf`・`tray-settings`・`real-model` の 4 ジョブで回す
（`real-model` は `-f run_real_model=true` の opt-in、既定 OFF）。

| ファイル | 担当 |
|---|---|
| `Invoke-TsuzuriAcceptance.ps1` | T-01〜T-06・T-08。tsuzuri-win を注入受理モードで起動し、テスト用エディタ／メモ帳／Edge に打鍵して確定文字列と stderr（候補・RAW・`[? cost=]`）を検証する |
| `Invoke-T07KeyDrop.ps1` | T-07 のオーケストレータ。IME の起動・停止、`--sim` での期待値生成、ハーネス起動、`direct` / `hiragana` / `off-check` の実行、スタブ LLM の起動・停止 |
| `stub_openai_server.py` | T-07 の「変換待ちを挟む」条件用の OpenAI 互換スタブ（stdlib のみ）。遅延 ms を指定でき、プロンプトの「読み: カタカナ」をひらがなに戻して candidates として返す |
| `Invoke-TsfE2E.ps1` | T-09 TSF TIP E2E。`tsuzuri_tsf.dll` を登録→ja-JP の入力プロファイルに設定→メモ帳/Edge/ポータブル VSCode で打鍵し、確定・Esc・候補切替・候補ポップアップ・学習辞書を実測する（PowerShell 5.1 + 対話デスクトップ） |
| `Invoke-TraySettingsE2E.ps1` | T-10 トレイ常駐・設定画面 E2E。`--settings` のウィンドウ・コントロール・未設定時初期値・注意書き・保存→TOML 反映→再読込→キャンセル、常駐起動のトレイ登録（`Shell_NotifyIconGetRect`）・メニュー・モード切替・トレイからの設定画面起動・終了を実測する（PowerShell 5.1 + 対話デスクトップ） |
| `Invoke-RealModelE2E.ps1` | T-11 実モデル E2E。サイドカー有効の tsuzuri-win で実 llama-server.exe + 最終 GGUF を変換（nihongo→日本語、ashita→明日）し、/health・/v1/models・/metrics 増加・子プロセス・反復速度 p50/p95・トレイ終了を確認。TSF 経由の実モデル変換も確認する（PowerShell 5.1 + 対話デスクトップ） |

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
- 直近の Windows 実機結果は `docs/TESTS.md` 4.1 章（T-01〜T-08: 2026-12-24、commit d7ded2c、run 51506741682 / T-09: 4.1.4 / T-10: 4.1.5 / T-11: 4.1.6）。


## T-09 TSF TIP E2E（`Invoke-TsfE2E.ps1`）

TSF の COM DLL `tsuzuri_tsf.dll` を実アプリ（メモ帳・Edge・ポータブル VSCode）で使う E2E。低レベルフックの T-01〜T-08 とは
別物で、`windows-acceptance.yml` の `tsf` ジョブが実行する。

```powershell
# ビルド（リポジトリルートで）
cargo build -p tsuzuri-tsf --release --locked

# 実行（Windows PowerShell 5.1 推奨。管理者で）
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-TsfE2E.ps1 `
    -DllPath .\target\release\tsuzuri_tsf.dll -OutDir .\results\tsf

# VSCode も含める場合はポータブル版 Code.exe を渡す（-SkipVscode で省略可）
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-TsfE2E.ps1 `
    -DllPath .\target\release\tsuzuri_tsf.dll -CodeExePath .\VSCode-win32-x64-1.151.1\Code.exe -OutDir .\results\tsf
```

やること:
1. `regsvr32 /s tsuzuri_tsf.dll` で登録し、CLSID と CTF TIP LanguageProfile を確認。
2. `New-WinUserLanguageList ja-JP` の `InputMethodTips` を `0411:{CLSID}{ProfileGUID}` にし、
   `Set-WinUserLanguageList -Force` と `Set-WinDefaultInputMethodOverride -InputTip <同 tip>` を設定。
3. メモ帳（classic）を起動し、`tsuzuri_tsf.dll` がロードされていることを確認して打鍵。
   - `nihongo` + Enter → 日本語 / `Space`→`Down`→`Enter` → にほんご / `Esc`+Enter → nihongo /
     `Esc`×2 → 破棄 / 候補ポップアップの可視ウィンドウ・UIA 差分 / 学習辞書 `%APPDATA%\tsuzuri\learning.json`
4. Edge をデータ URL（textarea オートフォーカス）で起動して `tenki` + Enter → 天気、DLL ロード確認。
5. VSCode（`-CodeExePath` 指定時）をポータブル起動し（一時 `--user-data-dir` / `--extensions-dir`）、
   Code.exe への DLL ロード、`nihongo` + Enter → 日本語、Space で候補ポップアップ、Space → Down → Enter → にほんご、
   学習辞書への記録と学習優先、Esc → Enter → 生ローマ字 nihongo を確認（TSF-11/14〜18）。
6. 言語リストを元に戻して `regsvr32 /u /s`（`-KeepRegistered` で残す）。

結果: `results.json` / `report.md` / `diagnostics.txt` / `tsf-candidates-state.png` / `tsuzuri-learning.json`。
終了コードは 0=PASS、1=FAIL あり。CI で TSF だけ回すときは `-f run_acceptance=false -f run_tray=false`
（`run_tray` の既定は `true` なので `-f run_acceptance=false` だけだと `tray-settings` も走る）。

注意:
- TSF DLL はアプリのプロセス内で動き、アプリ起動時の環境変数と `%APPDATA%\tsuzuri\tsuzuri.toml` を読む。
  スクリプトは `TSUZURI_*` を消してから起動し、FixedDummy（未設定時フォールバック）で判定する。
- 学習辞書は共有される。`nihongo` を一度 `にほんご` で確定すると以後 `nihongo`+Enter は `にほんご` が優先される
  （TSF-12）。Edge のテストは学習の影響を受けない語（`tenki`）を使う。
- 候補ポップアップは可視ウィンドウ（EnumWindows）またはアプリの UIA サブツリーで観測できなければ FAIL。
- 最新の結果は `docs/TESTS.md` 4.1.4（2026-12-29、run 52426923943、commit ef973c0、英単語候補・F10 の TSF-21〜25 追加後: **PASS 25 / FAIL 0 / SKIP 0**）。
  TSF-21〜25: google+Space の候補（google/Google）→Enter、Down→Google、python+tenki の混在、F10 即時英字確定（fogrex/nihongo/変換中）、未入力 F10 素通し。

### VSCode ポータブル版（TSF-11/14〜18）

ランナーに VSCode が無いため、固定版のポータブル zip を CI で取得して使う（tsf ジョブ）。

| 項目 | 値 |
|---|---|
| バージョン | **1.151.1 stable**（`product.json` commit `5333c1dd678257d8b3d71cbd683e0923ad2d3d0d`） |
| 取得元 | `https://update.code.visualstudio.com/1.151.1/win32-x64-archive/stable`（364,487,471 bytes） |
| zip SHA-256 | `4e6ab3d7468ea9c0aeb743c81a38af44031605be9e410f62d6f830ed5e46d75a` |
| 展開 | zip を展開すると `Code.exe` が直下にある（`Expand-Archive`） |
| 起動 | `Code.exe --user-data-dir <temp> --extensions-dir <temp> --new-window --disable-workspace-trust --skip-welcome --skip-release-notes --disable-gpu --locale=en <file>` |

- テストは `Code.exe` プロセスに `tsuzuri_tsf.dll` がロードされたことを確認し、テキストは Ctrl+A→Ctrl+C の
  クリップボードで読む（VSCode は Win32 Edit ではないため）。
- 候補ポップアップは Space 前後の可視トップレベルウィンドウ差分（`TsuzuriTsfCandidatePopup`）で観測する。
- 学習辞書は VSCode フェーズの前に消して独立させる（メモ帳・Edge の学習を持ち越さない）。

## T-10 タスクトレイ常駐・設定画面 E2E（`Invoke-TraySettingsE2E.ps1`）

常駐モードのトレイ（`Shell_NotifyIconW`）と `--settings` の設定画面を、Windows の実ウィンドウ・コントロール・
シェル登録・設定ファイルで検証する。`windows-acceptance.yml` の `tray-settings` ジョブが実行する。

```powershell
# ビルド（リポジトリルートで）
cargo build -p tsuzuri-win --release --locked

# 実行（Windows PowerShell 5.1 推奨。対話デスクトップ、管理者）
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-TraySettingsE2E.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -OutDir .\results\tray-settings
```

やること:
1. 既存の `tsuzuri-win` が無いことを確認し、`%APPDATA%\tsuzuri\tsuzuri.toml` をバックアップして削除（finally で復元）。
2. `--settings` で設定ウィンドウ（`TsuzuriSettingsWindowClass` / `Tsuzuri 設定 — v<ver>`）を開き、コントロール一式・
   未設定時の初期値（全 Edit 空、sidecar OFF、learning ON、combo 0）・リモート送信注意ラベル・推奨例ラベルを確認。
   ウィンドウタイトル・ID=117（`バージョン: v<ver>`）・ID=116（`現在: v<ver>（未確認）`）が
   `tsuzuri-win --version` の現在版と一致し、コントロールが画面内で見切れないこと（`TextFit`）を確認する。
3. 値を変更して保存（リモート URL、ダミー API キー、sidecar 有効・パス・ポート・追加引数、learning OFF 等）→
   確認 MessageBox の保存先・注意・再起動案内 → `%APPDATA%\tsuzuri\tsuzuri.toml` の全項目と未変更項目の保持を検査。
4. `--settings` を再実行して非秘密項目の復元と API キー欄の ES_PASSWORD マスクを確認し、無編集のまま再保存して
   API キー等が保持されることを確認（ラウンドトリップ）。別起動ではキャンセルして exit 0・ファイルのハッシュ不変を確認。
5. 常駐起動（`--config tray-test.toml`）で非表示の `TsuzuriTrayHostClass` ウィンドウ、プロセス生存、
   `Shell_NotifyIconGetRect(hWnd, uID=1)` が S_OK で画面内の矩形を返すことを確認。
6. トレイの右クリック通知（`WM_APP+101`／`WM_RBUTTONUP`）でメニューを開き、先頭の無効項目 id=1000
   （`grayed=True`、`Tsuzuri v<ver>`）と区切り、既存項目（モード切替・設定を開く・終了）を
   確認して Escape で閉じる。トレイアイコンへホバーしてツールチップ文字列の取得も試みる（取得できなければ SKIP）。`WM_COMMAND 1001` で あ→DIRECT→あ、`1002` で同プロセスの設定画面が開き、
   保存先が `--config` の tray-test.toml・学習 OFF を反映し、1.2 秒後も可視、キャンセル後もプロセスとトレイが生存することを確認。
7. `WM_COMMAND 1004` で exit 0、ウィンドウ・トレイアイコン（GetRect 失敗）・プロセスが残らないことを確認。

結果: `results.json` / `report.md` / `diagnostics.txt` / `t10-*.png`（設定画面・保存メッセージ・トレイメニュー等）/
各プロセスの `*.stdout.log`・`*.stderr.log`。終了コードは 0=PASS、1=FAIL あり、2=環境（既存の tsuzuri-win 稼働中など）。

注意:
- テストは既存の `tsuzuri-win` が動いていると単一インスタンス制約のため exit 2 で中止する（終了してから実行）。
- API キーはダミー値のみ使用。リモート URL は `.invalid` ドメインで外部通信はしない。
- パスワード付き Edit（ES_PASSWORD）の内容は他プロセスから `WM_GETTEXT` で読めない（空が返る）ため、
  再読込後の API キーは ES_PASSWORD スタイルと、無編集で保存し直したときの値保持で確認する。
- トレイメニューは実マウスではなく、トレイホストウィンドウへ Shell と同じコールバックメッセージと `WM_COMMAND` を送って駆動する。
- トレイツールチップは OS API で直接取得できない。ホバーして `tooltips_class32` から読む試みを行い、
  取得できなければ T-10-19 は SKIP（文字列自体は `settings_model.rs` の単体試験で検証）。
- 最新の結果は `docs/TESTS.md` 4.1.5（2026-12-28、run 52304713966、commit 99a2371: PASS 18 / FAIL 0 / SKIP 1）。

## T-11 実モデル E2E（`Invoke-RealModelE2E.ps1`）

スタブ/dummy ではなく、実 `llama-server.exe`（llama.cpp）と最終 GGUF `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf` で
Windows 実機の変換を確認する。`windows-acceptance.yml` の `real-model` ジョブ（`-f run_real_model=true` の opt-in、既定 OFF）が実行する。

### 固定バージョン・取得元

| 項目 | 値 |
|---|---|
| llama.cpp | **b13712** / `llama-b13712-bin-win-cpu-x64.zip`（27,791,311 bytes、SHA-256 `6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a`） |
| 取得元 | `https://github.com/ggml-org/llama.cpp/releases/download/b13712/llama-b13712-bin-win-cpu-x64.zip` |
| モデル | Release `v0.2.0` の資産 `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`（98,973,216 bytes、SHA-256 `6cab42967311391b77b2327ebe52179ee5e4d1fd8e98f3e9fdb1f836aa8e6b04`） |
| モデル取得 | GitHub API `GET /repos/Fogrexon/tsuzuri/releases/assets/<id>` + `Accept: application/octet-stream` + `Authorization: Bearer $GITHUB_TOKEN`（ログへ出さない） |

### 実行（ローカル Windows）

```powershell
# 1) llama.cpp を展開し、llama-server.exe のパスを決める
#    （PowerShell 7 を推奨。zip は上記 URL から）
Expand-Archive .\llama-b13712-bin-win-cpu-x64.zip -DestinationPath .\llama-b13712
$llama = (Get-ChildItem .\llama-b13712 -Recurse -Filter llama-server.exe | Select-Object -First 1).FullName

# 2) モデルは認証付きで手動ダウンロードして置く（SHA-256 を確認）
# 3) テスト実行（PowerShell 5.1 + 対話デスクトップ、管理者推奨）
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-RealModelE2E.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe `
    -SidecarBinary $llama `
    -ModelPath .\models\zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf `
    -TsfDllPath .\target\release\tsuzuri_tsf.dll `
    -LlamaTag b13712 -LlamaZipSha256 6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a `
    -OutDir .\results\real-model
```

やること（判定 16 項目）:
1. 前提: `llama-server.exe` と GGUF の存在、GGUF サイズ 98,973,216 bytes・SHA-256 一致。
2. `tsuzuri-win.exe --config <生成 TOML>`（`[engine] model`, `prompt_format="jinen_zenz"`、`[sidecar] enabled=true`,
   `binary_path`/`model_path`/`model_sha256`/空き `port`/`extra_args=["--ctx-size","512","--metrics","--no-webui"]`,
   `startup_timeout_ms=120000`、`[learning] enabled=false`）を `--test-accept-injected --test-trace-log` 付きで起動。
3. 常駐・フック起動、`/health` 200、`engine="LocalLlama"`、子 `llama-server.exe` のコマンドライン（モデルパス・`--port`・
   `--metrics`）、`/v1/models`（`n_vocab=6000` 等）を確認。
4. 検証エディタで `nihongo` + Enter → **日本語**、`ashita` + Enter → **明日**（FixedDummy の辞書に無い語）。
   `/metrics` の `llamacpp:prompt_tokens_total` / `llamacpp:n_decode_total` の増加で実モデル応答を確認。
5. `ashita` + Enter を 5 回反復し全成功を確認、Enter→確定の参考速度 p50 / p95 を記録。
6. トレイの終了コマンド（`WM_COMMAND 1004`）で exit 0、子 llama-server 消滅、`/health` 接続不可を確認。
7. `-TsfDllPath` 指定時は、別途 `llama-server.exe` を単独起動し、`TSUZURI_ENDPOINT=http://127.0.0.1:<port>`・
   `TSUZURI_MODEL=zenz-v3.2-small-tsuzuri-typo`・`TSUZURI_PROMPT_FORMAT=jinen_zenz` でメモ帳（TSF TIP）を起動し、
   `nihongo`→日本語、`ashita`→明日、`/metrics` 増加、llama-server の推論ログを確認（終了時に言語リスト復元・`regsvr32 /u`）。

結果: `results.json` / `report.md` / `diagnostics.txt` / `t11-config.toml` / `t11-converted.png` / `t11-tsf-converted.png` /
`t11-v1-models.json` / `t11-metrics-*.txt` / `t11-latency.csv` / `t11-tsf-metrics-*.txt` / `tsuzuri-stdout.log` /
`tsuzuri-stderr.log` / `tsuzuri-trace.jsonl` / `tsf-llama.stderr.log`。終了コード 0=PASS、1=FAIL あり、2=環境。

注意:
- 既存の `tsuzuri-win` / `llama-server` が動いていると単一インスタンス・プロセス確認のため exit 2 で中止する。
- サイドカーの llama-server は実装で `Stdio::null` 起動のため、サイドカーのログは取れない（`/metrics` と
  `/v1/models`、子プロセス、`engine="LocalLlama"`、`ashita`→`明日` が証跡）。TSF 用の単独 llama-server はログを保存する。
- CPU ランナーの速度は参考値。秘密鍵/API キーは使わない（`GITHUB_TOKEN` は標準のもののみ、ログへ出さない）。
- 最新の結果は `docs/TESTS.md` 4.1.6（2026-12-25、run 51830627143、commit 23bc770: PASS 16 / FAIL 0 / SKIP 0、p50 143.0 ms / p95 157.5 ms）。

## T-13 JIS キーボード配列の記号入力（`Invoke-TsuzuriAcceptance.ps1` / `Invoke-TsfE2E.ps1`）

US 配列の既存テストはそのまま、JIS 106/109 配列での記号入力を追加した。

- ランナーの `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\00000411` は既定で
  **KBDJPN.DLL**（US 配列と同じ VK マップ）を指す。JIS 配列を試験するため、テストは
  `Layout File` を **KBD106.DLL** に切り替えてから `LoadKeyboardLayout('00000411')` / ja-JP プロファイルを設定し、
  終了時に元（KBDJPN.DLL）へ戻す。
- T-13（低レベルフック・`Invoke-TsuzuriAcceptance.ps1`）: US の `@` `_` ベースライン → JIS で
  `_ @ [ ] : ; - ^ \` のキーを送り Shift+Enter で **`_@「」:;ー^\`** を確認 → JIS でも `nihongo`→日本語 → 元の配列へ復帰。
- TSF-19（メモ帳・`Invoke-TsfE2E.ps1`）: ja-JP プロファイルで同じ JIS 記号列を送り **`_@「」:;ー^\`** を確認。
- 結果: T-13 4/4 PASS、TSF-19 PASS（run 51923984068、commit 4be3aaf）。`KBD106.DLL` が無い環境では SKIP。

## T-11 インストーラ経路 E2E（`Invoke-InstallerRealModelE2E.ps1`）

同梱インストーラ（`Tsuzuri-Setup-0.3.0.exe`）を `/S` で入れ、`--config` なし・`TSUZURI_*` なしで
同梱 `llama-server.exe` + 最終 GGUF が動くことを確認する（`real-model` ジョブ内で実行）。

```powershell
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-InstallerRealModelE2E.ps1 `
    -SetupPath .\Tsuzuri-Setup-0.3.0.exe -OutDir .\results\real-model-installer
```

確認項目（25）: インストーラ SHA-256、`/S` exit 0、同梱物一式・GGUF/llama-server の SHA-256、
Program Files 配下・HKLM 登録・Users 書込み不可、TSF DLL 登録、生成 `tsuzuri.toml` の全項目、
`--config` なし起動で `LocalLlama`・`/health` 200・子 `llama-server.exe`（同梱モデル、`-t 4`）・`/v1/models`、
`nihongo`→日本語、`ashita`→明日、`/metrics` 増加、反復 p50/p95、30 字サーバ応答 p50/p95（参考値）、
TSF 経由の同変換と学習辞書、トレイ終了で exit 0・子終了・ポート閉鎖、アップグレードで設定/学習辞書保持、
アンインストールで同梱物・TSF 登録・HKLM 削除と `%APPDATA%` 保持、T-18 連続文の非復唱（フック・TSF）。

T-18（連続文の非復唱）: 実モデルで同一入力欄・フォーカス移動なしに
文A `kyouhaiitenkidesune`（今日はいい天気ですね）→ 文B `ashitahaamegafuruyoteidesu`（明日は雨が降る予定です）
を連続確定し、全体テキストで A が 1 回だけ（復唱なし）・B 部分が 4 文字以上・`/metrics` が A/B で増加することを
確認する（T-18-01 フック、T-18-02 TSF）。合否は「A が復唱されないこと」で、実測テキストを記録する。

最新結果: `docs/TESTS.md` 4.1.6 / 4.1.9（run 52138398065、commit ea897e8: **25/25 PASS**、T-18-01/02 PASS）。
アンインストール後に残る `tsuzuri_tsf.dll` / `vcruntime140.dll` は `Delete /REBOOTOK` の再起動時削除予約として許容する。

## T-12 自動アップデート E2E（`Invoke-UpdaterE2E.ps1` / `updater_e2e_sign.py`）

`windows-acceptance.yml` の `update` ジョブ（必須ゲート、`run_*` 入力ではスキップされない）が実行する。
旧版（0.3.0）と新版（0.3.1）のインストーラをテスト用にビルドし、テスト用 Ed25519 鍵で署名した
`latest.json` / `latest.json.sig` をローカル HTTP サーバで配信する（`public_key_override` はテスト専用）。

```powershell
python -m pip install cryptography
python .\tools\win\acceptance\updater_e2e_sign.py keygen --private-key .\key.pem --public-key-out .\pub.b64
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-UpdaterE2E.ps1 `
    -OldSetupPath .\dist-old\Tsuzuri-Setup-0.3.0.exe -NewSetupPath .\dist-new\Tsuzuri-Setup-0.3.1.exe `
    -BrokenSetupPath .\dist-broken\Tsuzuri-Setup-0.3.2.exe `
    -OldVersion 0.3.0 -NewVersion 0.3.1 -BrokenVersion 0.3.2 `
    -NewExeSha256 <sha> -NewTsfSha256 <sha> -KeyPemPath .\key.pem -OutDir .\results\updater
```

確認項目（T-12-01〜11）: 前提、署名マニフェストの配信、旧版インストール、既定（auto_check=true /
auto_apply=false）で検出するが自動適用しない、トレイ `WM_COMMAND 1006` で手動適用（署名・SHA-256 検証、
ヘルパー経由 `/S`、新版起動）、設定・学習辞書の保持、更新後の TSF 実モデル変換（nihongo→日本語、ashita→明日）、
ロールバック drill（壊した版 exit 1 → 旧版へ復元・ロールバックダイアログ・設定保持）、
auto_apply=true の自動適用、後片付け。結果は `docs/TESTS.md` 4.1.7。

注意: テスト用 Ed25519 鍵は毎回生成し、本番の署名鍵（`TSUZURI_UPDATE_SIGNING_KEY`）は使いません。

## T-19 英単語候補・F10 即時英字確定 E2E（`Invoke-TsuzuriAcceptance.ps1` T-19 / `Invoke-TsfE2E.ps1` TSF-21〜25）

`input.english_candidates`（既定 ON）と F10 即時英字確定を、フック（T-19-01〜07）と TSF（TSF-21〜25）で確認する。

- フック: `google` + Space → 候補 `[1:google] 2:Google 3:...`（日本語候補も残る）、Enter → `google`、Tab → `Google`、
  `google`+Enter → `google`、`google`+`nihongo`+Enter → `google日本語`、`fogrex`/`nihongo`/変換中 `nihongo` + F10 → 生 ASCII。
  未入力 F10 は WinForms エディタがメニューループに入るためフック側では送らない（TSF-25 で確認）。
- TSF: `google` + Space の候補ポップアップ（`1:google 2:Google ...`）、Down → `Google`、`python`+`tenki` → `python天気`、
  F10 即時確定、未入力 F10 素通し。
- `nihongo` は日本語候補 3 つに加えて `4:nihongo`（英字）が追加されるため、T-03 は 4 候補で判定する。
- 結果: `docs/TESTS.md` 4.1.10（2026-12-29、run 52426923943、commit ef973c0）。

## T-14〜T-17 IME 競合・Backspace・フォーカス・二重入力 E2E（`Invoke-ImeInteractionE2E.ps1`）

`windows-acceptance.yml` の `ime-interaction` ジョブ（`run_ime_interaction=true` の opt-in）が実行する。

```powershell
powershell.exe -STA -NoProfile -File .\tools\win\acceptance\Invoke-ImeInteractionE2E.ps1 `
    -ExePath .\target\release\tsuzuri-win.exe -TsfDllPath .\target\release\tsuzuri_tsf.dll `
    -OutDir .\results\ime-interaction
```

確認項目（26 チェック）: フック+MS-IME（あモード）/ フック+Tsuzuri TSF TIP / TSF のみ / MS-IME のみ / MS-IME A モードでフックが処理（T-14-05）（T-14）、
変換中・確定後の Backspace をフックと TSF で（T-15）、フォーカス移動・マウスクリック・構成中の Left/Delete/Ctrl+A で
前の未確定文が次へ混入しないこと（T-16）、外部削除（Ctrl+A+Delete）や前のフォームの確定文が次の欄で
反復しないこと（T-17）。結果は `docs/TESTS.md` 4.1.8。

注意（テスト環境）:
- ランナーの MS-IME は英数モードで起動するため、T-14 の MS-IME ケースは編集コントロールへ `VK_CONVERT`
  （変換キー）を送ってひらがなモードに切り替える（`ImmGetContext` は TSF 専用コントロールで NULL）。
- 「フック」ケースはこの PowerShell スレッドを en-US 配列（`00000409`）に一時切替する。ja-JP のままだと
  Tsuzuri TSF TIP がキーを処理してしまう。
- TSF ケースは子プロセスのメモ帳が TIP を継承するよう、フック段より先に実行する。
- T-16 の B は固定辞書に無い「あした」ではなく `nihongo`+Enter→日本語 で確認する。TSF では A に未確定の
  ひらがなが残る（B への混入が無いことを合否とする）。
- T-14-01 の IMM タイムアウト競合は実装 `d1d9648` で修正済み（タイムアウト 60ms/40ms + 同一フォーカスの直近 IMM 状態
  フォールバック）。2026-12-29 の run 52430778682（commit 52ef3ff）で **26/26 PASS**。T-14-05（A モード）も PASS。
  MS-IME の確定テキストは TSF 経由で遅れて反映されることがあるため、T-14-01 は出るまで最大 3 秒待つ。
- マウスクリックは `SetCursorPos` + `mouse_event` の実マウス入力。TSF は 2 つのメモ帳を横並びにして B をクリックする。
- WinForms テストエディタは Ctrl+A の SelectAll を標準で処理しないため、KeyDown で SelectAll を実装している
  （フックが Ctrl+A を素通しした時だけ発火）。
- TSF の構成中テキストは WM_GETTEXT では空に見える（ITfComposition は文書テキストとして取得できない）。
  合否は最終テキストが `日本語` のみであることで判定する。
