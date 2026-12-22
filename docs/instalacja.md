# Instalacja LX-Hub-Next na Linux (jedna komenda)

## Instalacja lub aktualizacja

```bash
curl -fsSL https://lxhub.atomicmc.pl/install.sh | bash
```

Oficjalny instalator jest publiczny i czytelny pod adresem
<https://lxhub.atomicmc.pl/install.sh> oraz w repozytorium (`install.sh`). Skrypt:

1. wykrywa dystrybucję, rodzinę pakietów i architekturę (x86_64),
2. pobiera najnowsze stabilne wydanie z GitHub Releases (bez klonowania repozytorium),
3. weryfikuje podpis Ed25519 pliku sum kontrolnych i SHA-256 pobranego pakietu,
4. wybiera natywny pakiet: `.pkg.tar.zst` przez `pacman -U` na Arch/Garuda/CachyOS/EndeavourOS/Manjaro, `.rpm` przez `dnf` na Fedorze, `.deb` przez `apt` na Debianie/Ubuntu, a na pozostałych systemach AppImage,
5. instaluje wymagane zależności przez menedżer pakietów, ikony, skróty, regułę udev i metadane,
6. bezpiecznie migruje starsze instalacje spoza menedżera pakietów, zachowuje konfigurację, profile i cache użytkownika,
7. przeładowuje udev i odświeża cache menu/ikon.

Ponowne uruchomienie tej samej komendy aktualizuje aplikację do najnowszego stabilnego
wydania. Nie ma potrzeby publikowania w AUR ani tworzenia własnego repozytorium Pacman.

## Odinstalowanie

```bash
# Usuwa aplikację, zostawia konfigurację i dane użytkownika:
curl -fsSL https://lxhub.atomicmc.pl/install.sh | bash -s -- --uninstall

# Usuwa także konfigurację, cache i dane użytkownika:
curl -fsSL https://lxhub.atomicmc.pl/install.sh | bash -s -- --uninstall --purge
```

## Ręczne pakiety

Wszystkie wydania nadal udostępniają pliki `.deb`, `.rpm`, `.AppImage`,
`.pkg.tar.zst`, archiwum źródeł, `SHA256SUMS.txt` oraz `SHA256SUMS.txt.sig` na
stronie GitHub Releases.

## Grafiki urządzeń

Renderki i metadane przycisków Logitech G HUB nie są częścią binarki ani wydań —
instalator pobiera je do `~/.local/share/lxhub/assets` (32 modele) i od tej chwili
działają offline. Odświeżenie: `lxhub-gui --assets-sync` albo **Settings (Devices)
→ Device visuals → Refresh asset packs**. Import z lokalnego G HUB:
`lxhub-gui --assets-import <ścieżka>` lub pole **Import** w tej samej karcie.
