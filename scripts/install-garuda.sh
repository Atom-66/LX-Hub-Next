#!/usr/bin/env bash
# LX-Hub-Next one-command installer / uninstaller for Garuda Linux (Arch).
#
# Install/update (no git clone needed):
#   curl -fsSL https://raw.githubusercontent.com/Atom-66/LX-Hub-Next/main/scripts/install-garuda.sh | bash
#
# Uninstall (keeps config/data):
#   curl -fsSL .../scripts/install-garuda.sh | bash -s -- --uninstall --yes
#   /usr/share/lxhub/install-garuda.sh --uninstall --yes
# Full removal with user data:
#   ... --uninstall --purge --yes
#
# The script builds from the GitHub source archive (main by default), runs the
# unit tests, installs into /usr, records every installed file in
# /var/lib/lxhub/files.txt and supports --uninstall / --purge via that manifest.
set -euo pipefail

REPO="Atom-66/LX-Hub-Next"
RAW_BASE="https://raw.githubusercontent.com/${REPO}"
PREFIX="${LXHUB_PREFIX:-/usr}"
DESTDIR="${LXHUB_DESTDIR:-}"
MANIFEST_DIR="${LXHUB_MANIFEST_DIR:-${DESTDIR}/var/lib/lxhub}"
MANIFEST="${MANIFEST_DIR}/files.txt"
ROOT_PATH="${DESTDIR}${PREFIX}"

MODE="install"
PURGE=0
ASSUME_YES=0
SKIP_DEPS=0
REF="${LXHUB_REF:-}"

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
LX-Hub-Next installer (Garuda/Arch, one command, no git clone required)

Install / update:
  curl -fsSL https://raw.githubusercontent.com/Atom-66/LX-Hub-Next/main/scripts/install-garuda.sh | bash
  ./scripts/install-garuda.sh [--ref main|vX.Y.Z] [--no-deps]

Uninstall (keeps ~/.config and user data):
  ... | bash -s -- --uninstall --yes
  /usr/share/lxhub/install-garuda.sh --uninstall --yes

Uninstall + remove configuration, cache and data:
  ... | bash -s -- --purge --yes

Options:
  --uninstall        remove files listed in /var/lib/lxhub/files.txt
  --purge            with --uninstall: also delete user config/data/cache
  --yes, -y          do not ask for confirmation
  --ref <ref>        git ref/archive to build (default: latest release tag, or main)
  --no-deps          do not install missing pacman packages (Arch only)
  --no-assets        skip fetching real device renders after install
  -h, --help         show this help

Environment overrides (used for testing/custom prefixes):
  LXHUB_PREFIX (default /usr), LXHUB_DESTDIR, LXHUB_MANIFEST_DIR,
  LXHUB_SOURCE_DIR (copy this local source tree instead of downloading),
  LXHUB_TARBALL (local source tarball), LXHUB_REF,
  LXHUB_CARGO_TARGET_DIR, LXHUB_NO_ASSETS=1, LXHUB_SKIP_DEPS=1
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --uninstall) MODE="uninstall" ;;
        --purge) MODE="uninstall"; PURGE=1 ;;
        --yes|-y) ASSUME_YES=1 ;;
        --no-deps) SKIP_DEPS=1 ;;
        --no-assets) export LXHUB_NO_ASSETS=1 ;;
        --ref)
            shift
            [ "$#" -gt 0 ] || die "--ref wymaga argumentu"
            REF="$1"
            ;;
        --ref=*) REF="${1#--ref=}" ;;
        -h|--help) usage; exit 0 ;;
        *) die "nieznana opcja: $1 (użyj --help)" ;;
    esac
    shift
done

# --- privilege helpers -------------------------------------------------------
# Uses sudo only when the target location is not writable by the current user
# (normal user runs the script; /usr and /var need sudo, temp test trees do not).
can_write_path() {
    local p="$1" d
    if [ -d "$p" ]; then d="$p"; else d="$(dirname "$p")"; fi
    while [ ! -e "$d" ] && [ "$d" != "/" ]; do d="$(dirname "$d")"; done
    [ -w "$d" ]
}

priv() {
    local target="$1"
    shift
    if [ "$(id -u)" -eq 0 ] || can_write_path "$target"; then
        "$@"
    else
        sudo "$@"
    fi
}

