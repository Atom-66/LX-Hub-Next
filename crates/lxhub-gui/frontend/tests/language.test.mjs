import assert from "node:assert/strict";
import test from "node:test";

import { readLanguage, saveLanguage, translate } from "../src/locales/language.ts";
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
