# Stage 22 implementation plan: profile portability, DPI roles, updates & OSD

## Scope and decisions

- Copy/import target an **enabled** onboard slot and overwrite it only after explicit UI confirmation. Export reads the selected slot without changing it. Copying or importing into the active slot reloads that slot so the live sensor and snapshot match the new payload.
- Native single-profile files use a new versioned `lxhub-profile` JSON envelope. `.g502profile` import is summary-based and portable: accept `format == "g502-hub-profile"`, version 1, and map `summary` fields only. Never import its raw `sector`, because it is model/format-specific. Name, report rate, DPI ladder and its 1-based default map; lighting and button descriptions do not map cleanly and reset to defaults with an import note.
- DPI default/sniper state is explicit metadata on `DpiLevel`, projected to UI stage flags. The hardware sector's default-index and shift-index bytes are its persistence. The profile default must not follow every temporary active-stage switch.
- Auto-init writes deterministic factory/ROM-equivalent defaults into a missing, disabled, or unreadable slot, using the profile format's normal encoder. It is offered only for formats 2, 3 and 4. It never downloads or reads device ROM bytes, so it works with the same defaults as profile creation.
- Update checks are manual only, from a shared control on About and Settings. Do not add startup checks, background polling or an opt-in scheduler in this stage. A failed/offline check stays inline and quiet.
- Desktop notifications are opt-in, persisted in frontend localStorage, and sent through freedesktop D-Bus. Trigger on profile or active DPI-stage changes, not on every live slider DPI adjustment. A profile activation that also changes the stage produces one notification.

## 1. Explicit default/sniper DPI stages

- In `crates/lxhub-core/src/dpi.rs`, add serde-default boolean markers to `DpiLevel` (`is_default`, `is_sniper`). Keep constructors producing unmarked levels and preserve old JSON without markers. Update `Profile` handling so legacy profiles resolve a missing default marker from `active_dpi`; do not require files to contain markers.
- Treat the profile's default as the stage it selects when loaded. Temporary `set_active_stage` changes update the snapshot's active index only; stop mutating the persisted profile selection there. Stage editing, level add/remove/reset and profile commit must keep at most one default and one sniper marker, moving them to a valid remaining stage when a marked level is removed. Keep existing `active_dpi` APIs working as the persisted default index.
- In `crates/lxhub-hidpp/src/profiles/layout.rs`, read the default/shift indices into markers during decode and derive both indices from markers (with a clamped compatibility fallback) during encode. Do not overwrite the shift byte with the active index. Keep all sector layout and CRC behavior otherwise unchanged.
- Carry resolved markers through `DpiLevel` into `DeviceSnapshot`. Extend `DpiStageView` (inside `SnapshotView`) with boolean default/sniper flags; optionally expose their indices on `SnapshotView` if useful to the UI. Projection must use the loaded profile's markers, not infer sniper from the active stage. Existing unknown/no-marker profiles produce no sniper badge.
- In `SensitivityPage.tsx`, show localized `Default` and `Sniper` badges with styling distinct from the active-stage highlight. Do not add controls that edit these roles; only mark what hardware/imported profiles contain.

## 2. Profile copy, single-profile import/export and auto-init

### Backend

- Add worker commands and IPC handlers in `messages.rs`, `worker.rs`, `ipc.rs`, registered in `main.rs`, following the existing command/event/toast pattern:
  - `copy_profile(source, target)`
  - `export_profile(slot, path)`
  - `import_profile(slot, path)`
  - `init_profile(slot)`
- Add the blocking session operations in `session_profiles.rs` (keeping validation before HID++ writes):
  - **Copy** reads the source payload, clones it with the target index, writes the target sector, and refreshes cached profiles. Require distinct existing enabled slots. If the target is active, reload it through the normal current-profile path so stage, sensor and bindings match.
  - **Export** reads the selected enabled slot and writes the native envelope atomically (temporary file then rename), with a localized success/error status.
  - **Import** parses and validates before touching hardware: choose the parser by the file's `format` value, require a valid enabled target, validate DPI count/range and polling-rate compatibility for the target, then write the target sector. Reload if active. Return/surface import notes through the status toast rather than silently hiding dropped fields.
  - **Auto-init** allows a slot that is absent from the directory, disabled, or present-but-unreadable; reject a currently readable profile. Ensure/add a directory entry using the existing free-sector rules, write a factory default payload, enable the entry, and refresh. Reject formats other than 2/3/4. No new format encoder is needed.
