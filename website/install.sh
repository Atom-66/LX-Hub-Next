#!/usr/bin/env bash
# LX-Hub-Next — official one-command Linux installer.
#
# Install/update (always latest stable GitHub Release, no clone needed):
#   curl -fsSL https://lxhub.atomcode.pl/install.sh | bash
#
# Uninstall (keeps user configuration/data):
#   curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall
#   curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall --purge
#
# Options:
#   --version <vX.Y.Z>   install a specific stable GitHub release tag (default: latest)
#   --uninstall          remove LX-Hub-Next (keeps user config/data)
#   --purge              with --uninstall: also delete user config/data/cache
#   --yes, -y            non-interactive (default when stdin is not a TTY)
#   --appimage           force the AppImage fallback (when published)
#   -h, --help           show this help
#
# Security: the release checksum file is verified with the embedded Ed25519 public
# key before any package is downloaded/installed; every package must match its
# SHA-256 entry. The script runs as the normal user and calls sudo only for
# package/system installation steps. User configuration and data are preserved on
# upgrade and on --uninstall. Re-running is idempotent.
set -euo pipefail

APP_NAME="${APP_NAME:-LX-Hub-Next}"
APP_SLUG="${APP_SLUG:-lx-hub-next}"
REPO="Atom-66/LX-Hub-Next"
SITE="https://lxhub.atomcode.pl"
APP_CMD="${APP_CMD:-lxhub-gui}"
VERSION_ARG="${VERSION_ARG:---version}"
ARCH_PKG="lx-hub-next"
DEB_PKG="lx-hub-next"
RPM_PKG="lx-hub-next"
SERVICE_UNIT=""
CHECKSUMS_FILE="SHA256SUMS.txt"
HAS_UDEV=1
HAS_APPLET=0
HAS_APPIMAGE=1

PUBLIC_KEY_PEM="$(cat <<'EOF'
-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAfBrKhmwN39rF47rj9nUG1/ToanVBXqtjMf4D/jKZKuY=
-----END PUBLIC KEY-----
EOF
)"

say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }
ok() { printf '\033[1;32m  ✓ %s\033[0m\n' "$*"; }
warn() { printf '\033[1;33m  ! %s\033[0m\n' "$*" >&2; }
die() { printf '\033[1;31mError: %s\033[0m\n' "$*" >&2; exit 1; }

MODE="install"
PURGE=0
ASSUME_YES=0
FORCE_APPIMAGE=0
REQUESTED_VERSION=""
while [ $# -gt 0 ]; do
  case "$1" in
    --uninstall) MODE="uninstall" ;;
    --purge) MODE="uninstall"; PURGE=1 ;;
    --yes|-y) ASSUME_YES=1 ;;
    --appimage) FORCE_APPIMAGE=1 ;;
    --version) shift; [ $# -gt 0 ] || die "--version needs an argument"; REQUESTED_VERSION="$1" ;;
    --version=*) REQUESTED_VERSION="${1#--version=}" ;;
    -h|--help) sed -n '2,23p' "$0"; exit 0 ;;
    *) die "Unknown option: $1 (try --help)" ;;
  esac
  shift
done

# Never prompt when piped (curl | bash); default to yes unless explicitly interactive tty.
confirm() {
  [ "$ASSUME_YES" -eq 1 ] && return 0
  [ -t 0 ] || return 0
  local ans
  read -r -p "$1 [y/N] " ans || return 1
  [[ "${ans,,}" == y || "${ans,,}" == yes ]]
}

ARCH="$(uname -m)"
SOURCE_OS=""
if [ -r /etc/os-release ]; then
  # shellcheck disable=SC1091
  . /etc/os-release
  SOURCE_OS="${ID:-} ${ID_LIKE:-}"
fi
DISTRO_ID="${ID:-unknown}"
DISTRO_FAMILY="unknown"
if [[ " $SOURCE_OS " == *" arch "* || " $SOURCE_OS " == *" archlinux "* ]] || command -v pacman >/dev/null 2>&1; then
  DISTRO_FAMILY="arch"
elif [[ " $SOURCE_OS " == *" fedora "* || " $SOURCE_OS " == *" rhel "* ]] || command -v dnf >/dev/null 2>&1; then
  DISTRO_FAMILY="fedora"
elif [[ " $SOURCE_OS " == *" debian "* || " $SOURCE_OS " == *" ubuntu "* ]] || command -v apt-get >/dev/null 2>&1; then
  DISTRO_FAMILY="debian"
fi

