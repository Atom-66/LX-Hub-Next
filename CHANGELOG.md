# Changelog

All notable changes to LX-Hub-Next are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.19.2] - 2027-01-02

### Fixed

- **Macro assignment no longer doubles cursor sensitivity on the G502 X** —
  assigning a macro activated the trigger listener, which used `EVIOCGRAB` on
  every Logitech `/dev/input/event*` node (including the physical mouse
  pointer) and created a virtual proxy device that always declared
  `EV_KEY + EV_REL + INPUT_PROP_POINTER`. KWin/libinput therefore stopped
  seeing the physical mouse with its per-device acceleration profile and
  treated the virtual pointer as a new mouse with the default adaptive profile,
  making the cursor move roughly twice as fast at unchanged HID++ DPI. The
  trigger listener now checks each node's real capabilities (`EVIOCGBIT` /
  `EVIOCGPROP`): pointer nodes (`EV_REL` or `INPUT_PROP_POINTER`) are never
  grabbed, and a node is grabbed only when its `EV_KEY` bitmap can emit one of
  the active trigger marker keys. The trigger proxy is created as a
  keyboard-only uinput device (`EV_KEY`, no relative axes and no
  `INPUT_PROP_POINTER`), so KWin classifies it as a keyboard while the
  physical pointer keeps its own settings. Non-marker keys (including media
  keys) from the grabbed keyboard node are still forwarded, marker triggers
  are still detected, and no DPI logic or HID++ `0x2201`/`0x8100` handling was
  changed.

### Tests

- Real G502 X byte-level regression fixture (sector `0x0002` header
  `01 02 00 20 03 b0 04 40 06 60 09 80 0c` with 800/1200/1600/2400/3200
  stages and the second capture `01 01 00 b8 0b b8 0b` with 3000 DPI stages;
  `0x2201` replies for 800/1600 and 3000/1600): macro assignment on DPI Up
  writes the `80 02 00 71` marker over `90 03 00 00`, performs the
  `Host → Onboard` reload with `setCurrentProfile(0, 2)`, keeps the DPI
  header and sensor DPI (800 or 3000) with default 1600 unchanged, and makes
  no `0x2202` requests on a G502 X that does not advertise that feature.
- Listener regression tests with a pointer node (`EV_REL + EV_KEY`, no marker
  bits) and a keyboard node carrying a marker bit: the pointer never reaches
  the grab callback, only the keyboard node is grabbed, the proxy kind
  declares `EV_KEY` only (no `EV_REL`, no `INPUT_PROP_POINTER`), marker press
  and release still report triggers, and regular/media keys and `EV_SYN` are
  forwarded while a keyboard-only proxy rejects relative axes.

## [0.19.1] - 2027-01-02

### Fixed

- **Onboard profile migration no longer discards the user catalog** —
  `migrate_profile_to_writable` always wrote a single-entry directory
  (`{sector 1, enabled}`). Editing DPI or a button while a ROM profile was
  active, or while the active user sector was unreadable, erased every other
  profile entry; on a factory-fresh mouse only one slot survived. Migration now
  keeps a valid user directory intact and writes the ROM copy into the first
  free (or unreadable) slot, or into the active slot only when all slots are
  full. On a fresh mouse every available factory slot is copied into the user
  sectors with a sealed CRC-16 directory, so all slots remain available.
- **Old `ensure_writable` gate blocked profile operations on a fresh mouse** —
  delete, copy, import and activation now go through `prepare_writable_profile`
  (with the captured runtime DPI), so they migrate automatically instead of
  failing with "read-only factory profile".
- **Full readback verification for every onboard write** — profile writes now
  read the sector back and compare buttons, the complete DPI ladder and active
  stage, profile name, polling rate and lighting record (plus CRC). Directory
  writes read sector `0x0000` back and validate CRC-16, the `ffff 0000`
  terminator, entry count/values, allowed sectors, duplicate sectors and the
  enabled-profile invariant. Errors name the exact field, format, sector, slot
  and HID++ error; the snapshot is not updated and the previous valid sector or
  directory is restored when verification fails.
- **Transactional profile + directory writes** — create, init, restore and
  migration write all profile sectors first, verify each one, then write and
  verify the directory; any failure restores the previously valid sectors and
  directory. `manage.rs` now rejects invalid directories before encoding or
  writing them.

### Tests

- Unit tests for directory validation (duplicate/out-of-range/reserved sectors,
  disabled-only directories, CRC and terminator checks, builder rejection).
- PTY wire tests: fresh format-4 and format-5 mice with five factory slots keep
  every slot after the first edit; an existing user directory with a selected
  ROM profile (bank 1) keeps all entries; migration prefers the first free slot;
  forced DPI/name/button/polling-rate/lighting/directory readback mismatches
  return detailed errors without changing the snapshot or directory and restore
  the previous sector; delete, copy and import work on a fresh mouse.

## [0.19.0] - 2027-01-02

### Added

- **HID++ 0x8040 BrightnessControl** — new `BrightnessControl` feature handler
  (`getInfo`, `getBrightness`, `setBrightness`, `getIllumination`,
  `setIllumination`) with min/max/steps parsing and percentage mapping. Devices
  that expose 0x8040 now apply lighting brightness through the hardware
  (verified by readback) and send unscaled RGB colours; devices without the
  feature keep scaling the RGB colour as before. The snapshot, UI and the
  Lighting pages show the real hardware brightness path instead of claiming
  HID++ has no brightness control.
- **Complete HID++ 0x1982 Backlight2 configuration** — read-modify-write of the
  full configuration preserving unknown option bits and all four fade-out
  timers, automatic/manual mode switching (freezing the displayed level when
  leaving automatic mode), battery power saving and fade-out timers (5-second
  units, up to two hours), strict feature-version 3 gating for levels and
  timers, capability checks before any write, and readback verification for
  every change. Backlight-only keyboards with no RGB zones now have working
  brightness and mode controls, and the keyboard Lighting page exposes mode
  (Auto/Manual), power saving and timer selectors in English and Polish.
- **0x8071 power-mode wire commands** — device facade helpers for
  `getPowerModeConfig`/`setPowerModeConfig`, `getPowerMode`/`setPowerMode` and
  `shutdown`, with wire-level PTY coverage.
- **HID++ 0x0003 DeviceInformation** — unit ID reads used by the RGB control
  lease so devices are distinguished on a shared route (receiver slot swap or
  two units on one direct route).

### Changed

- **0x8071 lease is bound to the device unit ID** — every claim records the
  0x0003 unit ID; a release after a different device answers on the route is
  skipped without touching the new device, a write after a swap claims control
  fresh for the new unit, and `setSwControl` replies must echo the requested
  flags (a mismatched echo restores the previous flags and leaves no lease).
  Failed claims/effect writes roll back the flags they took.
- **Multi-zone effect pacing** — live automation frames, clear frames and
  multi-zone restore loops pace writes by 8 ms so controllers do not drop
  closely spaced reports. Documented that 0x8070 volatile `setZoneEffect`
  overrides effects without requiring the version-1 `getSwControl` /
  `setSwControl` arbitration pair.

### Tests

