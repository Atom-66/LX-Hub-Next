import assert from "node:assert/strict";
import test from "node:test";

import {
  KEY_CATALOG,
  keyMatchesQuery,
  keyTokenForCode,
  keyTokenLabel,
  tokenKey,
} from "../src/keyCatalog.ts";

function find(label) {
  const entry = KEY_CATALOG.find((item) => item.label === label);
  assert.ok(entry, `missing catalog entry ${label}`);
  return entry;
}

test("catalog covers every keyboard group including the full numpad", () => {
  const labels = new Set(KEY_CATALOG.map((entry) => entry.label));
  for (const letter of "ABCDEFGHIJKLMNOPQRSTUVWXYZ") {
    assert.ok(labels.has(letter), `missing ${letter}`);
  }
  for (const digit of "0123456789") {
    assert.ok(labels.has(digit), `missing ${digit}`);
  }
  for (const numpad of [
    "Numpad 0",
    "Numpad 1",
    "Numpad 2",
    "Numpad 3",
    "Numpad 4",
    "Numpad 5",
    "Numpad 6",
    "Numpad 7",
    "Numpad 8",
    "Numpad 9",
    "Numpad +",
    "Numpad -",
    "Numpad *",
    "Numpad /",
    "Numpad Enter",
    "Numpad .",
    "Num Lock",
  ]) {
    assert.ok(labels.has(numpad), `missing ${numpad}`);
  }
  for (let number = 1; number <= 24; number += 1) {
    assert.ok(labels.has(`F${number}`), `missing F${number}`);
  }
  for (const key of [
    "Enter",
    "Space",
    "Tab",
    "Esc",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "Page Up",
    "Page Down",
    "↑",
    "↓",
    "←",
    "→",
    "Left Ctrl",
    "Right Ctrl",
    "Left Shift",
    "Right Shift",
    "Left Alt",
    "Right Alt",
    "Left Super",
    "Right Super",
    "Print Screen",
    "Pause",
    "Scroll Lock",
    "Volume Up",
    "Volume Down",
    "Mute",
    "Play / Pause",
    "Next Track",
    "Previous Track",
  ]) {
    assert.ok(labels.has(key), `missing ${key}`);
  }
});

test("numpad entries use distinct raw HID usages, never top-row tokens", () => {
  assert.deepEqual(find("Numpad 1").token, { raw: 0x59 });
  assert.deepEqual(find("Numpad 0").token, { raw: 0x62 });
  assert.deepEqual(find("Numpad +").token, { raw: 0x57 });
  assert.deepEqual(find("Numpad -").token, { raw: 0x56 });
  assert.deepEqual(find("Numpad *").token, { raw: 0x55 });
  assert.deepEqual(find("Numpad /").token, { raw: 0x54 });
  assert.deepEqual(find("Numpad Enter").token, { raw: 0x58 });
  assert.deepEqual(find("Numpad .").token, { raw: 0x63 });
  assert.deepEqual(find("Num Lock").token, { raw: 0x53 });
  assert.equal(find("1").token, "num1");
  assert.notEqual(tokenKey(find("Numpad 1").token), tokenKey(find("1").token));
  assert.notEqual(tokenKey(find("Numpad Enter").token), tokenKey(find("Enter").token));
});

test("keyboard event codes keep numpad and punctuation as raw usages", () => {
  assert.equal(keyTokenForCode("KeyA"), "a");
  assert.equal(keyTokenForCode("Digit3"), "num3");
  assert.deepEqual(keyTokenForCode("Numpad1"), { raw: 0x59 });
  assert.deepEqual(keyTokenForCode("Numpad0"), { raw: 0x62 });
  assert.deepEqual(keyTokenForCode("NumpadAdd"), { raw: 0x57 });
  assert.deepEqual(keyTokenForCode("NumpadEnter"), { raw: 0x58 });
  assert.deepEqual(keyTokenForCode("NumpadDecimal"), { raw: 0x63 });
  assert.deepEqual(keyTokenForCode("NumLock"), { raw: 0x53 });
  assert.equal(keyTokenForCode("Enter"), "enter");
  assert.deepEqual(keyTokenForCode("Minus"), { raw: 0x2d });
  assert.deepEqual(keyTokenForCode("BracketLeft"), { raw: 0x2f });
  assert.equal(keyTokenForCode("ControlLeft"), null);
  assert.equal(keyTokenForCode("MetaLeft"), null);
});

test("search matches labels, groups and aliases", () => {
  const numpad = find("Numpad 5");
  assert.ok(keyMatchesQuery(numpad, "numpad 5"));
  assert.ok(keyMatchesQuery(numpad, "keypad 5"));
  assert.ok(keyMatchesQuery(numpad, "kp5"));
  assert.ok(keyMatchesQuery(find("Numpad Enter"), "keypad enter"));
  assert.ok(keyMatchesQuery(find("F13"), "f13"));
  assert.ok(!keyMatchesQuery(find("Numpad 5"), "volume"));
  assert.equal(keyTokenLabel({ raw: 0x59 }), "Numpad 1");
  assert.equal(keyTokenLabel("arrow_up"), "↑");
  assert.equal(keyTokenLabel({ raw: 0x7e }), "HID 0x7e");
});
