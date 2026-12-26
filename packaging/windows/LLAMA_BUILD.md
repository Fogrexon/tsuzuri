# 同梱 llama.cpp ビルドの選定（W1191）

インストーラに同梱する `llama-server.exe` と DLL の選定理由・取得元・実測値。
測定日: 2026-12-26。測定環境: GitHub Actions `windows-latest`（GPU なし、4 vCPU）、
run `51913535085`（CPU/Vulkan 比較 + T-11 アプリ E2E）と run `51914127968`（`-t 4` 比較）。

## 取得元・バージョン

llama.cpp 公式リリース **b13712**（T-11 が使っているものと同じタグ・同じビルド）を使う。
新しい版に上げる理由が無く、T-11 の実モデル E2E がこのタグで検証済みのため。

| 項目 | 値 |
|---|---|
| タグ | `b13712` |
| CPU x64 zip | `llama-b13712-bin-win-cpu-x64.zip`（27,791,311 bytes） |
| CPU zip SHA-256 | `6581956c33d377e206cb29090cbc36266412b47c2e9a20f710739e7f1ab3957a` |
| Vulkan x64 zip | `llama-b13712-bin-win-vulkan-x64.zip`（31,192,005 bytes） |
| Vulkan zip SHA-256 | `af10159ab94a14ed420f0b47107d6e912bf9385e6729e8991a0d27692c9e865b` |
| 取得元 | `https://github.com/ggml-org/llama.cpp/releases/download/b13712/<zip>` |
| `llama-server.exe` SHA-256 | `f73f616139e260b58e1d66f5621f739fb866d039e986bc04aed04d8eaa54bf42`（両 zip で同一） |
| ライセンス | MIT（`licenses/llama.cpp-MIT.txt`、Copyright (c) 2023-2026 The ggml authors） |

同梱するファイル（CPU ビルドから 22 ファイル、計 51,747,840 bytes）:
`llama-server.exe`, `llama-server-impl.dll`, `llama-common.dll`, `llama.dll`, `mtmd.dll`,
`ggml.dll`, `ggml-base.dll`, `ggml-cpu-*.dll`（14 種: alderlake / cannonlake / cascadelake /
cooperlake / haswell / icelake / ivybridge / piledriver / sandybridge / sapphirerapids /
skylakex / sse42 / x64 / zen4）, `libomp.dll`。
Vulkan ビルドを同梱する場合は `ggml-vulkan.dll`（8,525,824 bytes）が加わり計 60,273,664 bytes。

VC++ ランタイム DLL（`msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`）は
ビルド環境の `System32` から同梱する（llama.cpp の zip には含まれない）。`libomp.dll` は
zip 同梱の `LICENSE-LLVM-OpenMP`（Apache-2.0 with LLVM Exceptions）を
`licenses/LLVM-OpenMP-Apache-2.0-with-LLVM-exceptions.txt` として同梱する。

## 測定方法

`packaging/windows/bench-llama.ps1` で `llama-server.exe` を起動し（`--ctx-size 512 --metrics
--no-webui`）、モデル `zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf`（SHA-256
`6cab4296...8e6b04`）で `/completion` を呼んだ。条件は temperature 0、top_k 1、
n_predict 42、stop `["\n", "\uEE00"]`。N=30 回。

- 30 字プロンプト: `\uEE00` + 30 文字のカタカナ（typo1 評価セット business-004 の
  DP 通過後読み、1 タイポ含む） + `\uEE01`
- clean 29 字プロンプト: 同じ文のタイポなし版
- 変換確認: `\uEE00ニホンゴ\uEE01` → 日本語、`\uEE00アシタ\uEE01` → 明日

## 結果（サーバの `/completion` 応答時間、ms）

| ビルド / 引数 | 30 字 typo p50 | 30 字 typo p95 | clean29 p50 | clean29 p95 | 日本語 | 明日 |
|---|---:|---:|---:|---:|---:|---:|
| CPU（既定スレッド） | 341.0 | 398.3 | 315.2 | 420.3 | 75.1ms PASS | 81.8ms PASS |
| CPU `-t 4` | **281.4** | **383.9** | 255.7 | 408.4 | 56.7ms PASS | 47.8ms PASS |
| Vulkan `-ngl 99` | 339.9 | 387.1 | 310.9 | 399.9 | 90.5ms PASS | 65.5ms PASS |
| Vulkan `-ngl 99 -t 4` | 280.5 | 405.7 | 255.1 | 363.9 | 56.2ms PASS | 47.3ms PASS |

- 4 ケースとも変換（日本語・明日）は成功し、30 字プロンプトの出力は全 30 回同一だった。
- CPU 既定スレッドでは `n_threads = 1` だった（サーバログ）。`-t 4` で p50 が約 60ms 改善。
- **Vulkan ビルドは GPU なしランナーで Vulkan デバイスを使わず、CPU フォールバックで
  CPU ビルドと同等の速度だった**（サーバログに Vulkan デバイス・バックエンドの行が無く、
  `-ngl 99` の有無で差が無い）。
- **30 字の p95 300ms 以内という目標は、GPU なし 4 vCPU の `windows-latest` では未達**
  （最良でも 383.9ms。p50 は 281.4ms で 300ms 以内）。実機 GPU での速度は未計測。

### アプリ E2E（T-11、CPU ビルド、run 51913535085）

`tools/win/acceptance/Invoke-RealModelE2E.ps1` を CPU ビルドで実行: 16 項目中 PASS 12 /
FAIL 0 / SKIP 4（TSF パートは `-TsfDllPath` 未指定のため SKIP）。
- `nihongo` + Enter → 日本語（Enter→確定 476.6ms）
- `ashita` + Enter → 明日（176.1ms）
- `ashita` 5 回反復: 5/5 成功、p50 173.8ms / p95 173.9ms
- サイドカーは tsuzuri-win の子プロセスとして起動し、トレイ終了で子も終了

## 決定

- **同梱するのは CPU ビルド（b13712、`llama-b13712-bin-win-cpu-x64.zip`）**。
  Vulkan は GPU なしランナーでは動かず、GPU 加速の効果を実測で確認できなかったため選ばない
  （サイズも CPU の方が小さい）。
- 初回生成する `tsuzuri.toml` の `extra_args` に **`-t 4`** を入れる
  （`["--ctx-size", "512", "--metrics", "--no-webui", "-t", "4"]`）。CPU 既定の 1 スレッドより
  p50 が約 60ms 速い。4 コア未満のマシンでは過剰スレッド気味になるが実害は小さい。
- 30 字 p95 ≤300ms は GPU なしランナーでは未達。この数値を目標として断言せず、
  README / README-WINDOWS に実測値と未達であることを明記する。GPU 実機での再計測は将来課題。

## 再現

```powershell
# 公式 zip を取得・展開したディレクトリを -ServerExe に渡す
.\packaging\windows\bench-llama.ps1 -ServerExe <llama>\llama-server.exe `
  -ModelPath <zenz-v3.2-small-tsuzuri-typo-Q8_0.gguf> -Label cpu -ServerArgs '-t 4'
```
