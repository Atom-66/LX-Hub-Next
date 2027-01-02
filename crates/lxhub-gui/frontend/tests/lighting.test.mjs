import assert from "node:assert/strict";
import test from "node:test";

import {
  ALL_EFFECT_KINDS,
  DEFAULT_ZONE_SETTING,
  UNLIT_COLOR,
  defaultZoneSettings,
  hsv,
  isAnimatedEffect,
  rgbCss,
  supportedEffectsFor,
  zoneLight,
  zoneSettingsFromSnapshot,
} from "../src/components/lighting.ts";

test("default zone settings produce one independent static zone per RGB zone", () => {
  const zones = defaultZoneSettings(8);
  assert.equal(zones.length, 8);
  assert.equal(zones[0].effect, DEFAULT_ZONE_SETTING.effect);
  zones[0].color.r = 1;
  assert.equal(zones[1].color.r, 34, "zone settings must not share colour objects");
});

test("only breathing, cycle and wave animate", () => {
  assert.equal(isAnimatedEffect(0), false);
  assert.equal(isAnimatedEffect(1), false);
  assert.equal(isAnimatedEffect(2), true);
  assert.equal(isAnimatedEffect(3), true);
  assert.equal(isAnimatedEffect(4), true);
});

test("off, zero brightness and static effects render the expected light", () => {
  const off = zoneLight({ ...DEFAULT_ZONE_SETTING, effect: 0 }, 0, 1, 0);
  assert.deepEqual(off.rgb, UNLIT_COLOR);
  assert.equal(off.glow, 0);

  const dark = zoneLight({ ...DEFAULT_ZONE_SETTING, brightness: 0 }, 0, 1, 0);
  assert.deepEqual(dark.rgb, UNLIT_COLOR);

  const half = zoneLight({ ...DEFAULT_ZONE_SETTING, color: { r: 200, g: 100, b: 50 }, brightness: 50 }, 0, 1, 0);
  assert.deepEqual(half.rgb, { r: 100, g: 50, b: 25 });
  assert.ok(half.glow > 0);
});

test("breathing oscillates with the configured period", () => {
  const setting = { ...DEFAULT_ZONE_SETTING, effect: 2, period: 2000 };
  const start = zoneLight(setting, 0, 1, 0);
  const mid = zoneLight(setting, 0, 1, 1000);
  const wrap = zoneLight(setting, 0, 1, 2000);
  assert.deepEqual(start.rgb, { r: 7, g: 42, b: 48 }, "breathing starts dim, not black");
  assert.ok(mid.rgb.r > start.rgb.r * 2, "breathing peaks at half the period");
  assert.deepEqual(wrap.rgb, start.rgb, "breathing repeats every period");
});

test("cycle rotates hue over time", () => {
  const setting = { ...DEFAULT_ZONE_SETTING, effect: 3, period: 4000 };
  const a = zoneLight(setting, 0, 4, 0);
  const b = zoneLight(setting, 0, 4, 1000);
  assert.notDeepEqual(a.rgb, b.rgb);
  assert.deepEqual(zoneLight(setting, 0, 4, 4000).rgb, a.rgb);
});

test("wave offsets the hue along the zone index", () => {
  const setting = { ...DEFAULT_ZONE_SETTING, effect: 4, period: 4000 };
  const first = zoneLight(setting, 0, 8, 0);
  const second = zoneLight(setting, 1, 8, 0);
  const later = zoneLight(setting, 0, 8, 3500);
  assert.notDeepEqual(first.rgb, second.rgb, "neighbouring zones must differ");
  assert.deepEqual(second.rgb, later.rgb, "the wave finishes one zone later every 1/8 period");
  assert.equal(zoneLight(setting, 0, 8, 4000).rgb.r, first.rgb.r);
});

test("hsv and css helpers clamp to the RGB range", () => {
  assert.deepEqual(hsv(0, 1, 1), { r: 255, g: 0, b: 0 });
  assert.deepEqual(hsv(120, 1, 1), { r: 0, g: 255, b: 0 });
  assert.deepEqual(hsv(240, 1, 1), { r: 0, g: 0, b: 255 });
  assert.equal(rgbCss({ r: 300, g: -5, b: 12.6 }), "rgb(255, 0, 13)");
});

test("snapshot lighting restores saved zone settings after restart", () => {
  const lighting = [
    { effect: 4, color: { r: 10, g: 20, b: 30 }, brightness: 60, period: 1500, supportedEffects: [0, 1, 4] },
    { effect: 0, color: { r: 1, g: 2, b: 3 }, brightness: 100, period: 4000, supportedEffects: [0, 1] },
  ];
  const zones = zoneSettingsFromSnapshot(2, lighting);
  assert.deepEqual(zones, [
    { effect: 4, color: { r: 10, g: 20, b: 30 }, brightness: 60, period: 1500 },
    { effect: 0, color: { r: 1, g: 2, b: 3 }, brightness: 100, period: 4000 },
  ]);
  // Mismatched counts or missing data fall back to defaults.
  assert.equal(zoneSettingsFromSnapshot(3, lighting), null);
  assert.equal(zoneSettingsFromSnapshot(2, []), null);
  assert.equal(zoneSettingsFromSnapshot(2, undefined), null);
  // Returned colour objects are independent copies.
  zones[0].color.r = 255;
  assert.equal(lighting[0].color.r, 10);
});

test("supported effects come from the zone advertisement with safe fallback", () => {
  const lighting = [{ supportedEffects: [0, 1, 2] }, { supportedEffects: [] }];
  assert.deepEqual(supportedEffectsFor(lighting, 0), [0, 1, 2]);
  assert.deepEqual(supportedEffectsFor(lighting, 1), ALL_EFFECT_KINDS);
  assert.deepEqual(supportedEffectsFor(lighting, 5), ALL_EFFECT_KINDS);
  assert.deepEqual(supportedEffectsFor(undefined, 0), ALL_EFFECT_KINDS);
});