have_tty() { [ -r /dev/tty ] && [ -w /dev/tty ]; }

confirm() {
    [ "$ASSUME_YES" -eq 1 ] && return 0
    if ! have_tty; then
        die "potwierdzenie wymagane — dodaj --yes"
    fi
    local reply=""
    printf '%s [t/N]: ' "$1" >/dev/tty
    IFS= read -r reply </dev/tty || true
    case "$reply" in
        t|T|y|Y|tak|yes) return 0 ;;
        *) return 1 ;;
    esac
}

# --- uninstall / purge -------------------------------------------------------
uninstall_app() {
    say "Odinstalowywanie LX-Hub-Next (manifest: ${MANIFEST})"
    confirm "Usunąć zainstalowane pliki LX-Hub-Next?" || die "anulowano"

    pkill -x lxhub-gui 2>/dev/null || true
    pkill -x lxhub 2>/dev/null || true

    local removed=0 skipped=0 rule_removed=0
    local allowed_prefix="${ROOT_PATH}/"
    local manifest_present=0
    if [ -f "$MANIFEST" ]; then
        manifest_present=1
        while IFS= read -r path; do
            [ -n "$path" ] || continue
            # Never touch anything outside the install prefix, dot-dot paths or root.
            case "$path" in
                /*) ;;
                *) warn "pomijam nieabsolutną ścieżkę: $path"; skipped=$((skipped + 1)); continue ;;
            esac
            case "$path" in
                *"/../"*|*"/..") warn "pomijam podejrzaną ścieżkę: $path"; skipped=$((skipped + 1)); continue ;;
            esac
            case "$path" in
                "${allowed_prefix}"*) ;;
                *) warn "pomijam ścieżkę poza prefiksem ${allowed_prefix}: $path"; skipped=$((skipped + 1)); continue ;;
            esac
            [ "$path" != "$allowed_prefix" ] || { warn "pomijam katalog prefiksu: $path"; continue; }
            if [ -e "$path" ] || [ -L "$path" ]; then
                priv "$path" rm -f -- "$path"
                removed=$((removed + 1))
                case "$path" in
                    */udev/rules.d/70-lx-hub.rules) rule_removed=1 ;;
                esac
                # Prune empty parent directories up to (not including) the prefix.
                local dir
                dir="$(dirname "$path")"
                while [ "$dir" != "${ROOT_PATH}" ] && [ "$dir" != "/" ] && [ "$dir" != "." ]; do
                    case "$dir" in
                        "${allowed_prefix}"*) rmdir "$dir" 2>/dev/null || break ;;
                        *) break ;;
                    esac
                    dir="$(dirname "$dir")"
                done
            fi
        done <"$MANIFEST"
        priv "$MANIFEST" rm -f -- "$MANIFEST"
        rmdir "$MANIFEST_DIR" 2>/dev/null || true
    else
        warn "nie znaleziono manifestu ${MANIFEST} — usuwam tylko dane użytkownika (jeśli --purge)"
    fi

    if [ "$rule_removed" -eq 1 ] && [ -z "$DESTDIR" ]; then
        if [ "$(id -u)" -eq 0 ]; then
            udevadm control --reload-rules 2>/dev/null || true
            udevadm trigger 2>/dev/null || true
        elif command -v sudo >/dev/null 2>&1; then
            sudo udevadm control --reload-rules 2>/dev/null || true
            sudo udevadm trigger 2>/dev/null || true
        fi
    fi
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${ROOT_PATH}/share/applications" 2>/dev/null || true

    say "Usunięto plików: ${removed} (pominięto: ${skipped})"

    if [ "$PURGE" -eq 1 ]; then
        [ -n "${HOME:-}" ] && [ "$HOME" != "/" ] || die "odmawiam czyszczenia danych: niepoprawny HOME"
        say "Usuwanie konfiguracji, cache i danych użytkownika (HOME=${HOME})"
        local targets=(
            "$HOME/.config/lx-hub"
            "$HOME/.config/pl.atomicmc.lxhub"
            "$HOME/.local/share/lx-hub"
            "$HOME/.local/share/pl.atomicmc.lxhub"
            "$HOME/.local/share/lxhub"
            "$HOME/.cache/pl.atomicmc.lxhub"
            "$HOME/.cache/lx-hub"
            "$HOME/.config/autostart/pl.atomicmc.lxhub.desktop"
            "$HOME/.config/autostart/lxhub.desktop"
        )
        local t
        for t in "${targets[@]}"; do
            case "$t" in
                "$HOME"/.config/*|"$HOME"/.local/*|"$HOME"/.cache/*) ;;
                *) die "odmawiam usunięcia nieoczekiwanej ścieżki: $t" ;;
            esac
            if [ -e "$t" ] || [ -L "$t" ]; then
                rm -rf -- "$t"
                say "  usunięto $t"
            fi
        done
    else
        say "Konfiguracja i dane użytkownika zachowane (użyj --purge, aby usunąć)"
    fi

    if [ "$manifest_present" -eq 0 ] && [ "$PURGE" -eq 0 ]; then
        die "brak manifestu instalacji — nic nie usunięto"
    fi
    say "Gotowe."
}

# --- dependency check --------------------------------------------------------
ensure_dependencies() {
    [ "$SKIP_DEPS" -eq 1 ] && { say "Pomijam instalację zależności (--no-deps)"; return 0; }
    if command -v pacman >/dev/null 2>&1; then
        local pkgs=(base-devel gtk3 webkit2gtk-4.1 libappindicator-gtk3 librsvg rust nodejs npm curl tar)
        local missing=()
        local p
        for p in "${pkgs[@]}"; do
            if [ "$p" = "base-devel" ]; then
                pacman -Qg base-devel >/dev/null 2>&1 || missing+=("$p")
            else
                pacman -Q "$p" >/dev/null 2>&1 || missing+=("$p")
            fi
        done
        if [ "${#missing[@]}" -gt 0 ]; then
            say "Instalowanie brakujących zależności: ${missing[*]}"
            if [ "$(id -u)" -eq 0 ]; then
                pacman -S --needed --noconfirm "${missing[@]}"
            else
                sudo pacman -S --needed --noconfirm "${missing[@]}"
            fi
        else
            say "Zależności systemowe już zainstalowane"
        fi
    else
        say "Nie wykryto pacman — zakładam, że zależności budowania są już zainstalowane"
        local c
        for c in cargo npm tar curl; do
            command -v "$c" >/dev/null 2>&1 || die "brak wymaganego narzędzia: $c"
        done
    fi
}

# --- install / update --------------------------------------------------------
# Default to the latest published GitHub Release tag (immutable archive, avoids
# codeload lag on the moving main branch); fall back to main if unavailable.
resolve_ref() {
    if [ -n "$REF" ]; then return 0; fi
    local effective=""
    effective="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
    case "$effective" in
        */releases/tag/v*) REF="${effective##*/}" ;;
        *) REF="main" ;;
    esac
}

