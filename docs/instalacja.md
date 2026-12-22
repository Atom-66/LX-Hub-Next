# Instalacja LX-Hub-Next na Garuda Linux / Arch (jedna komenda)

## Instalacja lub aktualizacja

```bash
curl -fsSL https://raw.githubusercontent.com/Atom-66/LX-Hub-Next/main/scripts/install-garuda.sh | bash
```

Skrypt (`scripts/install-garuda.sh`):

1. sprawdza i doinstalowuje przez `sudo pacman -S --needed --noconfirm` brakujące zależności (`base-devel`, `gtk3`, `webkit2gtk-4.1`, `libappindicator-gtk3`, `librsvg`, `rust`, `nodejs`, `npm`, `curl`, `tar`),
2. ustala najnowszy opublikowany tag wydania (przez przekierowanie `releases/latest`) i pobiera jego archiwum źródeł z GitHuba do katalogu tymczasowego — **nie klonuje repozytorium** i nie zostawia śmieci (`--ref main` lub `--ref vX.Y.Z` wymusza wybrane źródło),
3. buduje frontend (`npm ci`, `npm run build`) oraz workspace (`cargo build --release --workspace`),
4. uruchamia testy jednostkowe (`npm test` oraz `cargo test --workspace`),
5. instaluje do `/usr`: `bin/lxhub`, `bin/lxhub-gui`, `share/applications/lxhub-gui.desktop` (nazwa **LX-Hub-Next**, `Icon=lxhub-gui`, `StartupWMClass=lxhub-gui`), metainfo, ikony hicolor jako `lxhub-gui.png`, regułę udev `70-lx-hub.rules`, licencję/NOTICE oraz kopię instalatora w `/usr/share/lxhub/install-garuda.sh`; usuwa stare wpisy `pl.atomicmc.lxhub.desktop`/`LX-Hub.desktop`, ikony i kopie z `/usr/local`, aby nie przykrywały nowej wersji,
6. zapisuje listę zainstalowanych plików w `/var/lib/lxhub/files.txt`,
7. odświeża cache ikon i menu KDE/GNOME (bez utraty konfiguracji, profili ani pamięci urządzenia),
8. przeładowuje reguły udev i pobiera realne grafiki urządzeń G HUB do cache (`lxhub-gui --assets-sync`), żeby od razu działały podglądy; jeśli aplikacja była uruchomiona, instalator zatrzymuje ją przed podmianą binarki i uruchamia ponownie po instalacji.

Aktualizacja to ponowne uruchomienie tej samej komendy (nadpisuje pliki z manifestu). Po aktualizacji ze starszego wydania KDE może chwilę odświeżać wpis w menu; skróty pulpitu należy przypiąć ponownie, jeśli wcześniej wskazywały stary plik `LX-Hub.desktop`.

Opcje: `--ref main` / `--ref v0.6.1`, `--no-deps`, `--no-assets`, `--help`. Po instalacji w menu aplikacji pojawi się **LX-Hub-Next** z zatwierdzonym cyjanowym monogramem LX.

## Odinstalowanie

```bash
# usuwa pliki z manifestu, zostawia ~/.config i dane użytkownika:
/usr/share/lxhub/install-garuda.sh --uninstall --yes

# dodatkowo usuwa konfigurację, cache i dane (~/.config/lx-hub, ~/.local/share/lx-hub,
# ~/.local/share/pl.atomicmc.lxhub, ~/.local/share/lxhub, autostart):
/usr/share/lxhub/install-garuda.sh --uninstall --purge --yes
```

Te same polecenia działają przez `curl | bash -s -- --uninstall --yes` (np. gdy instalator nie jest zainstalowany). Skrypt usuwa wyłącznie pliki z manifestu leżące w prefiksie `/usr` i pomija nieoczekiwane ścieżki.

## Grafiki urządzeń

Renderki i metadane przycisków Logitech G HUB nie są częścią binarki ani wydań — instalator pobiera je do `~/.local/share/lxhub/assets` (32 modele) i od tej chwili działają offline. Odświeżenie: `lxhub-gui --assets-sync` albo **Settings (Devices) → Device visuals → Refresh asset packs**. Import z lokalnego G HUB: `lxhub-gui --assets-import <ścieżka>` lub pole **Import** w tej samej karcie.

## Alternatywa: AUR / makepkg

Repo zawiera `packaging/aur/PKGBUILD` (`lxhub-git`). Jeśli wolisz pakiet zarządzany przez pacmana: `paru -S lxhub-git` (jeśli opublikowany w AUR) albo lokalnie `cd packaging/aur && makepkg -si`.
