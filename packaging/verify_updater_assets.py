#!/usr/bin/env python3
"""Verify Release updater artifacts: AppImage.sig and latest.json."""
from __future__ import annotations

import argparse
import json
from pathlib import Path

PLATFORM = "linux-x86_64"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--repo", default="Atom-66/LX-Hub-Next")
    args = parser.parse_args()

    image_name = f"LX-Hub-Next_{args.version}_amd64.AppImage"
    image = args.assets_dir / image_name
    sig_path = args.assets_dir / f"{image_name}.sig"
    latest_path = args.assets_dir / "latest.json"
    for path in (image, sig_path, latest_path):
        if not path.is_file() or path.stat().st_size == 0:
            raise SystemExit(f"missing or empty release asset: {path}")

    signature = sig_path.read_text(encoding="utf-8").strip()
    if not signature:
        raise SystemExit(f"empty signature file: {sig_path}")
    manifest = json.loads(latest_path.read_text(encoding="utf-8"))
    if manifest.get("version") != args.version:
        raise SystemExit(
            f"latest.json version {manifest.get('version')!r} != {args.version!r}"
        )
    if not manifest.get("pub_date"):
        raise SystemExit("latest.json is missing pub_date")
    platforms = manifest.get("platforms")
    if not isinstance(platforms, dict) or PLATFORM not in platforms:
        raise SystemExit(f"latest.json has no {PLATFORM} platform entry")
    platform = platforms[PLATFORM]
    expected_url = (
        f"https://github.com/{args.repo}/releases/download/{args.tag}/{image_name}"
    )
    if platform.get("url") != expected_url:
        raise SystemExit(
            f"latest.json url {platform.get('url')!r} != {expected_url!r}"
        )
    if platform.get("signature") != signature:
        raise SystemExit("latest.json signature does not match AppImage.sig")

    update_manifest_path = args.assets_dir / "update-manifest.json"
    if update_manifest_path.is_file():
        update_manifest = json.loads(update_manifest_path.read_text(encoding="utf-8"))
        app_artifact = next(
            (
                artifact
                for artifact in update_manifest.get("artifacts", [])
                if artifact.get("filename") == image_name
            ),
            None,
        )
        if app_artifact is None:
            raise SystemExit("update-manifest.json lacks the AppImage artifact")
        if app_artifact.get("signature") != signature:
            raise SystemExit("update-manifest.json signature mismatch")

    checksums_path = args.assets_dir / "SHA256SUMS.txt"
    if checksums_path.is_file():
        sums = checksums_path.read_text(encoding="utf-8")
        for name in (f"{image_name}.sig", "latest.json"):
            if name not in sums:
                raise SystemExit(f"SHA256SUMS.txt does not include {name}")

    print(f"verified {sig_path.name} and latest.json for {args.tag}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
