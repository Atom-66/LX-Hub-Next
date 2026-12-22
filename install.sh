#!/usr/bin/env bash
# LX-Hub-Next installer for Linux.
# Builds lxhub + lxhub-gui, installs the desktop entry, icon and udev rules.
#
# Usage:
#   ./install.sh                 # build + install to /usr/local (uses sudo)
#   ./install.sh --no-build      # reuse existing target/release binaries
#   ./install.sh --uninstall     # remove installed files
#   PREFIX=~/.local ./install.sh # install without sudo to a user prefix
#   DESTDIR=/tmp/stage ./install.sh --no-build   # package staging
set -euo pipefail

REPO_URL="https://github.com/Atom-66/LX-Hub-Next.git"
APP_ID="pl.atomicmc.lxhub"
DESKTOP_NAME="lxhub-gui.desktop"
ICON_NAME="lxhub-gui.png"

PREFIX="${PREFIX:-/usr/local}"
DESTDIR="${DESTDIR:-}"
BIN_DIR="$PREFIX/bin"
APPLICATIONS_DIR="${APPLICATIONS_DIR:-$PREFIX/share/applications}"
ICON_DIR="${ICON_DIR:-$PREFIX/share/icons/hicolor}"
UDEV_DIR="${UDEV_DIR:-/etc/udev/rules.d}"

NO_BUILD=0
UNINSTALL=0

for arg in "$@"; do
  case "$arg" in
    --no-build) NO_BUILD=1 ;;
    --uninstall) UNINSTALL=1 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

# Decide whether we need sudo (never for a user prefix or a staged package).
if [[ -n "$DESTDIR" || "$PREFIX" == "$HOME"* ]]; then
  SUDO=""
else
  SUDO="sudo"
fi

# Locate the repository. Supports being piped via `curl ... | bash` as well as
# being run directly from a checkout.
SCRIPT_DIR=""
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi

if [[ -n "$SCRIPT_DIR" && -f "$SCRIPT_DIR/Cargo.toml" ]]; then
  REPO_DIR="$SCRIPT_DIR"
else
  command -v git >/dev/null 2>&1 || { echo "Error: git is required to clone the repository." >&2; exit 1; }
  TEMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TEMP_DIR"' EXIT
  echo "Cloning LX-Hub-Next into $TEMP_DIR ..."
  git clone --depth 1 "$REPO_URL" "$TEMP_DIR/LX-Hub-Next"
  REPO_DIR="$TEMP_DIR/LX-Hub-Next"
fi
cd "$REPO_DIR"

do_uninstall() {
  echo "==> Removing LX-Hub-Next"
  $SUDO rm -f "$DESTDIR$BIN_DIR/lxhub" "$DESTDIR$BIN_DIR/lxhub-gui"
  $SUDO rm -f "$DESTDIR$APPLICATIONS_DIR/$DESKTOP_NAME"
  $SUDO rm -f "$DESTDIR$APPLICATIONS_DIR/$APP_ID.desktop" "$DESTDIR$APPLICATIONS_DIR/LX-Hub.desktop"
  local legacy_icon size
  for size in 512x512 256x256 128x128 64x64 48x48 32x32 24x24 16x16; do
    $SUDO rm -f "$DESTDIR$ICON_DIR/$size/apps/$ICON_NAME" \
      "$DESTDIR$ICON_DIR/$size/apps/$APP_ID.png" \
      "$DESTDIR$ICON_DIR/$size/apps/lxhub-next.png" \
      "$DESTDIR$ICON_DIR/$size/apps/LX-Hub.png" \
      "$DESTDIR$ICON_DIR/$size/apps/LX-Hub-Next.png"
  done
  $SUDO rm -f "$DESTDIR$UDEV_DIR/70-lx-hub.rules"
  if [[ -z "$DESTDIR" ]]; then
    command -v update-desktop-database >/dev/null 2>&1 && $SUDO update-desktop-database "$APPLICATIONS_DIR" 2>/dev/null || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && $SUDO gtk-update-icon-cache -f -t -q "$ICON_DIR" 2>/dev/null || true
  fi

  if [[ -z "$DESTDIR" && "$UDEV_DIR" == "/etc/udev/rules.d" ]] && command -v udevadm >/dev/null 2>&1; then
    $SUDO udevadm control --reload-rules || true
    $SUDO udevadm trigger || true
  fi
  echo "Done. LX-Hub-Next has been removed."
}

