# Etapy w Roo Code

W Roo Code uruchom `/lx-stages`. Domyślnie praca zaczyna się od etapu 4D
z lokalnego `PROMPTS.md`; opcjonalnie podaj inny etap, np. `/lx-stages 5`.
Każdy etap jest osobnym podzadaniem Code. Nadrzędny task otrzymuje tylko krótkie
podsumowanie, ale sam pozostaje otwarty i również zużywa tokeny.

Przed uruchomieniem:

1. Zatwierdź lub odłóż wszystkie aktualne zmiany, również pliki konfiguracji
   Roo. Nie pracuj równolegle w tym samym drzewie Git.
2. Skonfiguruj dostawcę i model w Roo Code. Model i koszty zależą od Twojej
   konfiguracji; Roo może zapamiętać osobne modele dla trybów.
3. W Auto-Approve włącz tworzenie i kończenie podzadań oraz, jeśli praca ma
   przebiegać bez nadzoru, odczyt, edycję i uruchamianie potrzebnych poleceń.
   Bez tych uprawnień Roo będzie prosić o zatwierdzenie.

Roo ma sprawdzić wymagane testy, commitować każdy etap i przerwać po błędzie.
Jest to instrukcja dla modelu, a nie niezależne, deterministyczne
zabezpieczenie. Automatyczna edycja i wykonywanie poleceń są ryzykowne — Roo
może zmieniać pliki, uruchamiać polecenia i korzystać z sieci. Pracuj na
osobnej gałęzi i sprawdzaj wyniki oraz commity.

Po przerwaniu sprawdź stan Git i wyniki testów. Usuń przyczynę błędu i zadbaj
o czyste drzewo, po czym uruchom polecenie od pierwszego niezakończonego
etapu. Nie uruchamiaj go ponownie od 4D, jeśli 4D zostało już zatwierdzone.
Plik `PROMPTS.md` jest ignorowany przez Git i musi być dostępny lokalnie.
