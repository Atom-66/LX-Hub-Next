import assert from "node:assert/strict";
import test from "node:test";

import { readLanguage, saveLanguage, translate } from "../src/locales/language.ts";
import { deviceText } from "../src/locales/deviceText.ts";
import { polish } from "../src/locales/pl.ts";

function preferences() {
  const values = new Map();
  return {
    getItem: key => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
  };
}

test("new installations and unrecognized preferences use English", () => {
  const storage = preferences();
  assert.equal(readLanguage(storage), "en");
  storage.setItem("lxhub.language", "unknown");
  assert.equal(readLanguage(storage), "en");
});

test("Polish selection is restored on the next launch", () => {
  const storage = preferences();
  saveLanguage(storage, "pl");
  assert.equal(readLanguage(storage), "pl");
  assert.equal(translate(polish, "Language"), "Język");
  saveLanguage(storage, "en");
  assert.equal(readLanguage(storage), "en");
});

test("an untranslated message falls back to English with its values", () => {
  assert.equal(translate({ Language: "Język" }, "Stage {number}", { number: 2 }), "Stage 2");
});

test("every Polish translation retains its English interpolation fields", () => {
  const fields = text => [...text.matchAll(/\{(\w+)\}/g)].map(match => match[1]).sort();
  for (const [english, translated] of Object.entries(polish)) {
    assert.deepEqual(fields(translated), fields(english), english);
  }
});

test("macro deletion toasts are localized in Polish with counts and errors", () => {
  assert.equal(deviceText("pl", "Macro deleted"), "Usunięto makro");
  assert.equal(deviceText("pl", "Assigned and saved"), "Przypisano i zapisano");
  assert.equal(deviceText("en", "Assigned and saved"), "Assigned and saved");
  assert.equal(
    deviceText("pl", "Macro deleted and unbound from 2 button assignment(s)"),
    "Usunięto makro i odpięto je od 2 przypisań przycisków",
  );
  assert.equal(
    deviceText(
      "pl",
      "Macro bindings could not be fully cleaned: Invalid macro bindings /x/macro-bindings.json: bad json",
    ),
    "Nie udało się w pełni wyczyścić przypisań makr: Nieprawidłowe przypisania makr /x/macro-bindings.json: bad json",
  );
  assert.equal(
    deviceText("en", "Macro deleted and unbound from 2 button assignment(s)"),
    "Macro deleted and unbound from 2 button assignment(s)",
  );
});