cleanup_legacy() {
  local entry size old_name
  for entry in \
    "$DESTDIR$APPLICATIONS_DIR/$APP_ID.desktop" \
    "$DESTDIR$APPLICATIONS_DIR/LX-Hub.desktop" \
    "$DESTDIR$APPLICATIONS_DIR/LX-Hub-Next.desktop" \
    "$HOME/.local/share/applications/$APP_ID.desktop" \
    "$HOME/.local/share/applications/LX-Hub.desktop" \
    "$HOME/.local/share/applications/LX-Hub-Next.desktop"; do
    if [[ -e "$entry" || -L "$entry" ]]; then
      if [[ "$entry" == "$HOME/"* ]]; then rm -f -- "$entry" 2>/dev/null || true; else $SUDO rm -f -- "$entry"; fi
    fi
  done
  for size in 512x512 256x256 128x128 64x64 48x48 32x32 24x24 16x16; do
    for old_name in "$APP_ID.png" lxhub-next.png LX-Hub.png LX-Hub-Next.png; do
      entry="$DESTDIR$ICON_DIR/$size/apps/$old_name"
      if [[ -e "$entry" || -L "$entry" ]]; then $SUDO rm -f -- "$entry"; fi
      entry="$HOME/.local/share/icons/hicolor/$size/apps/$old_name"
      if [[ -e "$entry" || -L "$entry" ]]; then rm -f -- "$entry" 2>/dev/null || true; fi
    done
  done
  # A stale /usr/local copy shadows /usr/bin and /usr/share/applications.
  if [[ "$PREFIX" == "/usr" ]]; then
    for entry in \
      "/usr/local/bin/lxhub" "/usr/local/bin/lxhub-gui" \
      "/usr/local/share/applications/$APP_ID.desktop" \
      "/usr/local/share/applications/LX-Hub.desktop" \
      "/usr/local/share/applications/LX-Hub-Next.desktop"; do
      entry="$DESTDIR$entry"
      if [[ -e "$entry" || -L "$entry" ]]; then $SUDO rm -f -- "$entry"; fi
    done
  fi
  # Keep the user's autostart choice, refresh the visible branding.
  local autostart="$HOME/.config/autostart/$APP_ID.desktop"
  if [[ -f "$autostart" ]]; then
    sed -e 's/^Name=.*/Name=LX-Hub-Next/' -e 's/^Icon=.*/Icon=lxhub-gui/' "$autostart" >"$autostart.tmp.$$" || true
    if [[ -s "$autostart.tmp.$$" ]]; then mv "$autostart.tmp.$$" "$autostart" || rm -f "$autostart.tmp.$$"; else rm -f "$autostart.tmp.$$"; fi
  fi
}

do_build() {
  if [[ "$NO_BUILD" -eq 1 ]]; then
    if [[ ! -x target/release/lxhub || ! -x target/release/lxhub-gui ]]; then
      echo "Error: --no-build was given but target/release binaries are missing." >&2
      echo "Build first (see README) or omit --no-build." >&2
      exit 1
    fi
    return
  fi
  command -v cargo >/dev/null 2>&1 || { echo "Error: cargo not found (install Rust 1.94+)." >&2; exit 1; }
  command -v npm >/dev/null 2>&1 || { echo "Error: npm not found (install Node.js 20+)." >&2; exit 1; }

  echo "==> Building frontend"
  npm --prefix crates/lxhub-gui/frontend ci
  npm --prefix crates/lxhub-gui/frontend run build

  echo "==> Building Rust workspace"
  cargo build --release --workspace
}

