#!/bin/sh
# Reload udev rules after installing/upgrading LX-Hub-Next so hidraw access
# (and optional macro event*/uinput access) applies without re-login or manual
# group changes.
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules >/dev/null 2>&1 || true
  udevadm trigger --subsystem-match=hidraw >/dev/null 2>&1 || true
  udevadm trigger --subsystem-match=input >/dev/null 2>&1 || true
  udevadm trigger --subsystem-match=misc --sysname-match=uinput >/dev/null 2>&1 || true
fi
exit 0