- Unit tests for DeviceInformation (unit ID, absent feature, short reply),
  BrightnessControl (split steps field, wire round-trip, percentage mapping),
  Backlight2 (mode/option/timer read-modify-write, unknown bits and fourth
  duration preserved, version-3 and capability rejection, readback mismatch),
  and `RgbEffects.setSwControl` echo validation.
- PTY wire tests: release skipped after a receiver/unit swap, mid-session swap
  re-claims control for the new unit, echo mismatch rollback with no stale
  lease, 3-zone live-frame pacing and full-power effect bits, 0x8071 power-mode
  config/mode/shutdown commands, backlight v3 modes/options/timers without RGB
  with restart readback, backlight v2 rejection and ignored-level readback,
  and 0x8040 hardware brightness driving lighting + persistence across restart
  + readback mismatch.
- Frontend helper tests for backlight mode classification, timer choices and
  duration formatting (`31` Node tests total).

## [0.18.1] - 2027-01-02

### Fixed

- **Restart after an update no longer opens two windows / loses the mouse** —
  `AppHandle::restart()` spawned the new binary before the old process released
  `/dev/hidraw*` and then called `exit(0)` from inside the webview IPC callback.
  The new version could not open the exclusive hidraw handle ("No mouse
  connected"), and shutdown could deadlock because a worker-thread tray tooltip
  update (`TrayIcon::set_tooltip` uses `run_on_main_thread_blocking`) was waiting
  for the main thread while the main thread waited to join the worker. "Restart
  now" (and rollback restart) now uses a coordinated handoff: the replacement is
  launched with the internal `--wait-for-pid <pid>` flag, the old process then
  stops its worker and macro threads (closing hidraw/uinput/PipeWire resources)
  and leaves through the normal event loop exit. If the replacement cannot be
  spawned, the running instance keeps its resources and shows a toast.
- **Tray tooltip updates are scheduled on the main thread** instead of calling
  the blocking tray setter from the HID++ worker thread, so shutdown/restart can
  always join the worker.
- **Single-instance lock and focus handover** — `lxhub-gui` takes an exclusive
  `flock` on `lxhub-gui.lock` and listens on a `lxhub-gui.sock` focus socket in
  `$XDG_RUNTIME_DIR/lx-hub` (fallback `$XDG_CONFIG_HOME/lx-hub`). A second launch
  focuses the running window (restoring it from the tray) and exits without
  creating a second window or opening the device; the update replacement waits
  for the previous PID to exit before acquiring the lock. The "Restart now"
  button ignores repeated clicks while a restart is in flight.
- **Regression tests** — new `instance` unit tests cover lock exclusivity and
  release, focus forwarding (including a request arriving before the handler is
  registered), zombie-aware PID waiting, `--wait-for-pid` argument handover,
  restart handoff ordering (replacement launched before the exclusive device is
  released; failed launch keeps the old resources) and a cross-process test where
  the replacement waits for the old PID before taking the fake device handle.

## [0.18.0] - 2027-01-02

### Added

- **Complete per-key keyboard lighting (HID++ 0x8081)** —
  `PerKeyIllumination` now implements the full 0x8081 wrapper: `getInfo`
  presence discovery over all three 14-byte bitfield pages (reported zones are
  exposed in the snapshot and the UI instead of a free-form key ID),
  chunked `setRgbZonesSingleValue` (13 zone IDs per request), the individual,
  consecutive, delta and range setters, and `frameEnd` with the
  `[persistence, frame_hi/lo, next_hi/lo]` layout. Replies are length- and
  echo-checked, and HID++ `Busy` (0x08) replies retry with 30/60/90 ms
  backoff.
- **0x8071-framed per-key writes** — when the keyboard also exposes
  `RgbEffects` (0x8071), session writes claim `ALL_CLUSTERS` software control,
  set a volatile Static base colour on every cluster that advertises it, pace
  frames by 8 ms, replay the per-key frame once after a fresh claim, and
  release control on session drop/disconnect.
- **Legacy 0x8080 fallback** — older keyboards exposing only `PerKeyLighting`
  (0x8080) stream the 64-byte raw report-`0x12` key frames (14 entries each),
  fence asynchronous frame errors with an IRoot ping, and commit with the
  function-5 frame end. G213 is declared as a legacy per-key keyboard.
- **Per-key colour persistence** — `lighting.json` (version 2) stores per-key
  colours per model/zone and restores them on startup, reconnect and resume.

### Changed

- Keyboard Lighting UI selects the key/zone from the device-reported list
  (or the whole-keyboard fallback) instead of a manual 1–254 number, and
  per-key colours are saved with the global Save bar (no local Apply button).
  Polish and English strings updated.

### Tests

- Unit tests for presence bitfields across pages, >13 zone chunking, echo
  mismatch/short replies, Busy retry timing, frameEnd encoding, raw 0x8080
  frame layout and rejected-frame abort.
- PTY wire tests for 0x8081 presence discovery, chunking, 0x8071 claim/Static
  base/release, Busy retry, echo rejection and restart restore; 0x8080 raw
  stream, commit and rejected frame; plus store persistence restart tests and
  a Node test for the UI per-key helper.


## [0.17.1] - 2027-01-02

### Fixed

- **HID++ 0x2201 AdjustableDpi protocol corrections** — `getSensorDpiList`
  validates the sensor echo in byte 0 (a reply for a different sensor is now
  rejected), expands ranges from the previous value with the step and keeps an
  off-grid endpoint (for example step 400 ending at 1500 yields 500, 900, 1300
  and 1500), rejects range markers in the endpoint position and malformed
  range entries, and returns a sorted, deduplicated list. A full response
  without the `0x0000` terminator is accepted.
- **Versioned default DPI** — `0x2201 getSensorDpi` only reads the default DPI
  from feature version 1 onward; version 0 replies contain only the sensor
  echo and current DPI, and a zero or omitted default field means "not
  reported". `SensorDpi::default` is now optional (`Option<u16>`), `0x2202`
  maps a zero default-X to the same state, and the CLI reports `default DPI
  not reported` instead of a misleading `0` DPI.
- **0x2202 consistency** — `getSensorDpiList` sorts and deduplicates its values
  and rejects range markers in a literal list; range parsing keeps rejecting
  markers without a start, zero steps, missing or marker-valued endpoints, and
  inverted ranges.

### Tests

- Unit tests for sensor echo mismatch, off-grid range endpoints, malformed
  markers/endpoints, full lists without a terminator, `sensor_dpi` on feature
  versions 0/1 and zero/missing defaults, and 0x2202 range expansion.
- PTY wire test for 0x2201 list/read/set, rounding to the reported DPI grid,
  and DPI/stage preservation after `assign_action` on DPI Up and DPI Shift.

## [0.17.0] - 2027-01-02

### Added

- **Bluetooth udev rules** — `udev/70-lx-hub.rules` now covers Logitech HID
  devices paired over Bluetooth in addition to USB/receivers. Bluetooth HID
  nodes attach through the `uhid` virtual bus (no USB parent, no logind seat),
  so the generated rules match the vendor-scoped HID kernel name
  `KERNELS=="*:046D:*"` for `hidraw*` and `event*` (mouse `ID_INPUT_MOUSE` and
  the keyboard/consumer collection `ID_INPUT_KEYBOARD` used for macro trigger
  markers). Permissions remain active-seat `uaccess` only — no `GROUP="input"`
  and no `usermod`. Regenerated via `gen_udev`; parity, CI and package checks
  assert the Bluetooth entries.
- **Suspend/resume recovery** — the worker listens for logind
  `PrepareForSleep(false)` on the system bus (zbus) and independently detects
  wall-clock vs monotonic clock gaps after wake. On resume it closes and reopens
  the active HID++ session (USB, receiver slot or Bluetooth), refreshes the
  snapshot and battery, re-applies saved per-zone lighting via `init_lighting`
  and forces the automation runtime to resend live lighting frames and profile
  rules. No more permanent "HID timeout" requiring an app restart.
- **Reopen on transport errors** — a timeout, I/O error or busy handle during a
  session operation now closes the session, reopens the same device and retries
  the operation once before reporting failure.
- **Udev hotplug wake-up** — a `NETLINK_KOBJECT_UEVENT` monitor wakes discovery
  promptly on HID/input add/remove events and receiver slot changes (debounced
  150 ms), without duplicating sessions; the regular 2 s discovery poll stays as
  the fallback when logind or kernel uevents are unavailable.

### Tests

- udev generator/parity tests for the three Bluetooth rules and PID/vendor
  scoping; isolated private-`dbus-daemon` logind signal test; clock-gap and
  signal mapping unit tests; PTY-backed worker resume test verifying reopen,
  refreshed snapshot and re-applied saved lighting; PTY timeout reopen/retry
  test; hotplug uevent parsing tests; automation resume republish test.

## [0.16.2] - 2027-01-02

### Fixed

- **DPI no longer jumps (~2x) after a macro or binding write on Logitech G502
  X** — button-binding writes preserve the profile's stored default-slot byte
  (`default_dpi_stage`) and keep the live 0-based slot (`active_dpi_stage`)
  selected after the reload via `0x8100 setCurrentDpiIndex`, confirmed by the
  sensor read-back. If `getCurrentDpiIndex` (function 11) is rejected by the
  firmware, the live sensor DPI identifies the matching slot. The reload hops
  to another enabled profile and back, or uses the `Host → Onboard` round trip
  when only one profile is enabled. The stored DPI ladder and default-slot
  byte are left untouched unless the sensor reports a temporary live value
  that differs from the active slot.
- `0x2201 setSensorDpi` now sends a long (`0x11`) report, which wired G502 X
  v2 firmware requires (a short report is rejected with HID++ `0x02` invalid
  argument); all multi-byte DPI values remain big-endian.
- `set_active_stage` no longer moves the profile's default DPI slot; it selects
  the 0-based runtime slot and follows the sensor read-back.
- `set_dpi` and `edit_stage_dpi` keep the live slot selected and leave the
  default-slot byte unchanged. Onboard-profile read-back now verifies the full
  13-byte DPI header (default slot, DPI-shift slot, five little-endian stages)
  against the encoded sector.
- Single-profile reload coverage: `Host → Onboard` bounce and missing
  `getCurrentDpiIndex` both preserve 800 DPI on the real G502 X five-stage
  ladder (800/1200/1600/2400/3200, default slot 2).

### Added

- Wire tests for the single-profile bounce path, missing function 11,
  default-slot preservation, the per-slot emulator behaviour of
  `setCurrentDpiIndex`, and the long `0x2201` request layout.
- `RUST_LOG=debug` diagnostics log every TX/RX report with feature index,
  function, software id and byte count, plus `0x2201`, `0x2202`, `0x8100`,
  `dpi` and `assign_binding` summaries for checkups on physical hardware.

### Changed

- Removed inaccurate third-party source-code attributions from `NOTICE.md`,
  source file headers, `README.md` and historical changelog entries. The
  protocol implementations are original clean-room code based on public HID++
  facts and hardware captures; `NOTICE.md` states that no third-party source
  code is copied and keeps the MX Master 3S photo credit and asset-mirror
  provenance.

## [0.16.1] - 2027-01-02

### Fixed

- **DPI jumping (~2x) after assigning a macro on Logitech G502 X** — binding a
  button captured the live sensor DPI and stage, but reloading the onboard
  profile through a `Host → Onboard` bounce restored the profile's stored
  default stage; when the live stage differed (for example the mouse's DPI
  button had moved from 1600 to 800) the mouse came back at the default value
  (800 → 1600 = 2x). Macro and binding writes now persist the live stage index
  and DPI into the active `0x8100` profile sector, verify them on read-back,
  and reload by re-selecting the active profile (hopping to another enabled
  profile and back when available, otherwise the host round trip). The active
  stage is then restored with `0x8100 setCurrentDpiIndex` and confirmed
  against the sensor read-back; devices that refuse a temporary `0x2202` write
  in onboard mode no longer fail or drift.
- **Onboard DPI changes (Sensitivity → Save)** now write the value into the
  current `getCurrentDpiIndex` stage and apply it through the profile reload,
  matching G HUB/libratbag instead of issuing a temporary `0x2201`/`0x2202`
  write that some G502 X firmwares reject (HID++ `0x05`) or discard on the
  next profile switch. `setActiveStage` also updates the in-memory profile
  default marker so a later write cannot revert the stage.
- **Protocol-accurate DPI and onboard frames** — `0x2201`/`0x2202` and
  `0x8100` accessor functions are now sent as short (`0x10`) requests, long
  functions (`0x2202 fn6`, `0x8100 fn5/6/7`) stay long (`0x11`); `0x2202
  getSensorDpiParameters` requires a long reply, echoes sensor 0, rejects
  unsupported LOD values and sends `dpi_y = 0` / `lod = 0` when the capability
  bits are absent. Hardware-captured G502 X LIGHTSPEED response bytes are
  replayed in unit tests.
- **Raw HID++ frame diagnostics** — running the app or CLI with
  `RUST_LOG=debug` prints every TX/RX report as raw hex to stderr, plus
  `0x2202`, `0x8100`, `dpi` and `assign_binding` summary lines (including the
  encoded DPI header/stages), so a physical G502 X can be verified frame by
  frame without a USB sniffer.

## [0.16.0] - 2027-01-02

### Changed

- Reworked the **Macros** tab layout so binding controls live next to the
  mouse preview instead of the macro editor. `Assign to button` moved from the
  left column into the **Selected macro** card directly below the mouse stage,
  alongside the selected macro name and target button (`Clicker → DPI Up`),
  the Primary/G-Shift selector, the physical button grid and the `Unbind`
  action. The left panel now only lists and edits macro steps.
- Assigning a macro is now one click. `Assign to button` saves pending edits
  to the edited or newly created macro, writes the binding to
  `macro-bindings.json` and applies it on the device through the new combined
  `save_macro_and_assign` command; the dirty state is cleared (the global
  `Save` button and status no longer stay unsaved) and a short
  `Assigned and saved` / `Przypisano i zapisano` confirmation is shown while
  the top status flashes `Saved`. Unbinding a macro also applies immediately.
  Manual `Save` / `Discard changes` remain available for macro edits.
- The `Assign to button` control stays visible at standard window heights
  without scrolling the left panel; the mouse preview is compacted to give the
  binding card room, and the selected-macro card keeps the action at its top.

### Added

- Localized the `Assigned and saved` confirmation in Polish
  (`Przypisano i zapisano`) and translated the one-step assignment hint.

## [0.15.0] - 2027-01-02

### Added

- Support for Logitech LIGHTSPEED, Unifying, Nano and Bolt wireless receivers.
  Pairing registers are read through HID++ 1.0 RAP (`0x02` pairing count,
  `0xB5` pairing/name records for Unifying/LIGHTSPEED and `0x50`/`0x60`
  sub-registers for Bolt), every paired slot is pinged for liveness and each
  online slot becomes its own device entry
  (`receiver:<hidraw-path>:<slot>`) addressed with its HID++ device index
  `1..=6`. Descriptor resolution uses the slot's HID++ device name, the
  snapshot reports `connection = "receiver"`, and DPI, profiles, RGB, battery
  and other features work independently per slot. Offline or sleeping slots
  use short timeouts and are skipped so they never block discovery or the
  remaining slots. Direct USB/Bluetooth devices keep using device index `0xFF`.
- Unit tests for the Unifying/Bolt pairing record parsers and slot-name
  chunking, `ConnectionType::from_device_index` slot/wired mapping, worker
  switcher expansion with offline-slot filtering, and a PTY receiver emulator
  wire test covering two slots (online/offline), discovery, per-slot session
  opening, DPI read/write isolation and bounded offline-slot probing.
- Receiver register layout follows the public HID++ 1.0 Unifying receiver
  specification.

## [0.14.3] - 2027-01-02

### Fixed

- Assigning a software macro (or any button binding) no longer changes the
  current DPI on Logitech G502 X. The binding write path previously encoded the
  active onboard profile sector with the old DPI stages and then bounced the
  mouse `Host → Onboard` + `setCurrentProfile`, so firmware applied the stale
  active stage and the sensor DPI changed. Binding writes now read the live
  sensor DPI and `getCurrentDpiIndex()`, merge them into the profile sector
  before encoding, and restore plus verify the exact DPI and stage index after
  the onboard reload (including during a fresh factory→user profile migration).
- DPI changes now support `0x2202 ExtendedAdjustableDpi` when a mouse exposes
  only that feature (the G502 X exposes `0x2202`, not `0x2201`). Supported DPI
  is read from the device range pages (G502 X: 100–44000 with stepped ranges
  such as 1000–2000 in steps of 10 and 20000–32000 in steps of 125), requests
  are rounded to real sensor steps, writes use sensor index 0 with big-endian
  X/Y DPI and preserved lift-off distance, and every write is confirmed by a
  read-back with one retry.
- Confirmed DPI is persisted into the active onboard DPI stage and
  `setCurrentDpiIndex`, so it survives profile switches and restarts. Macro
  bindings on `DPI Up` / `DPI Down` / `DPI Shift` store only the reserved
  keyboard trigger marker and fully replace the native DPI action.
- Added wire/PTY regression tests covering `0x2202` range parsing, DPI
  rounding, big-endian parameter writes, read-back confirmation, onboard
  sector persistence, and macro assignment preserving 3000 DPI on the G502 X
  format-4 emulator, plus an `0x2201` wire test.

## [0.14.2] - 2027-01-02

### Fixed

- Assigning a software macro to a physical button on writable
  onboard-profile mice no longer fails with
  `the mouse did not store the requested button bindings`. Readback
  verification now compares the stored profile with the encoded onboard
  representation: a macro slot is stored as its reserved keyboard trigger
  marker (for example `80 02 00 71` = F22 on G502 X **DPI Up**, button 10,
  Primary layer) instead of comparing a `Macro` action against the decoded
  keyboard binding. Trigger marker keys use the canonical HID key
  representation (`F13`–`F24`, `Insert`/`Home`/`PageUp`/`Delete`) so markers
  round-trip byte-for-byte through onboard decoding and orphaned markers are
  recognised correctly.
- Onboard write and readback failures now report concrete diagnostic data
  both in the error returned to the UI and on stderr: profile format, sector,
  profile slot, HID++ error code (for example `HID++ error 0x04` from
  `0x8100`), and for every mismatching button the layer plus the requested
  and stored four-byte values.
- `udev/70-lx-hub.rules` now also grants active-seat `uaccess` to the
  keyboard/consumer input collection (`ENV{ID_INPUT_KEYBOARD}=="1"`) of the
  supported Logitech mice, in addition to the mouse collection
  (`ENV{ID_INPUT_MOUSE}=="1"`). G-series mice expose the reserved macro
  trigger markers through that separate evdev node, so the on-demand macro
  listener can grab and swallow them without manual `input` group access.

### Added

- G502 X format-4 PTY emulator regression tests for assigning a macro to
  `DPI Up` (button 10): marker write `80 02 00 71`, readback verification,
  persisted macro binding with the previous `DPI Up` action, exact rejected
  value diagnostics when the firmware rewrites the slot, and HID++ error
  code/sector reporting when the write is rejected.

## [0.14.1] - 2027-01-02

### Fixed

- The published `website/install.sh` is now synchronized with the root
  `install.sh`, so the AppImage fallback installed by
  `https://lxhub.atomcode.pl/install.sh` installs the packaged
  `70-lx-hub.rules` (`uaccess`, no `GROUP="input"`) and removes/reloads it on
  uninstall like the source installer.
- CI now validates shell syntax for both installers, requires
  `install.sh`/`website/install.sh` to be byte-identical, and asserts the
  generated udev rule grants `uaccess`, includes `static_node=uinput` and
  `ID_INPUT_MOUSE`, has no `GROUP="input"`, and that no installer, doc or UI
  locale contains the removed manual `usermod -aG input` instruction.

## [0.14.0] - 2027-01-02

### Changed

- **Basic mouse support and button assignments no longer touch evdev or
  uinput.** Opening the device, DPI/polling rate, lighting, onboard profiles
  and HID++ button assignments (onboard profile writes or `0x1b04` runtime
  remapping) use only `hidraw`/HID++. The macro service no longer probes
  `/dev/input/event*` or `/dev/uinput` at startup or when listing/opening the
  Macros page; those optional nodes are probed and the listener/proxy is
  started only on demand for recording, Button Spy, macro trigger playback or
  a macro test.
- **Udev rules require no `input` group membership.** `udev/70-lx-hub.rules`
  now grants active-seat `uaccess` only (no `GROUP="input"`, `MODE="0660"` or
  `OWNER` fallback), scopes `event*` to `ID_INPUT_MOUSE=="1"`, adds
  `OPTIONS+="static_node=uinput"` for the optional virtual device, and is
  installed automatically by `.deb`/`.rpm`, Arch `PKGBUILD`, AUR `PKGBUILD`,
  `scripts/install-garuda.sh` and `install.sh` (including the AppImage
  fallback). Package post-install scripts reload udev automatically.
- **Macros page idle by default.** The Playback engine badge reads
  `Idle`/`Bezczynna` with no permission warning when no software macro is
  active; Record and Button Spy attempt optional access on demand and show a
  clear optional-input message (no manual `usermod`/input-group instructions)
  if it is unavailable.

### Added

- Regression test proving startup, command listing and empty trigger sync do
  not invoke the optional input/uinput probes, and that probing happens only
  when software-macro input is requested.
- Release workflow checks that AppImage, `.deb`, `.rpm` and Arch packages
  contain the `uaccess` udev rule with no `GROUP="input"` and that package
  post-install scripts reload udev.

## [0.13.0] - 2027-01-02

### Added

- **ColorLedEffects (0x8070), RgbEffects (0x8071) and Backlight2 (0x1982)
  protocol models based on the public HID++ layouts.** The HID++
  layer now decodes per-cluster effect tables (including waveform effects with
  duration/intensity/waveform parameters and colour clusters with location and
  persistence info), RGB software-control state (`get/setSoftwareControl`,
  per-cluster control and event flags), keyboard backlight configuration
  (levels, options, current level, OOB durations, mode/effect enums, permanent
  vs temporary writes) and the client records root-reported feature versions
  so version-gated features such as Backlight2 (v3) are only used when the
  device advertises them.
- **RGB lighting engine with hardware-advertised effects and safe fallbacks.**
  On connect LX-Hub-Next discovers each device's real zones and effect slots,
  claims `RgbEffects` software control only for the active session (preserving
  other control flags), emits only effect modes the device advertises, maps
  requested modes to the device's effect table (FixedColor, PulsingBreathing,
  Cycling, Wave/PulsingBreathingWaveform, Disabled with FixedColor-black
  fallback), folds brightness into the RGB colour, and releases software
  control when the session ends. Unsupported effects or out-of-range zones are
  rejected before any HID++ frame is sent, and 0x8070 writes use
  `setZoneEffect` with volatile persistence; per-key static RGB (0x8081) keys
  are skipped rather than written for sentinel zone IDs.
