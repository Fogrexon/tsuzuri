#!/usr/bin/env python3
"""Generate / verify the Tsuzuri auto-update manifest (latest.json).

Manifest schema (v1):
{
  "version": "0.3.0",
  "notes": "...",
  "pub_date": "2026-12-26T08:00:00Z",
  "windows-x86_64": {
    "url": "https://github.com/Fogrexon/tsuzuri/releases/download/v0.3.0/Tsuzuri-Setup-0.3.0.exe",
    "sha256": "<lowercase hex of the installer>",
    "size": 108119594,
    "signature": "<base64 Ed25519 signature over the installer bytes>"
  }
}

Additionally `latest.json.sig` is written next to `latest.json`: a base64
Ed25519 signature over the exact bytes of latest.json.

Signing uses OpenSSL (`openssl pkeyutl -sign -rawin`) with an Ed25519 PKCS#8
private key. Verification uses the repository's public key
(`packaging/updater/ed25519-public-key.pem` / `ed25519-public-key.txt`).

Usage:
  make_latest_json.py write  --dist dist --version 0.3.0 --repo Fogrexon/tsuzuri \
      --installer Tsuzuri-Setup-0.3.0.exe --signing-key key.pem --notes-file notes.md
  make_latest_json.py verify --dist dist --version 0.3.0 --repo Fogrexon/tsuzuri \
      --installer Tsuzuri-Setup-0.3.0.exe --public-key packaging/updater/ed25519-public-key.pem
"""
import argparse
import base64
import datetime
import hashlib
import json
import os
import subprocess
import sys
import tempfile

MANIFEST_NAME = "latest.json"
SIG_NAME = "latest.json.sig"


def run_openssl(args):
    proc = subprocess.run(["openssl"] + args, capture_output=True)
    if proc.returncode != 0:
        raise SystemExit(
            "openssl failed: " + " ".join(args) + "\n" + proc.stderr.decode("utf-8", "replace")
        )
    return proc.stdout


def sign_file(key_path, data_path):
    sig = run_openssl(["pkeyutl", "-sign", "-rawin", "-inkey", key_path, "-in", data_path])
    if len(sig) != 64:
        raise SystemExit(f"unexpected Ed25519 signature length: {len(sig)}")
    return base64.b64encode(sig).decode("ascii")


def verify_file(pub_path, data_path, sig_b64):
    sig = base64.b64decode(sig_b64, validate=True)
    if len(sig) != 64:
        raise SystemExit(f"unexpected Ed25519 signature length: {len(sig)}")
    with tempfile.NamedTemporaryFile(delete=False) as tf:
        tf.write(sig)
        sig_path = tf.name
    try:
        proc = subprocess.run(
            ["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", pub_path,
             "-rawin", "-in", data_path, "-sigfile", sig_path],
            capture_output=True,
        )
    finally:
        try:
            os.unlink(sig_path)
        except OSError:
            pass
    return proc.returncode == 0


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def installer_url(repo, version, installer_name):
    return f"https://github.com/{repo}/releases/download/v{version}/{installer_name}"


def cmd_write(args):
    installer = os.path.join(args.dist, args.installer)
    if not os.path.isfile(installer):
        raise SystemExit(f"installer not found: {installer}")
    with open(args.notes_file, "r", encoding="utf-8") as f:
        notes = f.read().strip()
    if len(notes) > 6000:
        notes = notes[:5997] + "..."
    manifest = {
        "version": args.version,
        "notes": notes,
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "windows-x86_64": {
            "url": installer_url(args.repo, args.version, args.installer),
            "sha256": sha256_file(installer),
            "size": os.path.getsize(installer),
            "signature": sign_file(args.signing_key, installer),
        },
    }
    manifest_path = os.path.join(args.dist, MANIFEST_NAME)
    payload = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    with open(manifest_path, "wb") as f:
        f.write(payload)
    sig = sign_file(args.signing_key, manifest_path)
    with open(os.path.join(args.dist, SIG_NAME), "w", encoding="ascii") as f:
        f.write(sig + "\n")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    print(f"wrote {manifest_path} and {SIG_NAME}")


def cmd_verify(args):
    dist = args.dist
    manifest_path = os.path.join(dist, MANIFEST_NAME)
    sig_path = os.path.join(dist, SIG_NAME)
    if not os.path.isfile(manifest_path):
        raise SystemExit(f"missing {manifest_path}")
    if not os.path.isfile(sig_path):
        raise SystemExit(f"missing {sig_path}")
    sig_b64 = open(sig_path, "r", encoding="ascii").read().strip()
    if not verify_file(args.public_key, manifest_path, sig_b64):
        raise SystemExit("latest.json signature verification failed")
    print("OK: latest.json signature verified")

    with open(manifest_path, "r", encoding="utf-8") as f:
        manifest = json.load(f)
    if manifest.get("version") != args.version:
        raise SystemExit(f"version mismatch: {manifest.get('version')} != {args.version}")
    for key in ("notes", "pub_date", "windows-x86_64"):
        if key not in manifest:
            raise SystemExit(f"manifest missing key: {key}")
    entry = manifest["windows-x86_64"]
    expected_url = installer_url(args.repo, args.version, args.installer)
    if entry.get("url") != expected_url:
        raise SystemExit(f"url mismatch: {entry.get('url')} != {expected_url}")
    installer = os.path.join(dist, args.installer)
    if not os.path.isfile(installer):
        raise SystemExit(f"installer not found: {installer}")
    actual_sha = sha256_file(installer)
    actual_size = os.path.getsize(installer)
    if entry.get("sha256") != actual_sha:
        raise SystemExit(f"sha256 mismatch: {entry.get('sha256')} != {actual_sha}")
    if entry.get("size") != actual_size:
        raise SystemExit(f"size mismatch: {entry.get('size')} != {actual_size}")
    if not verify_file(args.public_key, installer, entry.get("signature", "")):
        raise SystemExit("installer signature verification failed")
    print(f"OK: installer signature verified ({actual_size} bytes, sha256 {actual_sha})")
    print(f"OK: latest.json matches {args.installer}")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="command", required=True)
    for name in ("write", "verify"):
        p = sub.add_parser(name)
        p.add_argument("--dist", required=True)
        p.add_argument("--version", required=True)
        p.add_argument("--repo", default="Fogrexon/tsuzuri")
        p.add_argument("--installer", required=True)
        if name == "write":
            p.add_argument("--signing-key", required=True)
            p.add_argument("--notes-file", required=True)
        else:
            p.add_argument("--public-key", required=True)
    args = ap.parse_args()
    if args.command == "write":
        cmd_write(args)
    else:
        cmd_verify(args)


if __name__ == "__main__":
    sys.exit(main())
