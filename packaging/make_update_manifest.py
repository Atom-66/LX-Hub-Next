#!/usr/bin/env python3
"""Build the update-manifest.json published with each LX-Hub-Next GitHub Release.

The manifest is consumed by the in-app updater (artifact selection + SHA-256
verification) and by the Atom-66 release monitor.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def detect_arch(name: str) -> str:
    lower = name.lower()
    if any(token in lower for token in ("arm64", "aarch64")):
        return "aarch64"
    return "x86_64"


def detect_variant(name: str) -> str | None:
    lower = name.lower()
    if lower.endswith(".pkg.tar.zst"):
        return "linux_arch"
    if lower.endswith(".appimage"):
        return "linux_appimage"
    if lower.endswith(".deb"):
        return "linux_deb"
    if lower.endswith(".rpm"):
        return "linux_rpm"
    if lower.endswith("-src.tar.gz") or lower.endswith(".tar.gz"):
        return "source"
    return None


def read_signature(path: Path) -> str | None:
    sig_path = path.with_name(path.name + ".sig")
    if not sig_path.is_file():
        return None
    sig = sig_path.read_text(encoding="utf-8").strip()
    return sig or None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--notes", default="")
    parser.add_argument("--published-at", default="")
    args = parser.parse_args()

    published_at = args.published_at or (
        datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    )
    artifacts = []
    for path in sorted(args.assets_dir.iterdir()):
        if not path.is_file():
            continue
        variant = detect_variant(path.name)
        if variant is None:
            continue
        if variant != "source" and args.version not in path.name:
            raise SystemExit(f"asset {path.name} does not contain version {args.version}")
        artifact = {
            "filename": path.name,
            "os": "linux",
            "arch": detect_arch(path.name),
            "variant": variant,
            "sha256": sha256(path),
            "size": path.stat().st_size,
        }
        signature = read_signature(path)
        if signature:
            artifact["signature"] = signature
        artifacts.append(artifact)
    required = {"linux_appimage", "linux_deb", "linux_rpm", "source"}
    found = {a["variant"] for a in artifacts}
    missing = required - found
    if missing:
        raise SystemExit(f"missing release artifacts for variants: {sorted(missing)}")
    manifest = {
        "version": args.version,
        "tag": args.tag,
        "published_at": published_at,
        "notes": args.notes,
        "artifacts": artifacts,
    }
    args.output.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {args.output} with {len(artifacts)} artifacts")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
