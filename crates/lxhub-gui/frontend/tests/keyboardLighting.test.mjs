import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_PER_KEY_COLOR,
  backlightDurationOptions,
  backlightModeIsAutomatic,
  formatBacklightDuration,
  perKeyColorByZone,
  perKeyColorFor,
  resolvePerKeyZone,
} from "../src/keyboardLighting.ts";

test("saved per-key colours map by zone and fall back to cyan", () => {
  const entries = [
    { zone: 4, color: { r: 1, g: 2, b: 3 } },
    { zone: 17, color: { r: 9, g: 8, b: 7 } },
  ];
  const map = perKeyColorByZone(entries);
  assert.deepEqual(map[4], { r: 1, g: 2, b: 3 });
  assert.deepEqual(map[17], { r: 9, g: 8, b: 7 });
  assert.deepEqual(perKeyColorFor(entries, 17), { r: 9, g: 8, b: 7 });
  assert.deepEqual(perKeyColorFor(entries, 5), DEFAULT_PER_KEY_COLOR);
});

test("zone selection only accepts reported zones", () => {
  assert.equal(resolvePerKeyZone([], 4), null);
  assert.equal(resolvePerKeyZone([0], 0), 0);
  assert.equal(resolvePerKeyZone([4, 12, 17], 12), 12);
  assert.equal(resolvePerKeyZone([4, 12, 17], 99), 4);
  assert.equal(resolvePerKeyZone([4, 12, 17]), 4);
});

test("backlight mode helpers classify automatic, temporary and manual states", () => {
  assert.equal(backlightModeIsAutomatic(0), false);
  assert.equal(backlightModeIsAutomatic(1), true);
  assert.equal(backlightModeIsAutomatic(2), true);
  assert.equal(backlightModeIsAutomatic(3), false);
});

test("backlight timer choices keep a stored custom duration and format minutes", () => {
  assert.deepEqual(backlightDurationOptions(30), [5, 10, 15, 30, 60, 120, 300]);
  assert.deepEqual(backlightDurationOptions(45), [5, 10, 15, 30, 45, 60, 120, 300]);
  assert.deepEqual(backlightDurationOptions(0), [5, 10, 15, 30, 60, 120, 300]);
  assert.equal(formatBacklightDuration(15), "15 s");
  assert.equal(formatBacklightDuration(60), "1 min");
  assert.equal(formatBacklightDuration(90), "90 s");
});
