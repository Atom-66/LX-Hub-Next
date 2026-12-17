# Stage 21 — GUI Macro Library, Recorder, Button Spy and Evdev/uinput Boundaries

## Scope and decisions

- Implement only the listed surface: macro CRUD, recording, Button Spy, macro binding, and permission/capability reporting.
- Do not add macro playback, a trigger state machine, input grabbing, or remapping of physical buttons. `once | repeat | toggle | sequence` is persisted and edited metadata for now. `MacroPlanner` is used to validate and expand saved definitions; `uinput` is only probed for access.
- Do not change `lxhub-core` macro types. The GUI owns the richer persisted model and adapts definitions to `lxhub-core::Macro` for `lxhub_daemon::macro_engine::MacroPlanner`.
- Keep low-level Linux knowledge in `lxhub-daemon`: extend its evdev module with reverse lookups and passive capture, and expose a non-mutating uinput access probe. The GUI composes these primitives into recorder and spy behavior instead of reimplementing input ABI details.
- Recording and spying read input devices passively without grabbing them. They run on a separate service/listener path from the HID++ worker, so unavailable or slow input devices cannot block normal device control.

## Backend

### 1. Reuse and extend the daemon input layer

- In `crates/lxhub-daemon/src/evdev.rs` (plus a small Linux-only capture submodule if that keeps the pure mappings separate):
  - Add reverse lookup from evdev key/button/relative codes to a `Key`/modifier and to a mouse action or standard physical button position. Reuse the existing forward tables rather than maintaining a second independent key table.
  - Add passive discovery/open of `/dev/input/event*` and reading of key transitions, wheel events and kernel timestamps. Discovery returns both usable devices and per-device failures, with permission denial distinguished from absence/other I/O errors. Support a stop signal/poll timeout so no reader thread is left blocking.
  - Expose raw decoded input plus reverse-mapping helpers; do not put GUI step or JSON types in the daemon crate. Unknown keys/buttons and relative axes remain representable so the GUI can ignore them without guessing.
- In `crates/lxhub-daemon/src/uinput.rs`, add a probe that checks whether `/dev/uinput` can be opened for writing without creating or destroying a virtual device. Reuse its existing error formatting. Actual `UinputDevice::create` is not called in this stage.
- Add focused daemon tests for reverse mappings and decoding synthetic records; no test should require real input devices.

### 2. Persisted macro model and store

Create a GUI macro module (and submodules as needed) with Tauri-independent types and storage:

- A persisted definition contains `id`, non-empty `name`, `mode` (`once`, `repeat`, `toggle`, `sequence`), and ordered steps. Step kinds are:
  - `key`: existing `KeyboardBinding` plus `delay_ms`;
  - `button`: an injectable mouse action (left/right/middle/back/forward and wheel directions) plus `delay_ms`;
  - `text`: a string plus `delay_ms`.
- `delay_ms` means the pause after that step and is bounded by `u16`. A text step types its characters in order and then waits once. Text is deliberately simple: printable US-layout ASCII plus tab/newline; other characters and unsupported key codes are rejected with a user-facing validation error rather than silently producing no events.
- Add a pure adapter that converts a definition to `lxhub_core::Macro`/`MacroEvent` (expanding text to keyboard actions), builds a `MacroPlanner` from all saved definitions, and plans the requested ID. Treat steps that plan to no events as validation errors. This reuses the daemon mapping/planner while preserving delays and gives the frontend actionable errors.
- Store `{ "version": 1, "macros": [...] }` as pretty JSON. Resolve the path as `$XDG_CONFIG_HOME/lx-hub/macros.json`, falling back to `$HOME/.config/lx-hub/macros.json`; accept an explicit directory in the store constructor so tests never touch the real home. Missing files load as an empty library. Save atomically via a temporary file in the same directory and rename, creating the directory when needed.
- Support create, update/rename, and delete. The service generates a stable ID only for a new draft and rejects collisions or saving over an unknown ID during update. A malformed/incompatible file is reported and left untouched; do not silently overwrite it. Deleting a macro does not rewrite device profiles, so the UI must warn that existing bindings can become dangling.

### 3. Macro service, recording and Button Spy

Add a dedicated macro service thread plus a listener thread, connected by channels:

- The service owns the loaded library, recording state, spy state and capability status. It is the only writer of `macros.json`. It never shares a lock or command queue with the HID++ worker.
- Capability probes run off the UI path and are re-run on an explicit list request. The published state includes input availability with a permission-specific message, uinput availability, whether recording/spy is active, and any load/service error. A failed probe is state, not a panic or a reason to disable saving/binding.
- Make device discovery, capture, and uinput probing injectable at the service/recorder boundary. Production uses the daemon primitives; tests substitute permission-denied/unavailable sources.
- The listener is started only when recording or spy is enabled and stops when neither remains. It is passive and does not suppress physical actions. Device hot-plug during an active session is out of scope; enabling re-discovers currently accessible devices. A mid-recording device failure stops capture gracefully and preserves committed steps.
- Recording conversion is a pure function over timestamped input so it can be tested with synthetic events:
  - A key press records one key binding with modifiers held at that moment. Modifier-only presses are not steps; chords become one binding. A mouse button records one button click; wheel ticks record scroll steps. Pointer motion and unmapped inputs are ignored and counted as skipped.
  - Commit press steps on release. On Stop, discard still-pending presses, finalize committed steps, and report the captured steps and skipped count to the UI as an unsaved new draft rather than overwriting an existing macro. Delays come from gaps between committed events and are assigned to the preceding step; the final delay is zero.
  - Stop is also available without clicking into LX-Hub: the listener treats the UI-documented reserved stop chord as control input, consumes it, and never records it. The on-screen Stop control sends its request on pointer-down so its pending mouse press can be discarded rather than becoming the last step.