prepare_source() {
    resolve_ref
    WORK="$(mktemp -d "${TMPDIR:-/tmp}/lxhub-install.XXXXXX")"
    export LXHUB_WORK_TMP="$WORK"
    trap 'rm -rf "${LXHUB_WORK_TMP:-}"' EXIT
    SRC="$WORK/src"
    mkdir -p "$SRC"

    if [ -n "${LXHUB_SOURCE_DIR:-}" ]; then
        [ -f "$LXHUB_SOURCE_DIR/Cargo.toml" ] || die "LXHUB_SOURCE_DIR nie zawiera Cargo.toml"
        say "Kopiowanie lokalnych źródeł: $LXHUB_SOURCE_DIR"
        tar -C "$LXHUB_SOURCE_DIR" \
            --exclude=.git --exclude=target --exclude=node_modules --exclude=.worktrees \
            -cf - . | tar -C "$SRC" -xf -
    elif [ -n "${LXHUB_TARBALL:-}" ]; then
        [ -f "$LXHUB_TARBALL" ] || die "brak pliku LXHUB_TARBALL=$LXHUB_TARBALL"
        say "Rozpakowywanie archiwum źródeł: $LXHUB_TARBALL"
        mkdir -p "$WORK/extract"
        tar -xzf "$LXHUB_TARBALL" -C "$WORK/extract"
        local top
        top="$(find "$WORK/extract" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
        [ -n "$top" ] || die "archiwum nie zawiera katalogu źródeł"
        rmdir "$SRC"
        mv "$top" "$SRC"
    else
        local url
        case "$REF" in
            v*) url="https://github.com/${REPO}/archive/refs/tags/${REF}.tar.gz" ;;
            *) url="https://github.com/${REPO}/archive/refs/heads/${REF}.tar.gz" ;;
        esac
        say "Pobieranie źródeł LX-Hub-Next (${REF}) bez klonowania repo"
        local tb="$WORK/source.tar.gz"
        curl -fsSL --retry 3 -o "$tb" "$url" || die "nie udało się pobrać źródeł: $url"
        mkdir -p "$WORK/extract"
        tar -xzf "$tb" -C "$WORK/extract"
        local top
        top="$(find "$WORK/extract" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
        [ -n "$top" ] || die "archiwum nie zawiera katalogu źródeł"
        rmdir "$SRC"
        mv "$top" "$SRC"
    fi
    [ -f "$SRC/Cargo.toml" ] || die "nie znaleziono Cargo.toml w źródłach"
}