- **Per-device lighting persistence and restore after restart.** Zone effect,
  colour, brightness and animation period are saved per device model
  (`$XDG_CONFIG_HOME/lx-hub/lighting.json`, atomic write, versioned schema) when
  Save is pressed (via the real session or the demo backend), restored into the
  UI on startup and re-applied to hardware for devices with RGB zones; an
  `Off` state persists and is re-applied on restart without losing the saved
  colour for re-enabling.
- **Keyboard backlight brightness over HID++ 0x1982** (replacing the previous
  misuse of 0x8070 NV-config functions) with level/percentage mapping, option
  preservation, and capability gating so the keyboard UI hides the brightness
  control when the device does not advertise software brightness.
- **UI support for advertised effects and restored state:** effect buttons that
  the selected zone's hardware does not support are disabled with a localized
  tooltip, the lighting store seeds zone editors from the snapshot (restart
  restore), and the keyboard lighting page saves unscaled colour + brightness
  and shows the 0x1982 backlight card only when supported.
- End-to-end PTY wire tests for 0x8071, 0x8070 and 0x1982 covering colour,
  brightness folding, mode changes, period bytes, unsupported-effect and
  out-of-range-zone no-op errors, software-control claim/release, brightness
  writes and off/restore cycles across simulated app restarts, plus frontend
  tests for snapshot restoration and supported-effect fallback.

