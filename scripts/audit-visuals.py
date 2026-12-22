#!/usr/bin/env python3
"""Audits device visual asset packs and prints coverage counts + a table.

Reads every descriptor under devices/ (mice, keyboards, audio) and verifies
the same invariants as `cargo test -p lxhub-devices`:
  * every device declares [visual] with a valid status,
  * needs_asset devices carry a reason and no invented assets,
  * photo devices bundle a local photo whose real pixel size matches the
    descriptor and cite an allowlisted license,
  * zone masks match rgb_zones one-to-one and exist on disk,
  * mouse hotspots cover every physical button and stay inside the photo.

Run from the repository root:  python3 scripts/audit-visuals.py [--json]
"""
from __future__ import annotations

import json
import struct
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PUBLIC = ROOT / "crates" / "lxhub-gui" / "frontend" / "public"
ALLOWED_LICENSES = {
    "CC0-1.0",
    "PUBLIC-DOMAIN",
    "CC-BY-2.0",
    "CC-BY-2.5",
    "CC-BY-3.0",
    "CC-BY-4.0",
    "CC-BY-SA-2.0",
    "CC-BY-SA-2.5",
    "CC-BY-SA-3.0",
    "CC-BY-SA-4.0",
}


def image_dimensions(path: Path) -> tuple[int, int]:
    data = path.read_bytes()
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", data[16:24])
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        chunk = data[12:16]
        if chunk == b"VP8X":
            w = int.from_bytes(data[24:27], "little") + 1
            h = int.from_bytes(data[27:30], "little") + 1
            return w, h
        if chunk == b"VP8 ":
            return (
                struct.unpack("<H", data[26:28])[0] & 0x3FFF,
                struct.unpack("<H", data[28:30])[0] & 0x3FFF,
            )
        if chunk == b"VP8L":
            bits = struct.unpack("<I", data[21:25])[0]
            return (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1
    raise ValueError(f"unsupported image format: {path}")


def mask_valid(path: Path) -> bool:
    raw = path.read_text(errors="replace")
    return (
        raw.lstrip().startswith("<svg")
        and 'viewBox="0 0 100 100"' in raw
        and ('fill="#fff"' in raw or 'fill="white"' in raw)
        and not any(tok in raw for tok in ("<script", "<image", "href", "http://", "https://", "url("))
    )


def point_in_polygon(x: float, y: float, poly: list[list[float]]) -> bool:
    inside = False
    j = len(poly) - 1
    for i in range(len(poly)):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            inside = not inside
        j = i
    return inside


def audit() -> dict:
    rows = []
    errors: list[str] = []
    referenced: set[str] = set()
    for path in sorted((ROOT / "devices").rglob("*.toml")):
        d = tomllib.loads(path.read_text())
        rel = path.relative_to(ROOT).as_posix()
        device_id = d.get("id", "?")
        category = d.get("category", "mouse")
        rgb_zones = int(d.get("rgb_zones", 0))
        visual = d.get("visual")
        if not isinstance(visual, dict):
            errors.append(f"{rel}: missing [visual]")
            continue
        status = visual.get("status")
        credit = visual.get("credit")
        row = {
            "id": device_id,
            "category": category,
            "file": rel,
            "status": status,
            "rgb_zones": rgb_zones,
            "photo": None,
            "photo_license": None,
            "photo_author": None,
            "photo_source": None,
            "photo_view": visual.get("view"),
            "zones_declared": len(visual.get("zones", [])),
            "zones_verified": bool(visual.get("zones_source")) and status in ("partial", "verified"),
            "buttons_verified": bool(visual.get("buttons_source")) and status in ("partial", "verified"),
            "reason": visual.get("reason"),
        }
        if status == "needs_asset":
            if visual.get("photo_url") or visual.get("zones") or visual.get("spots") or credit:
                errors.append(f"{rel}: needs_asset must not declare media")
            if not (visual.get("reason") or "").strip():
                errors.append(f"{rel}: needs_asset missing reason")
        elif status in ("partial", "verified"):
            photo_url = visual.get("photo_url", "")
            prefix = f"/devices/{device_id}/"
            if not photo_url.startswith(prefix) or "://" in photo_url:
                errors.append(f"{rel}: photo must be bundled under {prefix}")
            else:
                photo = PUBLIC / photo_url.lstrip("/")
                if not photo.is_file():
                    errors.append(f"{rel}: missing photo {photo}")
                else:
                    try:
                        w, h = image_dimensions(photo)
                        if (w, h) != (visual.get("photo_width"), visual.get("photo_height")):
                            errors.append(
                                f"{rel}: declared {visual.get('photo_width')}x{visual.get('photo_height')} != actual {w}x{h}"
                            )
                    except Exception as exc:  # noqa: BLE001
                        errors.append(f"{rel}: {exc}")
                referenced.add(photo_url)
            if not credit:
                errors.append(f"{rel}: missing [visual.credit]")
            else:
                if credit.get("license") not in ALLOWED_LICENSES:
                    errors.append(f"{rel}: license {credit.get('license')} not allowed")
                if not str(credit.get("source_url", "")).startswith("https://"):
                    errors.append(f"{rel}: credit.source_url must be https")
                row.update(
                    photo_license=credit.get("license"),
                    photo_author=credit.get("author"),
                    photo_source=credit.get("source_url"),
                )
            row["photo"] = visual.get("photo_url")
            zones = visual.get("zones", [])
            if len(zones) != rgb_zones:
                errors.append(f"{rel}: {len(zones)} masks != rgb_zones {rgb_zones}")
            for zone in zones:
                mask_url = zone.get("mask", "")
                mask = PUBLIC / mask_url.lstrip("/")
                referenced.add(mask_url)
                if not mask.is_file():
                    errors.append(f"{rel}: missing mask {mask_url}")
                elif not mask_valid(mask):
                    errors.append(f"{rel}: invalid mask {mask_url}")
            spots = visual.get("spots", [])
            if category == "mouse" and int(d.get("button_count", 0)) > 0:
                if len(spots) != int(d["button_count"]):
                    errors.append(f"{rel}: {len(spots)} spots != button_count {d['button_count']}")
                for spot in spots:
                    if spot.get("polygon") and not point_in_polygon(spot["x"], spot["y"], spot["polygon"]):
                        errors.append(f"{rel}: spot {spot.get('button')} anchor outside polygon")
            if status == "verified" and not (visual.get("zones_source") and visual.get("buttons_source")):
                errors.append(f"{rel}: verified visual must cite zone and button sources")
        else:
            errors.append(f"{rel}: unknown visual status {status!r}")
        rows.append(row)
    # Orphan asset files
    devices_dir = PUBLIC / "devices"
    if devices_dir.is_dir():
        for f in devices_dir.rglob("*"):
            if f.is_file():
                url = "/" + f.relative_to(PUBLIC).as_posix()
                if url not in referenced:
                    errors.append(f"unreferenced visual asset: {url}")
    legacy = PUBLIC / "mice"
    if legacy.is_dir() and any(legacy.iterdir()):
        errors.append("legacy public/mice schematic assets still present")
    stats = {
        "devices": len(rows),
        "mice": sum(1 for r in rows if r["category"] == "mouse"),
        "keyboards": sum(1 for r in rows if r["category"] == "keyboard"),
        "audio": sum(1 for r in rows if r["category"] not in ("mouse", "keyboard")),
        "with_photo": sum(1 for r in rows if r["photo"]),
        "verified": sum(1 for r in rows if r["status"] == "verified"),
        "partial": sum(1 for r in rows if r["status"] == "partial"),
        "needs_asset": sum(1 for r in rows if r["status"] == "needs_asset"),
        "rgb_devices": sum(1 for r in rows if r["rgb_zones"] > 0),
        "rgb_zones_total": sum(r["rgb_zones"] for r in rows),
        "rgb_zones_with_masks": sum(r["zones_declared"] for r in rows if r["photo"]),
        "rows": rows,
        "errors": errors,
    }
    return stats


def main() -> int:
    stats = audit()
    if "--json" in sys.argv:
        print(json.dumps(stats, indent=2))
    else:
        print(
            f"devices={stats['devices']} (mice={stats['mice']}, keyboards={stats['keyboards']}, audio={stats['audio']}) "
            f"with_photo={stats['with_photo']} verified={stats['verified']} partial={stats['partial']} "
            f"needs_asset={stats['needs_asset']} rgb_devices={stats['rgb_devices']} "
            f"rgb_zones={stats['rgb_zones_with_masks']}/{stats['rgb_zones_total']} masked"
        )
        for r in stats["rows"]:
            print(
                f"| `{r['id']}` | {r['category']} | {r['status']} | {r['rgb_zones']} | "
                f"{r['photo_license'] or '—'} | {r['photo_view'] or '—'} | {(r['reason'] or '—')} |"
            )
        if stats["errors"]:
            print("\nERRORS:")
            for err in stats["errors"]:
                print(" -", err)
            return 1
    return 1 if stats["errors"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
