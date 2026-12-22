#!/usr/bin/env bash
# LX-Hub installer for Linux.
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
  echo "Cloning LX-Hub into $TEMP_DIR ..."
  git clone --depth 1 "$REPO_URL" "$TEMP_DIR/LX-Hub-Next"
  REPO_DIR="$TEMP_DIR/LX-Hub-Next"
fi
cd "$REPO_DIR"

do_uninstall() {
  echo "==> Removing LX-Hub"
  $SUDO rm -f "$DESTDIR$BIN_DIR/lxhub" "$DESTDIR$BIN_DIR/lxhub-gui"
  $SUDO rm -f "$DESTDIR$APPLICATIONS_DIR/$APP_ID.desktop"
  $SUDO rm -f "$DESTDIR$ICON_DIR/512x512/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/256x256/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/128x128/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/64x64/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/48x48/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/32x32/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/24x24/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$ICON_DIR/16x16/apps/$APP_ID.png"
  $SUDO rm -f "$DESTDIR$UDEV_DIR/70-lx-hub.rules"

  if [[ -z "$DESTDIR" && "$UDEV_DIR" == "/etc/udev/rules.d" ]] && command -v udevadm >/dev/null 2>&1; then
    $SUDO udevadm control --reload-rules || true
    $SUDO udevadm trigger || true
  fi
  echo "Done. LX-Hub has been removed."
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

  echo "==> Installing binaries to $BIN_DIR"
  $SUDO install -Dm755 target/release/lxhub "$DESTDIR$BIN_DIR/lxhub"
  $SUDO install -Dm755 target/release/lxhub-gui "$DESTDIR$BIN_DIR/lxhub-gui"

  echo "==> Installing desktop entry and icons"
  $SUDO install -Dm644 packaging/$APP_ID.desktop "$DESTDIR$APPLICATIONS_DIR/$APP_ID.desktop"
  $SUDO install -Dm644 crates/lxhub-gui/icons/icon.png "$DESTDIR$ICON_DIR/512x512/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/128x128@2x.png "$DESTDIR$ICON_DIR/256x256/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/128x128.png "$DESTDIR$ICON_DIR/128x128/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/64x64.png "$DESTDIR$ICON_DIR/64x64/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/48x48.png "$DESTDIR$ICON_DIR/48x48/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/32x32.png "$DESTDIR$ICON_DIR/32x32/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/24x24.png "$DESTDIR$ICON_DIR/24x24/apps/$APP_ID.png"
  $SUDO install -Dm644 crates/lxhub-gui/icons/16x16.png "$DESTDIR$ICON_DIR/16x16/apps/$APP_ID.png"

  echo "==> Installing udev rules to $UDEV_DIR"
  $SUDO install -Dm644 udev/70-lx-hub.rules "$DESTDIR$UDEV_DIR/70-lx-hub.rules"

  if [[ -z "$DESTDIR" && "$UDEV_DIR" == "/etc/udev/rules.d" ]] && command -v udevadm >/dev/null 2>&1; then
    $SUDO udevadm control --reload-rules || true
    $SUDO udevadm trigger || true
  fi

  echo
  echo "LX-Hub installed."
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