### Changed

- `apply_lighting` now takes brightness separately and applies it to the colour
  in one place, stores the unscaled colour in saved settings, clamps effect
  kinds to 0–4 and brightness to 0–100, and reports errors for absent zones and
  unsupported effects.
- Demo mode persists and restores lighting settings and handles keyboard
  brightness commands so the UI workflow can be tested without hardware.

### Fixed

- Mouse and keyboard lighting no longer emits invalid effect indices (fixed
  effect IDs are resolved through the device's advertised table instead of
  assumed slots), no longer uses 0x8070 NV-config functions for brightness, and
  reports unsupported zone/mode requests instead of failing silently or
  sending malformed frames.

## [0.12.3] - 2027-01-02

### Fixed

- **Mouse button assignments now apply to the physical device (Primary and
  G-Shift).** Onboard profile writes were accepted by the host but ignored by
  the mouse for three separate reasons: the profile directory in sector
  `0x0000` was written without its trailing CRC-16/CCITT-FALSE checksum or
  `FFFF 0000` terminator (firmware rejects the directory and falls back to the
  read-only ROM profiles); a fresh mouse whose user directory was blank could
  never leave the read-only factory profile, so every edit was refused; and the
  write path never selected onboard mode or performed the host→onboard profile
  reload that makes the firmware apply a changed sector. The directory encoder
  now seals the sector, the active profile is copied into a writable user
  profile automatically on the first edit, every button write is read back and
  verified, and a host→onboard mode round trip plus `setCurrentProfile`
  reloads the table immediately.
