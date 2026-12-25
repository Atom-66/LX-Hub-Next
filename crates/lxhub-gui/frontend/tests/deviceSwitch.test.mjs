import assert from "node:assert/strict";
import test from "node:test";

import {
  deviceSwitchName,
  deviceThumbKind,
  deviceThumbnailUrl,
} from "../src/components/deviceSwitch.ts";

test("switcher names drop the vendor prefix and fall back to ids", () => {
  assert.equal(
    deviceSwitchName({ name: "Logitech G502 X", short: "g502x", path: "/dev/hidraw1" }),
    "G502 X",
  );
  assert.equal(
    deviceSwitchName({
      name: "Logitech G PRO X Gaming Headset",
      short: "g-pro-x-headset",
      path: "/dev/hidraw2",
    }),
    "G PRO X Gaming Headset",
  );
  assert.equal(
    deviceSwitchName({ name: "  ", short: "g305-lightspeed", path: "/dev/hidraw3" }),
    "g305-lightspeed",
  );
});

test("switcher categories map onto fallback icon families", () => {
  assert.equal(deviceThumbKind("mouse"), "mouse");
  assert.equal(deviceThumbKind("Headset"), "headset");
  assert.equal(deviceThumbKind("microphone"), "microphone");
  assert.equal(deviceThumbKind("keyboard"), "keyboard");
  assert.equal(deviceThumbKind(""), "device");
  assert.equal(deviceThumbKind("unknown"), "device");
});

test("switcher thumbnails require a non-empty photo url", () => {
  assert.equal(deviceThumbnailUrl({ photoUrl: "lxasset://localhost/g502x/front.png" }), "lxasset://localhost/g502x/front.png");
  assert.equal(deviceThumbnailUrl({ photoUrl: null }), null);
  assert.equal(deviceThumbnailUrl({ photoUrl: "   " }), null);
});
