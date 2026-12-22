#!/usr/bin/env python3
"""Normalize an LX-Hub-Next AppImage desktop entry.

Tauri names the generated .desktop file after productName (LX-Hub-Next.desktop)
even though the GTK/Wayland application id and X11 WM_CLASS are `lxhub-gui`.
KDE then fails to bind the window to its launcher entry (wrong/generic icon).
This script repacks the AppImage squashfs with the canonical
`lxhub-gui.desktop` at both the AppImage root and /usr/share/applications while
keeping the original runtime bytes intact. Requires unsquashfs and mksquashfs.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

DESKTOP_NAME = "lxhub-gui.desktop"
ICON_NAME = "lxhub-gui.png"
LEGACY_DESKTOPS = {
    "LX-Hub.desktop",
    "LX-Hub-Next.desktop",
    "pl.atomicmc.lxhub.desktop",
    "lxhub-gui.desktop",
}


def run(*args: str) -> None:
    subprocess.run(args, check=True)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("appimage")
    parser.add_argument("desktop", help="canonical lxhub-gui.desktop file")
    args = parser.parse_args()

    appimage = Path(args.appimage).resolve()
    desktop = Path(args.desktop).resolve()
    if not appimage.is_file() or not os.access(appimage, os.X_OK):
        raise SystemExit(f"AppImage is missing or not executable: {appimage}")
    if not desktop.is_file():
        raise SystemExit(f"desktop file is missing: {desktop}")
    for tool in ("unsquashfs", "mksquashfs"):
        if shutil.which(tool) is None:
            raise SystemExit(f"required tool not found: {tool}")

    offset = int(
        subprocess.check_output(
            [str(appimage), "--appimage-offset"], text=True, stderr=subprocess.DEVNULL
        ).strip()
    )
    original = appimage.read_bytes()
    if offset <= 0 or offset >= len(original):
        raise SystemExit(f"unexpected AppImage offset {offset}")

    with tempfile.TemporaryDirectory(prefix="lxhub-appimage-") as tmp:
        tmp_path = Path(tmp)
        runtime = tmp_path / "runtime"
        runtime.write_bytes(original[:offset])
        tail = tmp_path / "app.squashfs"
        tail.write_bytes(original[offset:])

        root = tmp_path / "squashfs-root"
        run("unsquashfs", "-q", "-d", str(root), str(tail))

        # Remove the generated productName entry and any stale legacy entries.
        for desktop_path in list(root.glob("*.desktop")) + list(
            (root / "usr/share/applications").glob("*.desktop")
            if (root / "usr/share/applications").is_dir()
            else []
        ):
            if desktop_path.name in LEGACY_DESKTOPS:
                desktop_path.unlink()

        canonical = desktop.read_bytes()
        for target in (
            root / DESKTOP_NAME,
            root / "usr/share/applications" / DESKTOP_NAME,
        ):
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(canonical)

        for root_icon in root.glob("*.png"):
            root_icon.unlink()
        bucket = root / "usr/share/icons/hicolor/512x512/apps" / ICON_NAME
        fallback_icon = next(
            (
                p
                for p in (
                    bucket,
                    root / "usr/share/icons/hicolor/256x256/apps" / ICON_NAME,
                    root / "usr/share/icons/hicolor/128x128/apps" / ICON_NAME,
                )
                if p.is_file()
            ),
            None,
        )
        if fallback_icon is not None:
            (root / ICON_NAME).write_bytes(fallback_icon.read_bytes())
        elif not (root / ICON_NAME).is_file():
            raise SystemExit(f"canonical icon missing inside AppImage: {ICON_NAME}")

        new_tail = tmp_path / "new.squashfs"
        run(
            "mksquashfs",
            str(root),
            str(new_tail),
            "-noappend",
            "-quiet",
            "-comp",
            "zstd",
            "-all-root",
        )

        rebuilt = tmp_path / "rebuilt.AppImage"
        with rebuilt.open("wb") as handle:
            handle.write(runtime.read_bytes())
            handle.write(new_tail.read_bytes())
        rebuilt.chmod(0o755)
        os.replace(rebuilt, appimage)

    print(f"normalized {appimage}: {DESKTOP_NAME} + {ICON_NAME}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
