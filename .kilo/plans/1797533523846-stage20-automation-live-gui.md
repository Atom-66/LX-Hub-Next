# Stage 20 — Wire `lxhub-daemon` into `lxhub-gui`

## Goal

Make the existing daemon engines run inside the GUI process: background automation lifecycle, persisted settings/rules, live lighting output, a Valve GSI listener, and a non-blocking Automation page. Keep all device I/O on the existing worker thread and leave optional host features gracefully unavailable rather than fatal.

## Design decisions

- **Do not wrap the whole `Daemon` struct.** Its registry/rules are fixed at construction and it has no access to the live HID++ `Session`. Reuse its public engines and models directly: `LightingEngine`, `LiveEffect`, `AppMatcher` matching/specificity, `GsiServer`, `GsiSummary`, `CommandSampler`, `GsiConfig`. No changes to `crates/lxhub-daemon`.
- **GUI-owned rule model.** `WindowRule` has no id, enabled flag, or lighting target, so the UI needs a thin `AutomationRule` type. It embeds `lxhub_daemon::AppMatcher` and targets either a profile slot or a live lighting mode. Runtime matching uses the daemon matcher methods and daemon specificity ordering (highest specificity wins, earlier declaration wins ties).
- **Config location.** Persist `automation.json` in the existing LX-Hub config directory (`audio::config_dir()` semantics: `LXHUB_CONFIG_DIR`, else `$XDG_CONFIG_HOME/lx-hub`, else `$HOME/.config/lx-hub`). Save atomically (temp file + rename). Missing file means defaults; a corrupt file reports an error and continues with defaults instead of panicking.
- **Thread ownership.**
  - The automation thread owns rules, timing, sampler execution, the lighting engine, and derived status. It never touches HID++.
  - The existing worker thread remains the only owner of `Session` and applies rule-selected profiles and RGB frames.
  - `GsiServer` gets its own listener thread because `serve` blocks until stopped; its 50 ms stop loop is joined when GSI is disabled or the worker exits.
  - Automation-to-worker requests travel as internal `Command` values. Status is emitted as events. High-rate lighting frames use one coalesced “latest frame” slot so a slow device cannot build a backlog.
- **Live lighting modes.** Frontend modes are `off | screen | audio | wave | dpi | game`. Map them to daemon effects as follows: Off→`Off`, Screen→`ScreenSample`, Audio→`AudioSample`, Wave→`Wave { period_ms: 4000 }`, DPI→`DpiColor`, Game→the existing `Static(color)` effect driven by GSI health (alive green, wounded amber, dead/zero health red, neutral cyan when no GSI state). A lighting rule temporarily overrides the global mode while matched and restores it when it stops matching.
- **Honest context limits.** There is no compositor/window dependency in the tree. GSI supplies the current game name as window-title context and GSI health drives Game lighting; process/Steam-ID matching only runs when a context source supplies those fields. Otherwise status says context is unavailable and rules do not fabricate a match. A short GSI staleness timeout clears the active game when payloads stop.
- **Optional features degrade individually.** GSI bind failure degrades only GSI (error in status, rest of automation keeps running). Missing sampler tools or no compositor info produce a warning/status and no lighting writes, not a panic or worker stall. Startup never opens `/dev/uinput`; macro/uinput runtime none availability is not required for automation to run.

## Persisted model (`crates/lxhub-gui/src/automation.rs`)

`AutomationSettings` (serde defaults):
- `enabled: bool`
- `live_lighting: LiveLightingMode`
- `gsi: lxhub_daemon::GsiConfig` (defaults to disabled, `127.0.0.1:3000`; port remains file-configurable)
- `rules: Vec<AutomationRule>` where a rule has `id`, `enabled`, `name`, `matcher: AppMatcher`, and `target: Profile { slot } | Lighting { mode }`.

Operations: load/save, `list_rules`, `save_rule` (create when id is empty, update in place otherwise, reject an empty matcher, preserve declaration order), `delete_rule`, master enabled toggle, live-mode setter, GSI toggle. Runtime checks slots against the connected device rather than rejecting offline configuration. IDs use a deterministic local counter derived from existing IDs; no new dependency.

## Implementation tasks