- Format 5 (G502 X PLUS) can now be auto-initialized like formats 2–4, new
  profiles inherit the current profile's bindings instead of leaving clicks
  dead, `Restore default profiles` copies the device's own factory profile
  bindings, and a generic default profile always maps left/right/middle click
  so no profile can leave the pointer buttons unusable. The final flash write
  chunk is padded with erased-flash `0xFF` bytes instead of zeros.
- Added HID++ ReprogControlsV4 (`0x1b04`) support: control-table enumeration
  with CIDs, task IDs, capability
  flags (mouse, function key, hotkey, reprogrammable, divertable, persistently
  divertable, virtual, raw XY, force raw XY, analytics, raw wheel), reporting
  state (`getCidReporting` / `setCidReporting`, divert/persist/remap/raw-XY
  bits), capability/reset functions, and decoding of diverted-button, raw-XY,
  analytics and raw-wheel notifications. Mice without writable onboard memory
  can remap supported mouse/media actions through `setCidReporting`. New
  `lxhub controls` command prints the control table and reporting state, and
  diagnostics report the feature and control rows.

### Added

- Linux PTY-backed HID++ wire tests exercise the real `HidrawTransport`
  framing path: onboard directory CRC/terminator validation, migration from a
  blank user directory, Primary and G-Shift key writes, readback verification,
  mode reload sequence, factory default restore, and 0x1b04 enumeration and
  remapping.

## [0.12.2] - 2027-01-02

### Fixed

- Hardened macro trigger and recorder capture against self-triggering: the
  shared evdev capture filter now rejects LX-Hub-Next virtual `uinput` devices
  by three independent signals — device name prefix, non-Logitech
  vendor/product ID (`0x1209:0x4c58`) read via `EVIOCGID`, and the sysfs
  `/devices/virtual/input/` path — so injected macro events can never be read
  back as physical triggers even if a virtual device is renamed or its name
  lookup is unavailable.
- Added regression coverage for virtual input identity matching across name,
  vendor/product and sysfs inputs, complementing the existing LMB click,
  No Repeat default, repeat safety limit, kill-switch and release-on-stop
  tests.

## [0.12.1] - 2027-01-02

### Fixed

- Macro deletion toasts are localized in Polish, including the unbound-button
  count (`Usunięto makro i odpięto je od N przypisań przycisków`) and binding
  cleanup failures, instead of falling back to English worker messages.
