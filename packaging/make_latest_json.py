#!/usr/bin/env python3
"""Write the Tauri updater manifest (latest.json) for a GitHub Release.

The manifest points at the signed AppImage asset published in the same
release. The signature is the contents of the `.sig` file produced by
`tauri signer sign` (minisign, SHA-256 + Ed25519).
"""
from __future__ import annotations

import argparse
import json
from datetime import datetime, timezone
from pathlib import Path

PLATFORM = "linux-x86_64"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--repo", default="Atom-66/LX-Hub-Next")
    parser.add_argument("--notes", default="")
    parser.add_argument("--published-at", default="")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()

    image_name = f"LX-Hub-Next_{args.version}_amd64.AppImage"
    image = args.assets_dir / image_name
    if not image.is_file() or image.stat().st_size == 0:
        raise SystemExit(f"missing or empty AppImage asset: {image}")
    sig_path = args.assets_dir / f"{image_name}.sig"
    if not sig_path.is_file():
        raise SystemExit(f"missing updater signature: {sig_path}")
    signature = sig_path.read_text(encoding="utf-8").strip()
    if not signature:
        raise SystemExit(f"empty updater signature: {sig_path}")

    published_at = args.published_at or datetime.now(timezone.utc).strftime(
        "%Y-%m-%dT%H:%M:%SZ"
    )
    url = (
        f"https://github.com/{args.repo}/releases/download/"
        f"{args.tag}/{image_name}"
    )
    manifest = {
        "version": args.version,
        "notes": args.notes or f"LX-Hub-Next {args.version}",
        "pub_date": published_at,
        "platforms": {
            PLATFORM: {
                "signature": signature,
                "url": url,
            }
        },
    }
    args.output.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {args.output} for {PLATFORM} -> {url}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
