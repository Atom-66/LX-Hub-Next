import assert from "node:assert/strict";
import test from "node:test";

import {
  eqCurvePoints,
  eqResponseDb,
  formatFrequency,
  parseBandFrequency,
} from "../src/components/eqCurve.ts";

const FIVE = ["80", "240", "750", "2200", "6600"];
const TEN = ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

test("band labels parse into centre frequencies", () => {
  assert.equal(parseBandFrequency("80"), 80);
  assert.equal(parseBandFrequency("2200"), 2200);
  assert.equal(parseBandFrequency("16k"), 16000);
  assert.equal(parseBandFrequency("bogus"), 1000);
  assert.equal(formatFrequency(6600), "6.6k");
  assert.equal(formatFrequency(240), "240");
});

test("flat curve is exactly 0 dB across the spectrum", () => {
  for (const freq of [20, 80, 500, 1000, 6600, 20000]) {
    assert.ok(Math.abs(eqResponseDb(FIVE, [0, 0, 0, 0, 0], freq)) < 1e-9);
  }
  for (const point of eqCurvePoints(FIVE, [0, 0, 0, 0, 0], 64)) {
    assert.equal(point.db, 0);
  }
});

test("a boosted peaking band rises at its centre and cut lowers it", () => {
  const boosted = eqResponseDb(FIVE, [0, 12, 0, 0, 0], 240);
  const cut = eqResponseDb(FIVE, [0, -12, 0, 0, 0], 240);
  assert.ok(boosted > 11 && boosted <= 12, `boost ${boosted}`);
  assert.ok(cut < -11 && cut >= -12, `cut ${cut}`);
  // Far away from the band the response is much smaller.
  assert.ok(eqResponseDb(FIVE, [0, 12, 0, 0, 0], 6600) < 1);
});

test("low and high shelf bands shape the extremes", () => {
  assert.ok(eqResponseDb(FIVE, [12, 0, 0, 0, 0], 30) > 10);
  assert.ok(eqResponseDb(FIVE, [0, 0, 0, 0, 12], 16000) > 10);
  assert.ok(eqResponseDb(TEN, [0, 0, 0, 0, 0, 12, 0, 0, 0, 0], 1000) > 10);
});

test("response clamps to the supported +/-12 dB range", () => {
  const allBoosted = eqResponseDb(
    FIVE,
    [12, 12, 12, 12, 12],
    1000,
  );
  assert.ok(allBoosted <= 12 && allBoosted >= -12);
  assert.equal(eqCurvePoints(FIVE, [12, 12, 12, 12, 12], 32).length, 32);
});