- Deleting a macro when `~/.config/lx-hub/macro-bindings.json` is unreadable or
  corrupt now preserves the damaged file as
  `macro-bindings.json.corrupt-<timestamp>` and writes a clean empty bindings
  table, so stale button bindings for the deleted macro can never survive a
  restart. The UI toast reports the backup path.
- Frontend unit tests can import the device-message translator directly
  (`allowImportingTsExtensions`).

## [0.12.0] - 2027-01-02

### Added

- **Manual save workflow across the whole app.** A shared toolbar beneath the
  top bar on every screen shows **All changes saved** / **Unsaved changes** /
  **Saved**, with **Save** and **Discard changes** buttons that activate as soon
  as a screen has pending edits. Saving applies the staged configuration to the
  device/backend, persists local settings and macros, shows a **Saved**
  confirmation toast and returns the toolbar to its inactive state; discarding
  restores the last committed state.
- Staged manual-save support for Sensitivity/DPI (DPI value, report rate,
  SmartShift, wheel mode, DPI stages), Assignments (actions and keyboard
  shortcuts), Macros (editor draft and macro button bindings), Lighting/RGB
  (mouse zones and keyboard zone/per-key controls), Profiles (create, delete,
  copy, import, initialize, restore defaults/backup), Automation (background
  toggle, live lighting, GSI and rule form), Equalizer, Microphone, Game Mode
  and global Settings (language, autostart, desktop notifications).
- Unsaved-changes confirmation dialog with **Save**, **Discard changes** and
  **Cancel** when switching tabs, switching devices, activating another
  profile or closing the application window with pending edits. Window close
  requests from the compositor are now intercepted and routed through the
  frontend guard before hiding to the tray or exiting.

### Fixed

- Configuration edits previously applied immediately without a consistent
  saved/unsaved signal; some screens had local-only drafts while others wrote
  directly to the device. All screens now share one dirty-state/save/discard
  model.

## [0.11.2] - 2027-01-02

### Added

- **Reliable macro deletion in the UI and backend.** Every row in **Saved
  macros** now has a visible red **Delete** button (including legacy and
  damaged entries). Deletion immediately stops playback, persists the removal
  to `~/.config/lx-hub/macros.json`, removes every matching entry from
  `macro-bindings.json`, and clears the trigger list so the macro cannot return
  after restart.
- Deleting a macro that is bound on **Primary** or **G-Shift** automatically
  unbinds matching buttons and restores the previous hardware action (or
  disables the slot when none was recorded), with a toast reporting how many
  button assignments were unbound. Orphaned macro actions and reserved trigger
  markers without a backing binding are also sanitized to **Disabled** when a
  profile is loaded.
- Both config loaders now tolerate individual malformed/incomplete entries:
  damaged macro entries are recovered with their valid parts and listed with a
  **Damaged** badge plus diagnostic tooltip, without locking the library or
  blocking saving/deleting other macros; malformed binding entries are skipped
  and cleaned on the next save.

### Fixed

- Macro deletion previously only worked from the selected editor card, could
  be blocked by a single corrupted entry locking the whole library, left stale
  entries in `macro-bindings.json` and stale trigger markers on the mouse, and
  restored the macro after restart.

## [0.11.1] - 2027-01-02

### Fixed

- **Critical macro loop (`LMB` click spam).** Repeating macros could click the
  left mouse button indefinitely and flood the desktop with windows. The
  repeating modes (`Repeat While Holding`, `Toggle`, `Sequence`) had no hard
  iteration/duration cap and only enforced a 10 ms cycle delay when every step
  delay was zero; the trigger listener also rebuilt all grabbed input devices
  and the uinput proxy every second, dropping release events so a
  `Repeat While Holding` macro could stay "held" forever after a rebuild.
  Repeating modes now enforce a 50 ms minimum start-to-start interval and stop
  automatically after 600 iterations or 60 s, the listener only rebuilds when
  the trigger set or physical device topology actually changes, and virtual
  `uinput` devices are excluded from the trigger listener and recorder by
  non-Logitech vendor id (`0x1209:0x4c58`), `LX-Hub-Next` name prefix and
  `/sys/devices/virtual/input` path so a macro can never trigger itself.
- **Pointer button safety.** `BTN_LEFT` (`0x110`), `BTN_RIGHT` (`0x111`) and
  `BTN_MIDDLE` (`0x112`) clicks are emitted as an explicit
  `DOWN → 15 ms hold → UP` sequence; every pressed key/button is tracked and
  receives its `KEY_UP`/`BTN_UP` on stop, release, error, toggle stop, safety
  limit or shutdown. New macros default to **No Repeat** (including when a
  serialized definition omits the mode).

### Added

- **Emergency Kill-Switch.** A global `Ctrl+Alt+Shift+F12` shortcut (Tauri
  global shortcut plus an evdev chord fallback) and visible **Stop macros**
  buttons in the top bar, the Macros playback card and the tray menu
  immediately stop every active macro and release all held virtual
  keys/buttons.
- **Clean shutdown and lifecycle stops.** SIGINT, SIGTERM, `atexit`, app
  exit, profile/trigger changes, macro edit/delete, macro library changes and
  device disconnect all stop playback and release virtual keys. A shutdown
  cleanup registry runs the same idempotent cleanup for signal and atexit
  paths.

## [0.11.0] - 2027-01-02

### Added

- **Buttons** now has a direct keyboard key picker with search, category filters
  (alphanumeric, full numpad, modifiers, function keys, navigation/editing,
  punctuation, media/system) and Ctrl/Shift/Alt/Super modifier toggles, so
  shortcuts such as `Ctrl + Numpad Enter` can be assigned without recording.
  The current binding is shown explicitly with a one-click **Clear** action,
  and the selected key/modifier state is highlighted. Recording remains an
  optional alternative.
- The picker covers the complete Numpad (`0–9`, `+`, `-`, `*`, `/`, `Enter`,
  `.`, `=`, `Num Lock`), punctuation keys, F1–F24, navigation/editing keys and
  basic media/system keys.
- Demo mode persists button profiles in `$XDG_CONFIG_HOME/lx-hub/demo-profiles.json`
  so assignments survive restarts without physical hardware.

### Fixed

- Numpad and punctuation keys are mapped to distinct raw HID usages and
  Linux keypad key codes (`KP_0`–`KP_9`, `KP_Enter`, `KP_Add`, `KP_Subtract`,
  `KP_Multiply`, `KP_Divide`, `KP_Decimal`) in both onboard profiles and uinput
  output instead of collapsing onto top-row digits or plain Enter. This applies
  to recorded and directly selected shortcuts on both Primary and G-Shift
  layers, and the UI labels use the `Numpad …` naming.

## [0.10.0] - 2027-01-01

### Added

- Macro playback engine: saved macros now execute for real through a dedicated
  playback thread that creates a virtual Linux input device via `/dev/uinput`
  and emits key down/up, shortcut, mouse button, scroll, delay and text events.
  All four Logitech G HUB-style modes are supported: **No Repeat**, **Repeat
  While Holding**, **Toggle** and **Sequence** (On Press / While Held / On
  Release phases).