1. **Automation module and tests — `crates/lxhub-gui/src/automation.rs`**
   - Implement settings persistence, CRUD/validation, mode-to-effect mapping, rule resolution adapter, GSI listener controller, sampler selection, status snapshot type, and a managed controller/thread wrapper.
   - Expose explicit start/stop/update methods; disabled automation creates no threads. Make bind address/port and fake clock/sampler injectable for tests.
   - Keep screen/audio capture on the automation thread, only while the matching mode is active; failures update status and do not stop the loop. Coalesce/drop stale frames rather than accumulating work.
   - Track active rule, active game, live mode, GSI listening/error, context availability, sampler warning, and whether an RGB target is available.

2. **Worker lifecycle and device actions — `messages.rs`, `worker.rs`, `session_ops.rs`**
   - Add owned automation commands/events and `AutomationStatus` to `messages.rs`; add internal command variants for status, frame-ready, and profile activation requests.
   - Add a small `Session` helper that applies a live frame by writing per-zone static colors through the existing lighting path, suppressing per-frame toasts and user-facing errors. Only call it for RGB-capable connected sessions.
   - Have `Worker` construct/load the controller, start it on launch when enabled, forward device RGB/slot/DPI changes on open/close/snapshot updates, and handle automation action requests on the worker thread with coalesced latest-frame application.
   - Route new public commands to the controller. On disable, restore the global live mode/stop driving zones as appropriate. On `Shutdown` and channel close, stop the GSI thread and join the automation thread before the worker exits; do this even if the controller failed to start.
   - Do not block device controls while automation is sampling or GSI is reconnecting.

3. **IPC and event projection — `ipc.rs`, `view.rs`, `main.rs`**
   - Add non-blocking command handlers: `get_automation_state`, `set_automation_enabled`, `list_rules`, `save_rule`, `delete_rule`, `set_live_lighting_mode`, `set_gsi_enabled`. They forward to the worker and publish state through events; `get_automation_state`/`list_rules` request a fresh publication so a late WebView listener still receives state.
   - Register all handlers in `main.rs`.
   - Add `UiEvent::Automation(AutomationView)` with camelCase rule/status DTOs and project `Event::Automation`. Keep `SnapshotView` device-only; the frontend combines automation state with the current snapshot for RGB capability.
   - Return clear validation errors as existing error strings/toasts, not panics.

4. **Backend tests — GUI crate**
   - Config: default when missing, round-trip persistence, corrupt-file recovery/report, atomic overwrite.
   - Rules: add/update/toggle/delete, generated/explicit IDs, empty-trigger rejection, declaration order, profile/lighting resolution and specificity/tie behavior.
   - Runtime: disabled startup has no running threads; enabled start/stop is clean and idempotent; GSI port collision degrades only GSI; stop joins the listener; mode mapping includes Game fallback; no RGB/device context produces clear status.
   - Projection/message tests confirm automation events remain `Send` and serialize with the expected camelCase shape.
   - Additive tests only; keep every existing test in place.

5. **Frontend — `crates/lxhub-gui/frontend/src`**
   - Extend `types.ts`, `api.ts`, and `store.tsx` with automation DTOs, `Tab = "automation"`, API wrappers, `UiEvent::automation`, and an initial state refresh after the event listener is attached.
   - Add `pages/AutomationPage.tsx` using the existing `Page`/`LeftPanel`/`Stage`/`Card`/`Switch`/`Segmented`/`Button`/`Pill` components and Lucide icons so it inherits the current dark palette and card styling.
   - Page sections: master background-automation switch with running/degraded status; live-lighting mode selector shown only when `supportsLighting(device)`; rule list with add/edit form (trigger fields, profile-slot or lighting target, enabled), per-rule toggle and delete; Valve GSI toggle with live listening/port/last-game/error readout.
   - Make `automation` visible in `visibleTabs` regardless of device, add it to `Rail.tsx` and `App.tsx`.
   - Add every new string to the `Message` union in `locales/en.ts` and translations in `locales/pl.ts`.

## Validation

Run and keep all tests:

```bash
cargo check -p lxhub-gui
cargo test -p lxhub-gui
npm --prefix crates/lxhub-gui/frontend run build
```

## Scope boundaries

- No `devices/*.toml`, unrelated module refactors, or `lxhub-daemon` API changes.
- No macro-authoring UI, D-Bus control UI, or new compositor/native dependencies in this stage. The existing daemon macro/evdev code remains available; optional uinput access never gates GUI automation startup.