- Put portable-file parsing/serialization and pure copy transformations in a focused module (for example `profile_io.rs`) so they are testable without hardware. Native envelope fields: format name, version, and the full profile payload including labels and bindings. `.g502profile` mapping follows the decisions above and reports notes for unmapped lighting/buttons. Never accept raw sector bytes from either file as executable/profile memory.
- Add capability/state needed by the page without changing unrelated snapshot contracts: expose whether auto-init is supported and which slot indices currently lack readable profiles. Prefer deriving empty slots from enabled/readable directory state in the worker and carrying that list in the existing profile event, rather than guessing from gaps in a successfully loaded profile list.

### UI

- Extend `ProfilesPage.tsx` with a compact portability card using slot selectors and path inputs, consistent with the existing backup card (no new file-dialog dependency):
  - source slot + export path + Export;
  - source/target slot selectors + Copy, with an inline overwrite confirmation naming the target;
  - target slot + import path + Import, with the same overwrite confirmation and a hint that JSON and compatible `.g502profile` files are accepted;
  - empty/uninitialized slot rows or a dedicated list with Auto-init, gated by the support flag.
- Keep existing activate/create/delete/backup controls unchanged. Refresh profile state after copy/import/init and show the returned notes/errors through existing call/toast handling.

## 3. Update checker

- Add a small update module and direct async Tauri command (`check_for_updates`) not routed through the HID++ worker. Register it in `main.rs`.
- Query the GitHub Releases API's latest-release endpoint for the repository in `lxhub_core::REPO_URL`, using an already-supported async HTTP client with a short timeout, GitHub-required User-Agent, and no startup work. Do not add a dependency that pulls a second TLS stack. Parse only tag/version and release URL; never execute or download assets.
- Keep network/parsing logic split so release parsing and version comparison are pure and unit-tested. Compare numeric dotted versions with a leading `v` ignored; return structured states: update available, up to date, or check failed. Map offline, timeout, non-success status and malformed replies to a generic failed result with no raw error/URL dump.
- Add a shared `UpdateChecker` frontend component used in `AboutPage.tsx` and a small application/update card in `SettingsPage.tsx`. It shows the current version, a disabled-while-checking button, and inline localized results. Failure is subtle inline text, not a modal or error toast.

## 4. Desktop OSD / notifications

- Add a focused desktop-notification module backed by a direct D-Bus call to `org.freedesktop.Notifications.Notify` (reuse the already-present `zbus` stack, adding it as a direct dependency rather than a new notification framework). Invoke it from a fire-and-forget IPC command on a short-lived thread so a missing session bus or slow daemon cannot block the UI or worker; absence/failure is silent.
- The command accepts already-localized summary/body text from the frontend, keeping notification wording in EN/PL with the app language. No device data or secrets beyond the visible profile name/DPI value are sent outside the app except to the local desktop notification service.
- Add an opt-in desktop-notifications toggle card to `SettingsPage.tsx`, stored in localStorage (mirroring the language preference). Default off.
- Add a single effect/hook near the app root that tracks the connected device path plus active profile slot and active stage. Reset its baseline on first snapshot and device reconnect so connection/refresh never notifies. When enabled: report a profile change as one profile notification (even if its stage changes too); report a stage-only change with stage number and DPI, including default/sniper labels when applicable. Skip updates while disconnected and avoid duplicate notifications for unchanged values.

## 5. Localization and validation

- Add EN and PL keys in the existing locale files for every new button, label, hint, confirmation, state, update result and notification string. Add PL mappings for new backend success/error status strings that are surfaced through toasts. Check both plural/interpolation forms used by existing entries.
- Preserve all existing tests. Add/retain tests covering:
  - core marker serde defaults and marker movement on add/remove/reset;
  - profile layout encode/decode of default and sniper indices and copy preserving labels while remapping the target index (mock-transport test for copy/auto-init where practical);
  - native export/import round-trip, `.g502profile` summary import (including the 1-based default index and unmapped-field notes), and malformed/unsupported file rejection;
  - `SnapshotView` JSON projection of default/sniper flags, including no-marker legacy fallback;
  - release JSON parsing, version comparison and offline/error mapping without network calls.
- Run exactly:
  - `cargo test -p lxhub-hidpp -p lxhub-gui`
  - `npm --prefix crates/lxhub-gui/frontend run build`
- Leave every existing and newly added test in the repository. If touching `DpiLevel`/`Profile` literals causes compile failures, update only those required expectations/constructions; do not remove unrelated assertions or refactor adjacent modules.