- Physical button trigger path: binding a macro writes a reserved keyboard
  marker into the onboard profile, the input listener grabs the matching
  Logitech `/dev/input/event*` node, swallows the marker and forwards all other
  input through a virtual proxy device so the mouse keeps working and a macro
  that emits the same button can never create an input feedback loop.
- Persistent macro-to-button bindings stored in
  `$XDG_CONFIG_HOME/lx-hub/macro-bindings.json` per model, profile slot, button
  and Primary/G-Shift layer. Unbinding restores the previous hardware action
  instead of leaving a dead button.
- Rebuilt macro editor and recorder: explicit Key Tap / Key Down / Key Up /
  Mouse Button / Scroll / Delay / Text steps, step reordering and removal, key
  combination capture, inline delay editing, delay cleanup, live recording with
  either real recorded delays or a fixed delay, and inline validation before
  saving.
- The **Macro binding** card now offers a themed physical-button picker for
  Primary and G-Shift, shows the currently assigned macro or hardware action,
  supports assigning, replacing and unbinding, and highlights Button Spy
  presses. Playback readiness and concrete `/dev/input`/`/dev/uinput`
  permission problems are shown in the Macros page; the generated udev rule now
  covers `event*` nodes for supported devices and marks `uinput` with `uaccess`.

### Fixed

- Macro keys outside the original limited set (Insert/Delete/Home/End/Page
  Up/Page Down/Pause/Print Screen, keypad keys, F13–F24 and nav/editing keys)
  are now mapped from HID usages to Linux evdev codes, and the virtual uinput
  device declares the full key range, so recorded shortcuts and sequences
  actually replay correctly.
- Input capture ignores LX-Hub-Next's own virtual devices and the macro
  playback device, preventing recording/Button Spy feedback loops.
- Existing macro libraries remain compatible: legacy step kinds still load,
  legacy sequence macros use their steps as the On Press phase, and unknown
  libraries remain untouched when malformed.

## [0.9.2] - 2026-12-26

### Fixed

- The KDE Plasma system tray entry now sets the StatusNotifierItem `Title` to
  `LX Hub` and `Id` to `lx-hub`. Previously only the tooltip text was set, so
  Plasma showed the icon without the application name beside it and the
  tooltip had an empty title.

## [0.9.1] - 2026-12-25

### Fixed

- The PipeWire equalizer virtual sink (`lxhub_eq_sink_*`) no longer hijacks
  playback when another output such as VIRO Plus is selected as the system
  default sink. Playback streams are routed through the filter chain only while
  the selected Logitech output is the current system default; switching the
  default output immediately tears down the `pw-cli` filter-chain helper,
  removes the virtual sink and moves active streams back to the new default
  output. The virtual sink is created with `priority.session = 0` so
  WirePlumber never promotes it as default.
- The Equalizer page has an explicit on/off toggle (`set_eq_enabled`, persisted
  across restarts). Turning it off terminates the `pw-cli` helper, removes the
  virtual sink and returns every active stream to the current system default
  output; enabling it restores the graph when the Logitech output is default.

## [0.9.0] - 2026-12-25

### Changed

- The top-bar device switcher is now a row of larger, clearly highlighted
  cards: each shows a product thumbnail on the left of the device name
  (G502 X, G PRO X Gaming Headset, …) with a centered `object-contain` image
  and friendly model names instead of raw model ids.
- Missing or unreadable product photos fall back to a clean category icon
  (mouse, headset, microphone, keyboard or generic device) instead of an empty
  tile or broken image.
- `LXHUB_DEMO_DEVICES=a,b` exposes multiple virtual demo devices in the
  switcher for hardware-less previews; selecting a card switches the full demo
  snapshot (including headset audio surfaces).

## [0.8.6] - 2026-12-25

### Fixed

- Switching from an active headset to a mouse in LX Hub no longer stalls with
  `HID timeout` and long waiting: the previous HID++ handle is released
  immediately before the next node is opened, in-flight reads are cancelled via
  a shared device-switch epoch (polling in 25 ms slices), the per-read timeout
  is bounded to 500 ms, and transient timeouts/busy openings are retried with
  short 50/150 ms backoff before an error is shown.
- Device switch and operation errors now name the device, hidraw path and
  failed operation (e.g. `Logitech G502 X PLUS (hidraw6): HID++ handshake
  failed: HID++ request timed out (feature index 0, function 0)`), with Polish
  translations.

## [0.8.5] - 2026-12-24

### Changed

- Reorganized the sidebar tabs so each has a single role: **Devices** is now
  **Settings** (Language, Startup and Desktop notifications on the left; the
  software update checker and G HUB device-visual asset import on the right),
  the raw device report moved to **Diagnostics**, and **About** keeps only
  static application metadata (logo, tagline, version, license, website and
  repository links).

## [0.8.4] - 2026-12-23

### Fixed

- Automatic updates now cover apps installed with the one-command
  `curl … | install.sh` installer:
  - Arch/Garuda package installs (`lx-hub-next-*.pkg.tar.zst` registered in
    `/var/lib/pacman/local`) are detected as native Arch packages instead of
    being misclassified as AUR (`yay -S lxhub-git`).
  - Official native packages (Arch pacman, Debian/Ubuntu apt, Fedora dnf) are
    downloaded from the selected GitHub Release, verified against the release
    SHA-256 checksum and package-format magic (zstd/ar/rpm), then installed
    through `pkexec` and the system package manager; failures (including
    cancelled authorization) show a clear error with the exact manual command,
    and success shows the restart prompt. Progress is emitted in the UI and
    logged to `update.log`.
  - `install.sh --purge` also removes the new `~/.config/autostart/lxhub.desktop`
    entry on uninstall.
- Persisted and restored the equalizer Preamp mode and manual dB value exactly
  across restarts: a Manual setting of `-6.0 dB` is saved in
  `profiles/<device>-audio-eq-state.json`, applied verbatim in the PipeWire
  `eq_preamp` filter node on startup (never overwritten by Auto-Preamp), and the
  Equalizer page restores Auto/Manual state after restart.
- "Start LX-Hub-Next at login" now uses `~/.config/autostart/lxhub.desktop`,
  reads the real filesystem state each time Settings opens, and migrates or
  removes the legacy `pl.atomicmc.lxhub.desktop` entry on enable/disable.
- Removed duplicated information in the Devices and About tabs: the Software
  updates card now lives only on About, About shows one copy of the application
  metadata (including website and repository) instead of repeating name,
  version and app id in the hero, and the duplicated "Current version" line was
  removed.

### Added

- Unit tests for Preamp Manual persistence (state JSON + restored PipeWire
  filter-chain args), native package detection/selection/download/install
  invocation and error reporting, and autostart entry creation, legacy
  migration and removal.

## [0.8.3] - 2026-12-23

### Fixed