do_install() {
  do_build

  local was_running=0 restart_hidden=0 old_pid=""
  if [[ -z "$DESTDIR" ]]; then
    old_pid="$(pgrep -x lxhub-gui 2>/dev/null | head -n 1 || true)"
    if [[ -n "$old_pid" ]]; then
      was_running=1
      if tr '\0' ' ' </proc/"$old_pid"/cmdline 2>/dev/null | grep -q -- '--hidden'; then restart_hidden=1; fi
      kill "$old_pid" 2>/dev/null || true
      for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$old_pid" 2>/dev/null || break; sleep 0.2; done
    fi
  fi

  echo "==> Migrating legacy entries and installing binaries to $BIN_DIR"
  cleanup_legacy
  $SUDO install -Dm755 target/release/lxhub "$DESTDIR$BIN_DIR/lxhub"
  $SUDO install -Dm755 target/release/lxhub-gui "$DESTDIR$BIN_DIR/lxhub-gui"

  echo "==> Installing desktop entry and icons"
  $SUDO install -Dm644 packaging/$DESKTOP_NAME "$DESTDIR$APPLICATIONS_DIR/$DESKTOP_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/icon.png "$DESTDIR$ICON_DIR/512x512/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/128x128@2x.png "$DESTDIR$ICON_DIR/256x256/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/128x128.png "$DESTDIR$ICON_DIR/128x128/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/64x64.png "$DESTDIR$ICON_DIR/64x64/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/48x48.png "$DESTDIR$ICON_DIR/48x48/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/32x32.png "$DESTDIR$ICON_DIR/32x32/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/24x24.png "$DESTDIR$ICON_DIR/24x24/apps/$ICON_NAME"
  $SUDO install -Dm644 crates/lxhub-gui/icons/16x16.png "$DESTDIR$ICON_DIR/16x16/apps/$ICON_NAME"

  echo "==> Installing udev rules to $UDEV_DIR"
  $SUDO install -Dm644 udev/70-lx-hub.rules "$DESTDIR$UDEV_DIR/70-lx-hub.rules"

  if [[ -z "$DESTDIR" ]]; then
    command -v update-desktop-database >/dev/null 2>&1 && $SUDO update-desktop-database "$APPLICATIONS_DIR" 2>/dev/null || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && $SUDO gtk-update-icon-cache -f -t -q "$ICON_DIR" 2>/dev/null || true
    if command -v kbuildsycoca6 >/dev/null 2>&1; then kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
    elif command -v kbuildsycoca5 >/dev/null 2>&1; then kbuildsycoca5 --noincremental >/dev/null 2>&1 || true; fi
    if [[ "$UDEV_DIR" == "/etc/udev/rules.d" ]] && command -v udevadm >/dev/null 2>&1; then
      $SUDO udevadm control --reload-rules || true
      $SUDO udevadm trigger || true
    fi
  fi

  if [[ "$was_running" -eq 1 && -z "$DESTDIR" && -x "$BIN_DIR/lxhub-gui" ]]; then
    echo "==> Restarting the running LX-Hub-Next instance"
    if [[ "$restart_hidden" -eq 1 ]]; then setsid "$BIN_DIR/lxhub-gui" --hidden >/dev/null 2>&1 &
    else setsid "$BIN_DIR/lxhub-gui" >/dev/null 2>&1 & fi
    disown 2>/dev/null || true
  fi

  echo
  echo "LX-Hub-Next installed."
  echo "  CLI:  $BIN_DIR/lxhub"
  echo "  GUI:  $BIN_DIR/lxhub-gui"
  if [[ "$PREFIX" != "/usr" && "$PREFIX" != "/usr/local" ]]; then
    echo "  Note: add $BIN_DIR to your PATH if it is not already."
  fi
  echo "Replug your mouse (or log out/in) to apply the udev permissions."
}

if [[ "$UNINSTALL" -eq 1 ]]; then
  do_uninstall
else
  do_install
fi