install_binaries() {
    local src="$1"
    local desktop_name="lxhub-gui.desktop"
    local icon_name="lxhub-gui.png"
    export CARGO_TARGET_DIR="${LXHUB_CARGO_TARGET_DIR:-$WORK/target}"

    # Stop a running instance before replacing /usr/bin/lxhub-gui so the next
    # launch uses the installed binary, then restart it only if it was running.
    local was_running=0 restart_hidden=0 old_pid=""
    if [ -z "$DESTDIR" ]; then
        old_pid="$(pgrep -x lxhub-gui 2>/dev/null | head -n 1 || true)"
        if [ -n "$old_pid" ]; then
            was_running=1
            if tr '\0' ' ' </proc/"$old_pid"/cmdline 2>/dev/null | grep -q -- '--hidden'; then
                restart_hidden=1
            fi
            kill "$old_pid" 2>/dev/null || true
            for _ in 1 2 3 4 5 6 7 8 9 10; do
                kill -0 "$old_pid" 2>/dev/null || break
                sleep 0.2
            done
        fi
    fi

    say "Budowanie frontendu (npm ci + build)"
    npm --prefix "$src/crates/lxhub-gui/frontend" ci --no-audit --no-fund
    npm --prefix "$src/crates/lxhub-gui/frontend" run build

    say "Budowanie wersji release (cargo build --release --workspace)"
    (cd "$src" && cargo build --release --workspace)

    if [ "${LXHUB_SKIP_TESTS:-0}" != "1" ]; then
        say "Testy jednostkowe (npm test + cargo test --workspace)"
        npm --prefix "$src/crates/lxhub-gui/frontend" test
        (cd "$src" && cargo test --workspace)
    else
        warn "Pomijam testy (LXHUB_SKIP_TESTS=1)"
    fi

    [ -x "$CARGO_TARGET_DIR/release/lxhub-gui" ] || die "brak zbudowanej binarki lxhub-gui"
    [ -x "$CARGO_TARGET_DIR/release/lxhub" ] || die "brak zbudowanej binarki lxhub"

    local files=()
    local target
    install_one() {
        local from="$1" to="$2" mode="$3"
        priv "$to" install -Dm"$mode" "$from" "$to"
        files+=("$to")
    }

    say "Instalowanie do ${ROOT_PATH}"
    install_one "$CARGO_TARGET_DIR/release/lxhub" "${ROOT_PATH}/bin/lxhub" 755
    install_one "$CARGO_TARGET_DIR/release/lxhub-gui" "${ROOT_PATH}/bin/lxhub-gui" 755
    install_one "$src/packaging/${desktop_name}" "${ROOT_PATH}/share/applications/${desktop_name}" 644
    install_one "$src/packaging/pl.atomicmc.lxhub.metainfo.xml" "${ROOT_PATH}/share/metainfo/pl.atomicmc.lxhub.metainfo.xml" 644
    install_one "$src/udev/70-lx-hub.rules" "${ROOT_PATH}/lib/udev/rules.d/70-lx-hub.rules" 644

    local icon pairs=(
        "icon.png:512x512"
        "128x128@2x.png:256x256"
        "128x128.png:128x128"
        "64x64.png:64x64"
        "48x48.png:48x48"
        "32x32.png:32x32"
        "24x24.png:24x24"
        "16x16.png:16x16"
    )
    for icon in "${pairs[@]}"; do
        local file="${icon%%:*}" size="${icon##*:}"
        install_one "$src/crates/lxhub-gui/icons/$file" "${ROOT_PATH}/share/icons/hicolor/${size}/apps/${icon_name}" 644
    done

    # Migration from LX-Hub / earlier LX-Hub-Next installs: stale desktop files
    # and /usr/local copies shadow /usr entries and show the old name/icon.
    # User settings/profiles/caches are intentionally preserved.
    local legacy_desktops=(
        "${ROOT_PATH}/share/applications/pl.atomicmc.lxhub.desktop"
        "${ROOT_PATH}/share/applications/LX-Hub.desktop"
        "${ROOT_PATH}/share/applications/LX-Hub-Next.desktop"
    )
    local legacy_icons=(
        "pl.atomicmc.lxhub.png"
        "lxhub-next.png"
        "LX-Hub.png"
        "LX-Hub-Next.png"
    )
    local entry size icon_name_legacy
    for entry in "${legacy_desktops[@]}"; do
        if [ -e "$entry" ] || [ -L "$entry" ]; then
            priv "$entry" rm -f -- "$entry"
        fi
    done
    for size in 512x512 256x256 128x128 64x64 48x48 32x32 24x24 16x16; do
        for icon_name_legacy in "${legacy_icons[@]}"; do
            entry="${ROOT_PATH}/share/icons/hicolor/${size}/apps/${icon_name_legacy}"
            if [ -e "$entry" ] || [ -L "$entry" ]; then
                priv "$entry" rm -f -- "$entry"
            fi
        done
        # Legacy user-level icons can shadow the system theme icon.
        for icon_name_legacy in "${legacy_icons[@]}" "${icon_name}"; do
            entry="${HOME}/.local/share/icons/hicolor/${size}/apps/${icon_name_legacy}"
            [ -e "$entry" ] || [ -L "$entry" ] && rm -f -- "$entry" 2>/dev/null || true
        done
    done
    if [ "${PREFIX}" = "/usr" ]; then
        for entry in \
            "${DESTDIR}/usr/local/bin/lxhub" \
            "${DESTDIR}/usr/local/bin/lxhub-gui" \
            "${DESTDIR}/usr/local/share/applications/pl.atomicmc.lxhub.desktop" \
            "${DESTDIR}/usr/local/share/applications/LX-Hub.desktop" \
            "${DESTDIR}/usr/local/share/applications/LX-Hub-Next.desktop" \
            "${DESTDIR}/usr/local/share/icons/hicolor/512x512/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/256x256/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/128x128/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/64x64/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/48x48/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/32x32/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/24x24/apps/pl.atomicmc.lxhub.png" \
            "${DESTDIR}/usr/local/share/icons/hicolor/16x16/apps/pl.atomicmc.lxhub.png"; do
            if [ -e "$entry" ] || [ -L "$entry" ]; then
                priv "$entry" rm -f -- "$entry"
            fi
        done
    fi
    for entry in \
        "${HOME}/.local/share/applications/pl.atomicmc.lxhub.desktop" \
        "${HOME}/.local/share/applications/LX-Hub.desktop" \
        "${HOME}/.local/share/applications/LX-Hub-Next.desktop"; do
        if [ -e "$entry" ] || [ -L "$entry" ]; then
            rm -f -- "$entry" 2>/dev/null || true
        fi
    done

    # Preserve user autostart choice, but refresh its display name/icon.
    local autostart="${HOME}/.config/autostart/pl.atomicmc.lxhub.desktop"
    if [ -f "$autostart" ]; then
        local tmp_autostart
        tmp_autostart="$(mktemp)"
        sed -e 's/^Name=.*/Name=LX-Hub-Next/' \
            -e 's/^Icon=.*/Icon=lxhub-gui/' \
            "$autostart" >"$tmp_autostart" || true
        if [ -s "$tmp_autostart" ]; then
            mv "$tmp_autostart" "$autostart" || rm -f "$tmp_autostart"
        else
            rm -f "$tmp_autostart"
        fi
    fi
    install_one "$src/LICENSE" "${ROOT_PATH}/share/licenses/lxhub/LICENSE" 644
    install_one "$src/NOTICE.md" "${ROOT_PATH}/share/licenses/lxhub/NOTICE.md" 644

    # Keep the installer in the installation so uninstall works without a clone.
    local self_copy="$WORK/install-garuda.sh"
    local self_src="${BASH_SOURCE[0]:-}"
    if [ -n "$self_src" ] && [ -f "$self_src" ]; then
        cp "$self_src" "$self_copy"
    else
        if curl -fsSL --retry 2 -o "$self_copy" "${RAW_BASE}/${REF}/scripts/install-garuda.sh"; then
            :
        else
            warn "nie udało się pobrać kopii instalatora do ${ROOT_PATH}/share/lxhub/"
        fi
    fi
    if [ -f "$self_copy" ]; then
        install_one "$self_copy" "${ROOT_PATH}/share/lxhub/install-garuda.sh" 755
    fi

    # Write the install manifest (all paths under the install prefix).
    local staged_manifest="$WORK/files.txt"
    : >"$staged_manifest"
    for target in "${files[@]}"; do
        printf '%s\n' "$target" >>"$staged_manifest"
    done
    priv "$MANIFEST" install -Dm644 "$staged_manifest" "$MANIFEST"

    # Always refresh desktop/icon caches so KDE/GNOME drop the old LX-Hub icon.
    local cache_root_prefix="${DESTDIR}"
    priv "${ROOT_PATH}/share/applications" \
        sh -c 'command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$1"' _ "${ROOT_PATH}/share/applications" 2>/dev/null || true
    priv "${ROOT_PATH}/share/icons/hicolor" \
        sh -c 'command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t -q "$1"' _ "${ROOT_PATH}/share/icons/hicolor" 2>/dev/null || true
    if [ -z "$cache_root_prefix" ]; then
        if command -v kbuildsycoca6 >/dev/null 2>&1; then
            kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
        elif command -v kbuildsycoca5 >/dev/null 2>&1; then
            kbuildsycoca5 --noincremental >/dev/null 2>&1 || true
        fi
    fi
    if [ -z "$DESTDIR" ]; then
        if [ "$(id -u)" -eq 0 ]; then
            udevadm control --reload-rules 2>/dev/null || true
            udevadm trigger 2>/dev/null || true
        elif command -v sudo >/dev/null 2>&1 && ! can_write_path "${ROOT_PATH}/lib/udev/rules.d/70-lx-hub.rules"; then
            sudo udevadm control --reload-rules 2>/dev/null || true
            sudo udevadm trigger 2>/dev/null || true
        fi
    fi

    local installed_gui="${ROOT_PATH}/bin/lxhub-gui"
    if [ -x "$installed_gui" ]; then
        say "Zainstalowana wersja: $("$installed_gui" --version 2>/dev/null || echo '?')"
    fi

    if [ -z "$DESTDIR" ] && [ "${LXHUB_NO_ASSETS:-0}" != "1" ]; then
        say "Pobieranie/odświeżanie grafik urządzeń do lokalnego cache (--assets-sync)"
        "$installed_gui" --assets-sync || warn "nie udało się pobrać grafik urządzeń — odświeżysz je w Settings → Device visuals"
    fi

    # Restart the app only if it was running before the upgrade.
    if [ "$was_running" -eq 1 ] && [ -z "$DESTDIR" ] && [ -x "$installed_gui" ]; then
        say "Ponowne uruchamianie działającej instancji LX-Hub-Next"
        if [ "$restart_hidden" -eq 1 ]; then
            setsid "$installed_gui" --hidden >/dev/null 2>&1 &
        else
            setsid "$installed_gui" >/dev/null 2>&1 &
        fi
        disown 2>/dev/null || true
    fi

    say "Gotowe. Ikona w menu: LX-Hub-Next. Odinstalowanie:"
    if [ -f "${ROOT_PATH}/share/lxhub/install-garuda.sh" ]; then
        printf '  %s --uninstall --yes\n' "${ROOT_PATH}/share/lxhub/install-garuda.sh"
        printf '  %s --uninstall --purge --yes   # usuwa też konfigurację i cache\n' "${ROOT_PATH}/share/lxhub/install-garuda.sh"
    else
        printf '  curl -fsSL %s/%s/scripts/install-garuda.sh | bash -s -- --uninstall --yes\n' "$RAW_BASE" "$REF"
    fi
}

# --- main --------------------------------------------------------------------
if [ "$MODE" = "uninstall" ]; then
    uninstall_app
    exit 0
fi

resolve_ref
say "LX-Hub-Next — instalator Garuda/Arch (ref: ${REF})"
ensure_dependencies
prepare_source
install_binaries "$SRC"
