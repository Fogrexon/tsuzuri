# 自動更新マニフェスト（リリース側）

Tsuzuri の自動更新は、公開 GitHub Release の `latest.json` をマニフェストとして使います。
このディレクトリにはリリース側の生成・検証スクリプトと公開鍵があります。

## マニフェスト形式（v1）

```json
{
  "version": "0.3.0",
  "notes": "リリースノート（Markdown、最大 6000 文字）",
  "pub_date": "2026-12-26T08:00:00Z",
  "windows-x86_64": {
    "url": "https://github.com/Fogrexon/tsuzuri/releases/download/v0.3.0/Tsuzuri-Setup-0.3.0.exe",
    "sha256": "<Tsuzuri-Setup-0.3.0.exe の SHA-256（小文字 hex）>",
    "size": 108119594,
    "signature": "<Tsuzuri-Setup-0.3.0.exe のバイト列に対する Ed25519 署名（標準 base64）>"
  }
}
```

- 固定 URL: `https://github.com/Fogrexon/tsuzuri/releases/latest/download/latest.json`
- 署名: **Ed25519**（OpenSSL の `pkeyutl -sign -rawin` で生成した 64 バイト署名を標準 base64）。
  - `windows-x86_64.signature`: インストーラ `Tsuzuri-Setup-<version>.exe` のファイルバイト列に対する署名。
  - `latest.json.sig`: `latest.json` のファイルバイト列（末尾の改行を含む）に対する署名（base64 1 行）。
    アプリは `latest.json` を取得したら、まず `latest.json.sig` を公開鍵で検証し、その後に
    中身（version / url / sha256 / size / signature）を読むことを推奨。
- アプリ側の検証手順（推奨）:
  1. `latest.json` と `latest.json.sig` を取得（同じ Release の資産）。
  2. `latest.json.sig` を埋め込み公開鍵で検証。
  3. semver 比較で新しい版なら `windows-x86_64.url` をダウンロード。
  4. `size` と `sha256` を照合し、`signature` を公開鍵で検証。
  5. 検証できたインストーラだけを実行する。

## 公開鍵

- リポジトリ内: `packaging/updater/ed25519-public-key.pem`（SPKI PEM）と
  `packaging/updater/ed25519-public-key.txt`（生 32 バイトの base64 1 行）。
- 生 32 バイト公開鍵（base64）: `kNkSLJQUf/n70yj7cNzMYWSJdo8NOb5wOurmVC7sYaY=`
- アプリにはこの生 32 バイト公開鍵（または PEM）を埋め込む。秘密鍵は GitHub Actions の
  リポジトリ secret **`TSUZURI_UPDATE_SIGNING_KEY`** にのみ保存し、リポジトリには置かない。

## 生成・検証（CI）

`python3 packaging/updater/make_latest_json.py write|verify ...`（OpenSSL が必要）。

- `write`: `--dist dist --version 0.3.0 --repo Fogrexon/tsuzuri --installer Tsuzuri-Setup-0.3.0.exe
  --signing-key <pem> --notes-file <md>` → `dist/latest.json` と `dist/latest.json.sig` を生成。
- `verify`: `--dist dist --version 0.3.0 --repo Fogrexon/tsuzuri --installer Tsuzuri-Setup-0.3.0.exe
  --public-key packaging/updater/ed25519-public-key.pem` → 署名・sha256・size・URL を照合。

タグ `v*` の CI（`.github/workflows/ci.yml` の `release` ジョブ）が、署名付き `latest.json` と
`latest.json.sig` を生成・検証して Release に添付する。既存 Release に後からマニフェストだけ
添付ける場合は `.github/workflows/release-manifest.yml`（workflow_dispatch、tag を入力）を使う。

秘密鍵は CI では環境変数 `TSUZURI_UPDATE_SIGNING_KEY`（secret）から一時ファイルに書き出し、
`trap` で削除する。ログには出さない。
