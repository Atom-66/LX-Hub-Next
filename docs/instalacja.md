# Instalacja LX-Hub-Next na Linux (jedna komenda)

## Instalacja lub aktualizacja

```bash
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash
```

Oficjalny instalator jest publiczny i czytelny pod adresem
<https://lxhub.atomcode.pl/install.sh> oraz w repozytorium (`install.sh`). Skrypt:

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
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall

# Usuwa także konfigurację, cache i dane użytkownika:
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall --purge
```

## Ręczne pakiety

Wszystkie wydania nadal udostępniają pliki `.deb`, `.rpm`, `.AppImage`,
`.pkg.tar.zst`, archiwum źródeł, `SHA256SUMS.txt` oraz `SHA256SUMS.txt.sig` na
stronie GitHub Releases.

## Grafiki urządzeń

Renderki i metadane przycisków Logitech G HUB nie są częścią binarki ani wydań —
instalator pobiera je do `~/.local/share/lxhub/assets` (32 modele) i od tej chwili
działają offline. Odświeżenie: `lxhub-gui --assets-sync` albo **Settings
→ Device visuals → Refresh asset packs**. Import z lokalnego G HUB:
`lxhub-gui --assets-import <ścieżka>` lub pole **Import** w tej samej karcie.

## Makra software'owe i opcjonalny dostęp do wejścia (udev)

Podstawowa obsługa myszy — DPI, częstotliwość raportowania, podświetlenie,
profile oraz przypisania przycisków (profile onboard lub remapowanie HID++
`0x1b04`) — działa wyłącznie przez `hidraw*` i HID++. Pakiet automatycznie
instaluje regułę [`udev/70-lx-hub.rules`](../udev/70-lx-hub.rules), która nadaje
aktywnej sesji `TAG+="uaccess"` dla obsługiwanych urządzeń Logitech; **nie
wymaga członkostwa w grupie `input` ani żadnej ręcznej komendy `usermod`**.
Reguła jest dostarczana automatycznie przez `.deb`/`.rpm`, pakiet Arch
(`PKGBUILD`), AUR (`PKGBUILD`), `scripts/install-garuda.sh` oraz `install.sh`
(również dla fallbacku AppImage), a skrypty pakietu przeładowują udev.

Reguła obejmuje oba połączenia. Węzły USB/odbiorników dopasowują
`ATTRS{idVendor}`/`ATTRS{idProduct}` (wyłącznie wspierane PID). Mysz Logitech
po Bluetooth wisi na wirtualnej magistrali `uhid` — bez rodzica USB (brak
`ATTRS{idVendor}`) i bez przypisania do seat'a systemd-logind — dlatego reguła
dodatkowo dopasowuje pole vendora w nazwie kernela HID (`KERNELS=="*:046D:*"`)
dla `hidraw*` oraz `event*`. Bez tego wariantu Bluetooth urządzenie zostaje
`root:input`, a aplikacja dostaje `Permission denied`, gdy nie działa jako root.
Wpisy `event*` i `uinput` dla makr software'owych również mają wariant USB i
Bluetooth.

### Bluetooth, suspend i hotplug

Po wybudzeniu systemu worker nasłuchuje sygnału `PrepareForSleep(false)` z
systemd-logind (systemowy D-Bus) oraz niezależnie wykrywa przerwę zegara
ściennego względem zegara monotonicznego, więc powrót działa także bez logind.
Po wybudzeniu aplikacja zamyka i ponownie otwiera aktywną sesję HID++ (USB,
slot odbiornika lub Bluetooth), odświeża snapshot i baterię, ponownie stosuje
zapisane ustawienia podświetlenia stref oraz wymusza ponowne wysłanie świateł
i reguł profili z automatyki. Timeout lub błąd I/O na aktywnej sesji (np. po
zerwaniu Bluetooth albo resecie slotu odbiornika) wyzwala tę samą ścieżkę
zamknij → otwórz ponownie → ponów operację, zamiast zostawiać martwy uchwyt do
restartu. Monitor udev (netlink) przyspiesza wykrywanie dodania/usunięcia
urządzenia i zmian slotów odbiornika (z debounce), bez duplikowania sesji;
dotychczasowy polling discovery co 2 s pozostaje fallbackiem, gdy logind lub
zdarzenia kernela są niedostępne.

Makr nie da się zapisać w pamięci onboard myszy, dlatego LX-Hub-Next trzyma
bibliotekę (`~/.config/lx-hub/macros.json`) i przypisania klawiszy
(`~/.config/lx-hub/macro-bindings.json`) lokalnie, a w profilu urządzenia zapisuje
zarezerwowany znacznik klawiatury dla danego przycisku i warstwy (Primary/G-Shift).
Ta opcjonalna ścieżka software'owa (`event*` i `uinput`) jest sprawdzana i
uruchamiana **wyłącznie na żądanie** — przy nagrywaniu, Button Spy, wyzwalaniu
przypisanego makra lub teście makra. Gdy wyzwalacze makr są aktywne, nasłuch
przejmuje (`EVIOCGRAB`) tylko węzły klawiaturowe Logitecha, których bitmapa
`EV_KEY` może wyemitować aktywny kod znacznika; węzły wskaźnika (`EV_REL` /
`INPUT_PROP_POINTER`) nigdy nie są przejmowane, więc pulpit zachowuje
ustawienia czułości/przyspieszenia myszy, a pozostałe klawisze (w tym media) są
przekazywane przez wirtualny proxy wyłącznie klawiaturowy (`EV_KEY`, bez osi
względnych i właściwości wskaźnika). Uruchomienie aplikacji, zmiana ustawień,
DPI/RGB i przypisań HID++ nie otwiera `/dev/input/event*` ani `/dev/uinput`, a
reguła udev zawiera opcjonalne wpisy `event*` (`ID_INPUT_MOUSE` dla węzła myszy
oraz `ID_INPUT_KEYBOARD` dla kolekcji klawiaturowej/konsumenckiej, przez którą
myszy G-series wysyłają przypisania klawiszy onboard i znaczniki wyzwalaczy
makr) oraz `uinput` (`static_node=uinput`) z `uaccess`. Jeśli opcjonalny dostęp do makr jest
niedostępny, strona **Makra** pokazuje dokładny komunikat i nie blokuje
zapisywania/edycji makr ani podstawowych funkcji urządzenia. Tryby odtwarzania:
**Bez powtarzania**, **Powtarzaj przy przytrzymaniu**, **Przełącznik** i
**Sekwencja** (akcje po naciśnięciu, podczas przytrzymania i po puszczeniu).
Edytor wspiera kroki `Key Down` / `Key Up` / klawisz, przyciski myszy,
przewijanie, opóźnienia i tekst, nagrywanie z rzeczywistymi lub stałymi
opóźnieniami oraz ręczne porządkowanie i czyszczenie kroków. Podgląd makra
(**Play**) wymaga opcjonalnego dostępu do `/dev/uinput`.

Nowe makra domyślnie działają w trybie **Bez powtarzania**. Kliknięcia i
naciśnięcia klawiszy są zawsze wysyłane jako sekwencja `DOWN → opóźnienie → UP`,
a silnik śledzi wciśnięte klawisze/przyciski i zwalnia je przy zatrzymaniu,
błędzie, zmianie profilu, edycji/usunięciu makra, odłączeniu urządzenia oraz
zamknięciu aplikacji (`SIGINT`/`SIGTERM`/atexit). Tryby powtarzalne mają
wymuszone minimalne opóźnienie między powtórzeniami (50 ms) oraz twarde limity
bezpieczeństwa (600 iteracji i 60 s ciągłej pracy). Wirtualne urządzenia
`uinput` mają nie-Logitechowy identyfikator i są wykluczane z nasłuchu po nazwie
oraz ścieżce sysfs, więc makro nigdy nie wyzwala samo siebie.

Awaryjne zatrzymanie: przycisk **Zatrzymaj makra** na górnym pasku, stronie
**Makra** i w tray'u oraz globalny skrót `Ctrl+Alt+Shift+F12` natychmiast
przerywają wszystkie aktywne makra i zwalniają wciśnięte klawisze/przyciski.

Każdy ekran konfiguracyjny (czułość/DPI, przypisania przycisków, makra,
podświetlenie/RGB, profile, automatyzacje, korektor, mikrofon, tryb gry i
ustawienia globalne) ma pod górnym paskiem wspólny pasek ręcznego zapisu ze
statusem **Wszystkie zmiany zapisane** / **Niezapisane zmiany** / **Zapisano**,
przyciskami **Zapisz** i **Cofnij zmiany**. Zmiany pozostają wersjami roboczymi
do chwili kliknięcia **Zapisz** — wtedy są zapisywane na dysku i aplikowane w
urządzeniu/backendzie, a pasek wraca do stanu nieaktywnego. Próba zmiany
zakładki, urządzenia lub aktywnego profilu albo zamknięcia okna z niezapisanymi
zmianami pokazuje okno z wyborem **Zapisz**, **Cofnij zmiany** lub **Anuluj**.

Każdy wiersz listy **Zapisane makra** ma czerwony przycisk **Usuń**. Usunięcie
makra od razu zapisuje zmianę w `macros.json`, usuwa powiązania z
`macro-bindings.json` i przywraca poprzednią akcję sprzętową (lub wyłącza slot)
na aktywnym profilu, z komunikatem ile przypisań odpięto. Uszkodzone lub
niekompletne wpisy w obu plikach są wczytywane w trybie tolerancyjnym, oznaczone
plakietką **Uszkodzone** i nadal można je usunąć — nie blokują interfejsu ani
zapisu innych makr. Jeśli plik `macro-bindings.json` jest całkowicie nieczytelny,
usunięcie makra odkłada uszkodzoną kopię jako `macro-bindings.json.corrupt-<czas>`
i zapisuje czystą tabelę przypisań, więc stare powiązania nie wracają po restarcie.
