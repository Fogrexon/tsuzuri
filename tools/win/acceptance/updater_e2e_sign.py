#!/usr/bin/env python3
"""Test-only Ed25519 key + signed update manifest helper for T-12 updater E2E.

This generates a throwaway test key and signs a latest.json + latest.json.sig
for a local HTTP server (public_key_override in the test tsuzuri.toml). It is
never used for production releases.

Usage:
  updater_e2e_sign.py keygen --private-key key.pem --public-key-out pub.b64
  updater_e2e_sign.py manifest --key key.pem --version 0.3.1 \
      --url http://127.0.0.1:18081/Tsuzuri-Setup-0.3.1.exe \
      --installer Tsuzuri-Setup-0.3.1.exe --out-dir <serve-dir> --notes "..."
"""
import argparse
import base64
import datetime
import hashlib
import json
import os
import sys

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def cmd_keygen(args):
    key = Ed25519PrivateKey.generate()
    pem = key.private_bytes(
        serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    )
    with open(args.private_key, "wb") as f:
        f.write(pem)
    raw = key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    b64 = base64.b64encode(raw).decode("ascii")
    with open(args.public_key_out, "w", encoding="ascii") as f:
        f.write(b64 + "\n")
    print("generated test Ed25519 key; public key written")


def cmd_manifest(args):
    from cryptography.hazmat.primitives.serialization import load_pem_private_key

    with open(args.key, "rb") as f:
        key = load_pem_private_key(f.read(), password=None)
    installer = args.installer
    if not os.path.isfile(installer):
        raise SystemExit("installer not found: " + installer)
    with open(installer, "rb") as f:
        installer_bytes = f.read()
    installer_sig = base64.b64encode(key.sign(installer_bytes)).decode("ascii")
    notes = args.notes
    if len(notes) > 6000:
        notes = notes[:5997] + "..."
    manifest = {
        "version": args.version,
        "notes": notes,
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        ),
        "windows-x86_64": {
            "url": args.url,
            "sha256": sha256_file(installer),
            "size": os.path.getsize(installer),
            "signature": installer_sig,
        },
    }
    payload = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    os.makedirs(args.out_dir, exist_ok=True)
    manifest_path = os.path.join(args.out_dir, "latest.json")
    with open(manifest_path, "wb") as f:
        f.write(payload)
    sig = base64.b64encode(key.sign(payload)).decode("ascii")
    with open(os.path.join(args.out_dir, "latest.json.sig"), "w", encoding="ascii") as f:
        f.write(sig + "\n")
    print(
        "wrote "
        + manifest_path
        + " version="
        + args.version
        + " installer_sha256="
        + manifest["windows-x86_64"]["sha256"]
    )


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    kg = sub.add_parser("keygen")
    kg.add_argument("--private-key", required=True)
    kg.add_argument("--public-key-out", required=True)
    kg.set_defaults(func=cmd_keygen)
    mk = sub.add_parser("manifest")
    mk.add_argument("--key", required=True)
    mk.add_argument("--version", required=True)
    mk.add_argument("--url", required=True)
    mk.add_argument("--installer", required=True)
    mk.add_argument("--out-dir", required=True)
    mk.add_argument("--notes", default="T-12 updater E2E test release")
    mk.set_defaults(func=cmd_manifest)
    args = ap.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