SUDO=""
if [ "${EUID:-$(id -u)}" -eq 0 ]; then
  SUDO=""
  warn "Running as root is not recommended; run as your normal user (sudo is used only when needed)."
else
  command -v sudo >/dev/null 2>&1 || die "sudo is required for system package installation"
  SUDO="sudo"
fi

run_root() { $SUDO "$@"; }
has_user_systemd() {
  command -v systemctl >/dev/null 2>&1 || return 1
  if [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then return 0; fi
  systemctl --user show-environment >/dev/null 2>&1
}

# ---------------- OS / package helpers ----------------
require_cmd() { command -v "$1" >/dev/null 2>&1 || die "Required tool '$1' is missing"; }

ensure_verify_tools() {
  require_cmd curl
  require_cmd sha256sum
  require_cmd awk
  if ! command -v openssl >/dev/null 2>&1; then
    say "Installing openssl (required for signature verification)"
    case "$DISTRO_FAMILY" in
      arch) run_root pacman -S --needed --noconfirm openssl ;;
      fedora) run_root dnf install -y openssl ;;
      debian) run_root apt-get update && run_root apt-get install -y openssl ;;
      *) die "openssl is required to verify the release signature" ;;
    esac
  fi
}

latest_tag() {
  local effective
  effective="$(curl -fsSL --retry 3 --connect-timeout 20 -o /dev/null -w '%{url_effective}' \
    "https://github.com/${REPO}/releases/latest")" || die "Could not resolve the latest stable release of ${REPO}"
  TAG="${effective##*/}"
  [[ "$TAG" =~ ^v[0-9].*$ ]] || die "Unexpected latest release URL: $effective"
}

resolve_release() {
  if [ -n "$REQUESTED_VERSION" ]; then
    TAG="${REQUESTED_VERSION}"
    [[ "$TAG" == v* ]] || TAG="v${TAG}"
  else
    latest_tag
  fi
  VERSION="${TAG#v}"
  [[ "$VERSION" =~ ^[0-9]+\.[0-9].*$ ]] || die "Invalid release tag: $TAG"
}

asset_url() { printf 'https://github.com/%s/releases/download/%s/%s' "$REPO" "$TAG" "$1"; }

# ---------------- assets / verification ----------------
TMP=""
cleanup() { [ -n "$TMP" ] && rm -rf "$TMP"; }
trap cleanup EXIT

download_asset() {
  local name="$1" dest="$2"
  say "Downloading $name"
  curl -fsSL --retry 3 --connect-timeout 20 -o "$dest" "$(asset_url "$name")" || die "Failed to download $name"
  [ -s "$dest" ] || die "Downloaded $name is empty"
}

verify_release_signature() {
  local sums="$1" sig="$2"
  printf '%s\n' "$PUBLIC_KEY_PEM" > "$TMP/public.pem"
  if ! openssl pkeyutl -verify -pubin -inkey "$TMP/public.pem" -rawin \
      -in "$sums" -sigfile "$sig" >/dev/null 2>&1; then
    die "Signature verification FAILED for $CHECKSUMS_FILE (refusing to install)"
  fi
  ok "Ed25519 signature verified for $CHECKSUMS_FILE"
}

expected_sha_for() {
  local base="$1"
  awk -v f="$base" '{ name=$2; sub(/^\*/,"",name); sub(/^\.\//,"",name); gsub(/^\.\//,"",name); if (name==f) { print $1; exit } }' "$SUMS"
}

download_verified_asset() {
  local name="$1" dest="$2" expected actual
  expected="$(expected_sha_for "$name")"
  [ -n "$expected" ] || die "$name is not listed in $CHECKSUMS_FILE"
  download_asset "$name" "$dest"
  actual="$(sha256sum "$dest" | awk '{print $1}')"
  [ "$actual" = "$expected" ] || die "SHA-256 mismatch for $name (expected $expected, got $actual)"
  ok "SHA-256 verified for $name"
}

prepare_release_metadata() {
  TMP="$(mktemp -d "${TMPDIR:-/tmp}/${APP_SLUG}-install.XXXXXX")"
  resolve_release
  say "Latest stable release: $APP_NAME $VERSION ($TAG)"
  SUMS="$TMP/$CHECKSUMS_FILE"
  SIG="$TMP/$CHECKSUMS_FILE.sig"
  download_asset "$CHECKSUMS_FILE" "$SUMS"
  download_asset "$CHECKSUMS_FILE.sig" "$SIG"
  verify_release_signature "$SUMS" "$SIG"
}