- Button Spy emits press/release transitions only while enabled. Each event includes the raw code, a mapped 1-based standard mouse slot when known, and the physical button position. Do not guess a model-specific slot when the mapping is absent; the UI can still show the code but will not highlight an unrelated hotspot. Disabling spy clears held-button state.

### 4. IPC, view projection and binding

- Add a managed `MacroChannel` alongside `WorkerChannel`. `ipc.rs` exposes `list_macros`, `save_macro`, `delete_macro`, `start_macro_recording`, `stop_macro_recording`, and `set_button_spy_enabled`; handlers only enqueue owned commands and return promptly. The service publishes outcomes/errors as events and toasts, matching the existing fire-and-forget automation pattern.
- Add frontend-facing camelCase DTOs in `view.rs` for macro definitions/steps, capability status, recording state and captured drafts. Emit a `MacroState` snapshot after list/save/delete/status/recording changes, a `MacroCapture` result when recording finishes, and `ButtonSpy` transitions while enabled. Extend `UiEvent` and its tests without changing existing payload shapes.
- In `main.rs`, wire the service sender/state and an emitter that sends its `UiEvent`s over `lxhub://event`. Give the macro service a shutdown path from the same application-exit handling as the HID worker so its listener is stopped. Do not start capture during application startup.
- Add a `macro:<id>` branch to `actions::token_to_action` in `crates/lxhub-gui/src/actions.rs`; the existing assignment command then writes `ButtonAction::Macro(id)` to the chosen primary or G-Shift slot. Reject an empty ID. Keep the existing label fallback (`Macro: <id>`), and add token tests. Binding is independent of `/dev/input` and `/dev/uinput` access.

## Frontend

- Add a dedicated **Macros** page to navigation, page routing and the shared state/event reducer. Keep the existing dark hardware-studio palette and existing `Page`, `LeftPanel`, `Card`, `Segmented`, `Button` conventions. Add all new strings to both `locales/en.ts` and `locales/pl.ts`.
- Define matching TypeScript types for macro definitions, capability state, capture drafts and new events; add typed API wrappers. Store the library/status/spy-held buttons in shared state so listener events are not lost when the page is unmounted. Request a fresh list on entering the page.
- Page content:
  - Left panel: macro list with create, inline rename and guarded delete; selected macro mode selector; ordered step editor with add/remove and kind-specific controls for key binding, injectable mouse action, text, and millisecond delay. Capture one key/chord through a temporary key listener without colliding with the existing Assignments shortcut recorder.
  - Recording card: Record/Stop buttons with clear active state, skipped/error feedback, and a warning that global input may include sensitive text. Disable starting when input is unavailable and explain how to fix permissions; never disable ordinary editing because of this. On capture completion, open it as an unsaved draft that the user can edit and save.
  - Simple text-macro input that appends a text step (or starts a new text macro draft), using the same validation as save.
  - Binding card: when a device is connected, choose a physical button and primary/G-Shift layer (hide G-Shift when unsupported), then bind the selected saved macro through the existing assignment API with `macro:<id>`. Show success/error through the existing event/toast path. Do not require a saved macro to be selected merely to test the picker; only Submit/Bind requires it.
  - Button Spy card: toggle calls the backend; show unavailable/error text and clear local highlight on disable. While active, show a recording-friendly indicator.
- Stage: reuse `MouseSvg` with the active device's spots/buttons. Extend it with an optional pressed-button set that renders a distinct accent highlight while spy reports a press, without changing existing selection styling. If no device is connected, leave macro editing/recording usable and show the existing empty-stage treatment for binding and spy visualization.
- Show a persistent caution when the `/dev/uinput` probe fails. The message must say editing, recording and binding still work, while no run control exists in this stage. Do not offer privilege escalation or silently retry device creation.

## Validation

- Add unit tests covering: JSON round-trip of every mode and step kind including delays/text/modifiers; CRUD and stable IDs; missing, malformed and atomic-save behavior; planner/text expansion and rejected inputs; recorder chord, delay, wheel and ignored-event conversion; button-spy press/release mapping; action-token parsing; camelCase event serialization.
- Add service tests with fake input/capture/uinput providers that return permission-denied or unavailable results. Verify status reporting, no panic, intact library CRUD, successful binding-token production, and that neither failure path depends on the HID worker.
- Keep every existing and new test. Run `cargo test -p lxhub-gui`; also run `cargo test -p lxhub-daemon` because its evdev/uinput APIs gain scoped additions. Run `npm --prefix crates/lxhub-gui/frontend run build`.
- Do not touch `devices/*.toml` or add model-specific button mappings there. Do not implement button interception or macro execution as part of this stage.
