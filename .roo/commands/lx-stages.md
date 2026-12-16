---
description: Realizuj kolejne etapy PROMPTS.md w osobnych podzadaniach
argument-hint: "[pierwszy etap, domyślnie 4D]"
mode: orchestrator
---

Koordynuj etapy z lokalnego `PROMPTS.md`, domyślnie od 4D; jeśli użytkownik
podał argument, potraktuj go jako identyfikator pierwszego etapu. Nie wykonuj
samodzielnie implementacji. Pracuj sekwencyjnie, nigdy równolegle.

1. Utwórz krótkie podzadanie `code`, które bez modyfikacji plików sprawdzi
   `git status --porcelain --untracked-files=normal` i odczyta z `PROMPTS.md`
   listę identyfikatorów etapów w kolejności pliku. Zwróci tylko listę i wynik
   sprawdzenia. Jeżeli drzewo nie jest czyste, plik nie istnieje lub początkowy
   etap nie występuje, zakończ bez zmian i wyjaśnij problem.
2. Dla każdego etapu od wskazanego utwórz osobny świeży task `code` przez
   `new_task`. W przepisie dla podzadania podaj tylko ID etapu, ścieżkę
   `PROMPTS.md` i poniższe wymagania; nie wklejaj poprzednich rozmów ani całego
   pliku. Podzadanie ma:
   - Sprawdzić czystość drzewa Git przed rozpoczęciem. Jeśli jest nieczyste,
     natychmiast przerwać bez zmiany plików i bez commita.
   - Odczytać prompt wskazanego etapu oraz niezbędne reguły i pliki. Wykonać
     tylko ten etap, w tym testy i weryfikacje wymienione w jego prompcie oraz
     wymagane przez `.roo/rules/rules.md`. Czekać na zakończenie poleceń.
   - Przy błędzie, braku zależności, niemożliwej weryfikacji, niepełnej
     implementacji lub nieoczekiwanych zmianach przerwać bez commita, podać
     problem i pozostawić zmiany do ręcznej oceny. Nie ukrywać błędów.
   - Dopiero po wykonaniu wszystkich wymagań i poprawnej weryfikacji sprawdzić
     `git status` oraz diff, zatwierdzić wyłącznie zmiany bieżącego etapu
     jednym commitem `Stage <ID>: <krótki opis>` i sprawdzić czystość drzewa.
     Nie wykonywać push ani zmieniać historii.
   - Zakończyć zwięzłym wynikiem: `COMPLETE`, ID etapu, wynik weryfikacji
     i hash commita; w każdym innym przypadku `BLOCKED` oraz powód.
3. Kontynuuj wyłącznie po wyniku `COMPLETE` zawierającym hash commita.
   Przy `BLOCKED`, niejasnym wyniku lub błędzie zatrzymaj cały workflow.
   Po ostatnim etapie przedstaw krótką listę commitów i ewentualnych problemów.