arch_asset() { printf 'lx-hub-next-%s-1-x86_64.pkg.tar.zst' "$VERSION"; }
deb_asset() { printf 'LX-Hub-Next_%s_amd64.deb' "$VERSION"; }
rpm_asset() { printf 'LX-Hub-Next-%s-1.x86_64.rpm' "$VERSION"; }
appimage_asset() { printf 'LX-Hub-Next_%s_amd64.AppImage' "$VERSION"; }

# ---------------- installed version / legacy cleanup ----------------
installed_version() {
  command -v "$APP_CMD" >/dev/null 2>&1 || return 0
  # shellcheck disable=SC2086
  "$APP_CMD" $VERSION_ARG 2>/dev/null | head -n1 || true
}

legacy_cleanup() {
  # Remove known files from older unmanaged installs so the native package can
  # take ownership cleanly without touching any user configuration.
  if [ -f /var/lib/lxhub/files.txt ]; then
    say "Migrating previous unmanaged LX-Hub-Next installation"
    while IFS= read -r p; do
      [ -n "$p" ] || continue
      case "$p" in
        /usr/*|/etc/udev/rules.d/70-lx-hub.rules|/var/lib/lxhub/*) run_root rm -rf -- "$p" 2>/dev/null || true ;;
      esac
    done < /var/lib/lxhub/files.txt
    run_root rm -f -- /var/lib/lxhub/files.txt 2>/dev/null || true
    run_root rmdir /var/lib/lxhub 2>/dev/null || true
  fi
  for p in /usr/local/bin/lxhub /usr/local/bin/lxhub-gui \
           /usr/local/share/applications/lxhub-gui.desktop \
           /usr/local/share/applications/pl.atomicmc.lxhub.desktop \
           /etc/udev/rules.d/70-lx-hub.rules \
           /usr/lib/udev/rules.d/70-lx-hub.rules; do
    [ -e "$p" ] && run_root rm -f -- "$p" 2>/dev/null || true
  done
  for s in 16 24 32 48 64 128 256 512; do
    for p in "/usr/local/share/icons/hicolor/${s}x${s}/apps/lxhub-gui.png" \
             "/usr/local/share/icons/hicolor/${s}x${s}/apps/pl.atomicmc.lxhub.png"; do
      [ -e "$p" ] && run_root rm -f -- "$p" 2>/dev/null || true
    done
  done
  [ -e /usr/local/share/icons/hicolor/256x256@2/apps/lxhub-gui.png ] && run_root rm -f -- /usr/local/share/icons/hicolor/256x256@2/apps/lxhub-gui.png 2>/dev/null || true
}

package_installed() {
  case "$DISTRO_FAMILY" in
    arch) command -v pacman >/dev/null 2>&1 && pacman -Q "$ARCH_PKG" >/dev/null 2>&1 ;;
    debian) command -v dpkg >/dev/null 2>&1 && dpkg -s "$DEB_PKG" >/dev/null 2>&1 ;;
    fedora) command -v rpm >/dev/null 2>&1 && rpm -q "$RPM_PKG" >/dev/null 2>&1 ;;
    *) return 1 ;;
  esac
}

# ---------------- install methods ----------------
install_arch_package() {
  local pkg="$1"
  say "Installing $ARCH_PKG with pacman"
  run_root pacman -U --noconfirm "$pkg"
}

install_deb_package() {
  local pkg="$1"
  say "Installing $DEB_PKG with apt/dpkg"
  run_root apt-get update -qq
  run_root apt-get install -y "$pkg"
}

install_rpm_package() {
  local pkg="$1"
  say "Installing $RPM_PKG with dnf"
  run_root dnf install -y "$pkg"
}

install_appimage_fallback() {
  [ "$HAS_APPIMAGE" -eq 1 ] || die "No native package is published for this distribution/architecture (${DISTRO_ID}/${ARCH})."
  local file="$TMP/$(appimage_asset)"
  download_verified_asset "$(appimage_asset)" "$file"
  chmod +x "$file"
  say "Installing AppImage fallback to /opt/${APP_SLUG}"
  local extract="$TMP/appimage-extract"
  mkdir -p "$extract"
  (cd "$extract" && "$file" --appimage-extract >/dev/null 2>&1) || die "Failed to extract AppImage"
  local root="$extract/squashfs-root"
  [ -d "$root" ] || die "AppImage extraction failed"
  run_root rm -rf "/opt/${APP_SLUG}"
  run_root mkdir -p "/opt/${APP_SLUG}"
  run_root cp -a "$root/." "/opt/${APP_SLUG}/"
  run_root ln -sf "/opt/${APP_SLUG}/AppRun" "/usr/bin/${APP_CMD}"
  if [ -f "/opt/${APP_SLUG}/${APP_SLUG}.desktop" ]; then
    run_root install -Dm644 "/opt/${APP_SLUG}/${APP_SLUG}.desktop" "/usr/share/applications/${APP_SLUG}.desktop"
  elif [ -f "/opt/${APP_SLUG}/tileset-map-maker.desktop" ]; then
    run_root install -Dm644 "/opt/${APP_SLUG}/tileset-map-maker.desktop" "/usr/share/applications/${APP_SLUG}.desktop"
  fi
  if [ -f "/opt/${APP_SLUG}/${APP_SLUG}.png" ]; then
    run_root install -Dm644 "/opt/${APP_SLUG}/${APP_SLUG}.png" "/usr/share/icons/hicolor/512x512/apps/${APP_SLUG}.png"
  elif [ -f "/opt/${APP_SLUG}/tileset-map-maker.png" ]; then
    run_root install -Dm644 "/opt/${APP_SLUG}/tileset-map-maker.png" "/usr/share/icons/hicolor/512x512/apps/${APP_SLUG}.png"
  fi
  run_root mkdir -p "/var/lib/${APP_SLUG}"
  local fallback_files=()
  fallback_files+=("/opt/${APP_SLUG}" "/usr/bin/${APP_CMD}" "/usr/share/applications/${APP_SLUG}.desktop" "/usr/share/icons/hicolor/512x512/apps/${APP_SLUG}.png")
  # Install the packaged udev rule automatically for the AppImage fallback too
  # (active-seat uaccess only; no input group membership required).
  for rule in "$root/usr/lib/udev/rules.d/70-lx-hub.rules" "$root/etc/udev/rules.d/70-lx-hub.rules"; do
    if [ -f "$rule" ]; then
      run_root install -Dm644 "$rule" /usr/lib/udev/rules.d/70-lx-hub.rules
      fallback_files+=(/usr/lib/udev/rules.d/70-lx-hub.rules)
      break
    fi
  done
  printf '%s\n' "${fallback_files[@]}" | run_root tee "/var/lib/${APP_SLUG}/fallback-files.txt" >/dev/null
}

refresh_desktop() {
  if [ -z "$SUDO" ] && [ "${EUID:-$(id -u)}" -ne 0 ]; then return 0; fi
  command -v update-desktop-database >/dev/null 2>&1 && run_root update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 && run_root gtk-update-icon-cache -q -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
  if command -v kbuildsycoca6 >/dev/null 2>&1; then kbuildsycoca6 --noincremental >/dev/null 2>&1 || true; fi
}

post_install() {
  if [ "$HAS_UDEV" -eq 1 ] && command -v udevadm >/dev/null 2>&1; then
    run_root udevadm control --reload-rules >/dev/null 2>&1 || true
    run_root udevadm trigger >/dev/null 2>&1 || true
  fi
  if [ -n "$SERVICE_UNIT" ] && has_user_systemd; then
    say "Enabling and restarting user service $SERVICE_UNIT"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    systemctl --user enable "$SERVICE_UNIT" >/dev/null 2>&1 || true
    if systemctl --user restart "$SERVICE_UNIT" >/dev/null 2>&1; then
      ok "$SERVICE_UNIT is running"
    else
      warn "Could not restart $SERVICE_UNIT automatically; run: systemctl --user restart $SERVICE_UNIT"
    fi
  fi
  refresh_desktop
  if [ "$HAS_APPLET" -eq 1 ]; then
    rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/plasmashell/qmlcache" 2>/dev/null || true
    if has_user_systemd && systemctl --user is-active --quiet plasma-plasmashell.service 2>/dev/null; then
      systemctl --user restart plasma-plasmashell.service >/dev/null 2>&1 || warn "Restart Plasma Shell to reload the applet: systemctl --user restart plasma-plasmashell.service"
    fi
  fi
}

verify_installed_version() {
  local out
  out="$(installed_version)"
  if [ -z "$out" ]; then
    warn "Could not query installed $APP_CMD version"
  elif [[ "$out" == *"$VERSION"* ]]; then
    ok "Installed version verified: $out"
  else
    die "Installed version mismatch: got '$out', expected version $VERSION"
  fi
}

do_install() {
  [ "$ARCH" = "x86_64" ] || die "Only x86_64 is currently published for $APP_NAME (detected $ARCH)"
  prepare_release_metadata
  local old; old="$(installed_version)"
  if [ -n "$old" ]; then
    say "Existing installation detected: $old"
    say "Updating/installing $APP_NAME $VERSION (user data and configuration are preserved)"
  else
    say "No previous installation detected; installing $APP_NAME $VERSION"
  fi
  if ! package_installed; then legacy_cleanup; fi

  local method="$DISTRO_FAMILY"
  [ "$FORCE_APPIMAGE" -eq 1 ] && method="appimage"
  case "$method" in
    arch)
      if [ -n "$ARCH_PKG" ]; then
        local f; f="$TMP/$(arch_asset)"
        download_verified_asset "$(arch_asset)" "$f"
        install_arch_package "$f"
      else
        install_appimage_fallback
      fi
      ;;
    debian)
      if [ -n "$DEB_PKG" ]; then
        local f; f="$TMP/$(deb_asset)"
        download_verified_asset "$(deb_asset)" "$f"
        install_deb_package "$f"
      else
        install_appimage_fallback
      fi
      ;;
    fedora)
      if [ -n "$RPM_PKG" ]; then
        local f; f="$TMP/$(rpm_asset)"
        download_verified_asset "$(rpm_asset)" "$f"
        install_rpm_package "$f"
      else
        install_appimage_fallback
      fi
      ;;
    *) install_appimage_fallback ;;
  esac

  post_install
  verify_installed_version
  echo
  ok "$APP_NAME $VERSION installed."
  echo "  Website:   $SITE"
  echo "  Uninstall: curl -fsSL $SITE/install.sh | bash -s -- --uninstall"
  [ "$PURGE" -eq 0 ] || true
}

do_uninstall() {
  confirm "Uninstall $APP_NAME (keep user configuration/data)?" || { say "Cancelled"; exit 0; }
  say "Removing $APP_NAME"
  if [ -n "$SERVICE_UNIT" ] && has_user_systemd; then
    systemctl --user disable --now "$SERVICE_UNIT" >/dev/null 2>&1 || true
    systemctl --user daemon-reload >/dev/null 2>&1 || true
  fi
  local removed=0
  if package_installed; then
    case "$DISTRO_FAMILY" in
      arch) run_root pacman -R --noconfirm "$ARCH_PKG" ;;
      debian) run_root apt-get remove -y "$DEB_PKG" ;;
      fedora) run_root dnf remove -y "$RPM_PKG" ;;
    esac
    removed=1
  fi
  if [ -f "/var/lib/${APP_SLUG}/fallback-files.txt" ]; then
    while IFS= read -r path; do
      [ -n "$path" ] || continue
      case "$path" in
        /opt/${APP_SLUG}*) run_root rm -rf -- "$path" ;;
        /usr/bin/${APP_CMD}*|/usr/share/applications/${APP_SLUG}.desktop|/usr/share/icons/hicolor/512x512/apps/${APP_SLUG}.png|/usr/lib/udev/rules.d/70-lx-hub.rules|/etc/udev/rules.d/70-lx-hub.rules)
          run_root rm -f -- "$path" ;;
        *) warn "Skipping unexpected path: $path" ;;
      esac
    done < "/var/lib/${APP_SLUG}/fallback-files.txt"
    run_root rm -f "/var/lib/${APP_SLUG}/fallback-files.txt"
    run_root rmdir "/var/lib/${APP_SLUG}" 2>/dev/null || true
    removed=1
  fi
  if [ "$removed" -eq 0 ]; then
    warn "$APP_NAME is not installed by a package or fallback installer"
  fi
  refresh_desktop
  if [ "$HAS_UDEV" -eq 1 ] && command -v udevadm >/dev/null 2>&1; then
    run_root udevadm control --reload-rules >/dev/null 2>&1 || true
    run_root udevadm trigger >/dev/null 2>&1 || true
  fi
  if [ "$HAS_APPLET" -eq 1 ]; then
    rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/plasmashell/qmlcache" 2>/dev/null || true
  fi
  if [ "$PURGE" -eq 1 ]; then
    say "Removing user configuration, history and cache (--purge)"
    rm -rf -- "${HOME}/.config/lx-hub" "${HOME}/.config/pl.atomicmc.lxhub" \
      "${HOME}/.local/share/lx-hub" "${HOME}/.local/share/pl.atomicmc.lxhub" \
      "${HOME}/.local/share/lxhub" "${HOME}/.cache/pl.atomicmc.lxhub" \
      "${HOME}/.cache/lx-hub" \
      "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/lxhub.desktop" \
      "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pl.atomicmc.lxhub.desktop" 2>/dev/null || true
  else
    ok "User configuration and data were preserved (use --purge to delete them)."
  fi
  ok "$APP_NAME uninstalled."
}

if [ "$MODE" = "uninstall" ]; then
  do_uninstall
else
  do_install
fi