- Eliminated layout shift (0 px) on the Equalizer page while dragging band and
  preamp sliders, toggling Auto/Manual preamp mode and switching presets:
  - The page header status/profile pills and the "Unsaved changes" badge now
    occupy fixed slots (the badge reserves its space while hidden), so the
    header no longer grows or wraps when a drag starts, a preset is selected or
    the active curve changes.
  - The Preamp row keeps a constant height and column widths: the Auto/Manual
    toggle, the preamp dB readout and the right-hand slot (explanatory note or
    manual slider) no longer reflow the chart card.
  - All dB readouts (band labels, preamp values, chart ticks) use
    `tabular-nums` inside fixed-width containers; the mode hint below the band
    sliders reserves the height of its longest message.
  - The EQ page, sidebar and stage scroll containers use
    `scrollbar-gutter: stable`, preventing horizontal shifts when a vertical
    scrollbar appears or disappears.
  - The profile toolbar reserves the "Unsaved changes" badge height so the
    sidebar list keeps its position.
- Equalizer engine now runs continuously and independently of the selected UI
  device or tab: switching from a headset to a mouse/keyboard (or another
  non-audio device) and back parks the live audio controller in the worker
  instead of dropping it, so the active PipeWire `filter-chain`, preset, band
  gains and Preamp mode stay loaded without reset or reload. Live EQ state
  (gains, Auto/Manual preamp) is persisted to `profiles/<device>-eq-state.json`
  and restored on startup in the background even when a non-audio device is
  shown first; the Equalizer page draft only resyncs on real device/curve
  changes instead of on every unrelated snapshot.

### Added
- Full Polish (`pl/`) website translation with PL/EN language switcher, `hreflang` metadata, localized legal page, and persistent language preference.

## [0.8.2] - 2026-12-23

### Fixed

- Eliminated digital clipping and resonant shelf overshoot in the PipeWire
  equalizer (`libpipewire-module-filter-chain`):
  - Prepended a zero-phase broadband preamp stage (`eq_preamp`, `bq_highshelf`
    at `0.0 Hz`) updated atomically with all band gains in one `pw-cli` `Props`
    call.
  - Added automatic headroom compensation (auto-preamp, enabled by default)
    that evaluates the combined serial biquad peak across 20 Hz–20 kHz at both
    44.1 kHz and 48 kHz so boosted curves and built-in presets stay at or below
    `0.0 dBFS`.
  - Fixed `bq_lowshelf` / `bq_highshelf` Q-factor from `1.00` to `0.7071`
    (`1 / sqrt(2)`, maximally flat Butterworth shelf matching PipeWire's
    `BIQUAD_DEFAULT_Q`), removing unintended resonant peaks and aligning the
    DSP graph with the UI frequency-response chart.
  - Refined built-in presets (`Bass`, `Voice`, `FPS`) for cleaner, more natural
    tonal balance without excessive overlapping boosts.
  - Added `target.object` alongside `node.target` in `playback.props` for
    WirePlumber 0.5+ / PipeWire 1.x compatibility.
- Added a Preamp control bar (Auto / Manual toggle + `-24..+12 dB` slider) on
  the Equalizer page and updated the live frequency-response chart to plot the
  actual preamp-compensated output curve alongside a dashed reference of the
  uncompensated band shape.

## [0.8.1] - 2026-12-22

### Fixed

- AppImage updates now download into a hidden `.part` file beside the running
  AppImage instead of the system temporary directory, so the final replacement
  is an atomic same-filesystem rename and no longer fails with
  `Invalid cross-device link (os error 18)` when `/tmp` is on another mount.
- Added a regression test and verified update check, install, backup, rollback,
  invalid-signature rejection and interrupted downloads against the headless
  updater with a mock release server.

## [0.8.0] - 2026-12-22

### Added

- Live PipeWire equalizer graph loaded into the running PipeWire daemon with
  `pw-cli load-module` (no user PipeWire configuration files are overwritten),
  with live band gain updates through `pw-cli set-param` while audio is
  playing.
- Automatic stream routing from the selected physical playback sink into the
  equalizer and back, with loop protection so LX-Hub-Next's own virtual nodes
  are never selected as the physical device.
- Real-time frequency-response chart on the Equalizer page with logarithmic
  20 Hz–20 kHz axis, ±12 dB scale, live curve preview while dragging bands,
  selected-band highlight and dB/frequency readouts.
- Automatic update system: startup and periodic GitHub Releases checks,
  stable/prerelease channels, discreet update banner, Settings update card
  with release notes, download/install progress, cancellation, restart and
  rollback. AppImage installs use the signed Tauri updater flow; package
  manager installs are reported with the correct package-manager instructions
  and never self-install over the system manager.
- Update preferences (`autoCheck`, `autoDownload`, `autoInstall`, `channel`)
  persisted atomically in `$XDG_CONFIG_HOME/lx-hub/updates.json`, plus
  headless `--update-check`, `--update-install`, `--update-rollback`,
  `--update-settings-get` and `--update-settings-set` commands.
- Release pipeline publishes signed `latest.json` and AppImage `.sig` updater
  artifacts alongside deb, rpm, AppImage, source archive, checksums and the
  existing Ed25519-signed `SHA256SUMS.txt`.
- Demo mode supports audio descriptors and drives the real PipeWire-backed
  audio controller for hardware-less UI verification.

### Changed

- Equalizer page redesigned around the curve: compact profile column,
  playback and routing cards, central chart and five-band slider bank, with
  reduced empty space, flatter surfaces, clearer contrast and responsive
  side-by-side/stacked layouts.
- Microphone page uses the same responsive layout with gain, sidetone,
  auto-sleep and mute controls and the shared playback/routing cards.
- Profile management shows custom-only actions only for custom profiles and
  distinguishes "Reset profile" from "Restore all presets".
- Playback mute switch is labelled and output volume, microphone gain/mute
  and node selection are verified against real PipeWire nodes.
- Audio device matching accepts all USB product IDs declared by a model
  descriptor, while guarding against ambiguous or unrelated Logitech devices.

### Fixed

- Fixed the equalizer startup failure (`filter-chain exited during startup`,
  exit status 254) caused by invalid filter-chain configuration: the graph is
  now generated with real `builtin` biquad filters (`bq_lowshelf`,
  `bq_peaking`, `bq_highshelf`), serial links between stages and explicit
  playback sink targets, then validated and loaded into the existing daemon.
- Flat curves bypass the filter chain and remove the virtual sink instead of
  leaving an inactive graph around.
- Graph teardown on flat curve, device disconnect, session close and app exit
  removes the virtual sink without duplicating nodes on repeated updates.
- Disconnect/reconnect and app restart restore the selected sink, profile
  curve and live graph automatically; EQ and profile changes persist without
  restarting the application.
- Audio unit tests now cover every supported headset/microphone descriptor,
  profile persistence, real PipeWire lifecycle (create, live gain update,
  duplicate check, flat teardown, unplug/replug, restart restore, volume/mute
  and microphone mixer controls) and UI curve math.

## [0.7.0] - 2026-12-22

### Added

- Verified one-command Linux installer served at
  `https://lxhub.atomcode.pl/install.sh` with SHA-256 and Ed25519 signature
  verification, native package selection, safe upgrade, `--uninstall` and
  `--purge`.

## [0.6.2] - 2026-12-22

### Fixed

- Compile device descriptors into release binaries and restore package
  release bundling.