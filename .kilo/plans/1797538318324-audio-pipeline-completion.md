# Stage 23 — Complete the Audio Pipeline

## Goal

Replace implicit PipeWire defaults with explicit, verified targets for each Logitech audio device, make the EQ graph writable/loadable with visible failures, and expose playback mixer and capability-gated surround controls through IPC and the GUI. Existing audio tests and public APIs outside this path stay intact.

## Decisions

- **Node discovery uses `pactl --format=json list sinks` and `list sources`.** It exposes stable `node.name` values plus `device.vendor.id` / `device.product.id`. Do not parse localized human output.
- **Match identity before names.** A node matches when its vendor/product IDs equal the session device's; only use normalized node-name/description matching when those properties are absent. Never treat a different Logitech product as a match.
- **No silent default fallback.** If no node matches, mixer/EQ operations that need that node return an actionable error. Existing system defaults are no longer used as a fallback for an identified Logitech audio device.
- **Unique matches auto-select; ambiguous matches require a choice.** Keep a selection while it is still present on refresh. Selections are session-scoped; reopening an ambiguous device prompts again rather than guessing. Device descriptors do not gain new fields.
- **Targets are explicit per direction.** The capture source controls mic gain/mute; the playback sink controls output volume/mute and is the EQ graph's playback destination. The two directions remain independently selectable.
- **The PipeWire EQ graph is a managed child process.** `pipewire -c <config>` loads a dedicated filter-chain instance connected to the running session. Stop the previous instance before starting the replacement and stop it when the audio session ends. This avoids editing system drop-ins or restarting the user's PipeWire daemon.
- **Surround is a gated state control, not a new DSP implementation.** No device protocol or PipeWire processing contract for surround exists in the repository, so `set_surround` validates `has_surround`, updates session state and the view, and rejects unsupported devices. It must not invent an audio effect.
- **Keep `PactlMixer`'s existing API.** Add a thin routing/validation layer around its argument builders so current tests and callers remain valid; an operation without a selected target fails before invoking `pactl`.

## Implementation Tasks

### 1. Add PipeWire node discovery and matching (`lxhub-audio`)

1. Add a focused PipeWire module exported from `crates/lxhub-audio/src/lib.rs`:
   - `AudioNode { name, description, kind: Sink | Source, vendor_id, product_id }` and a pure matcher taking the session's vendor/product IDs and acceptable names.
   - A discovery function that invokes `pactl` without a shell, parses both JSON lists, and returns nodes or a real command/parse error. Normalize hexadecimal IDs (case, optional `0x`, leading zeros) and accept the decimal form PipeWire/Pulse sometimes reports; cover both in tests.
   - Return sinks and sources separately and preserve all matching candidates so the GUI can present a picker.
2. Do not add matching heuristics based on broad substrings such as “Logitech”. Name fallback must compare a normalized full node name/description against the device's known name(s), and is only considered when identity properties are missing.
3. Add unit tests for unrelated Logitech devices, multiple matching nodes, absent identity with name fallback, malformed JSON, and command failure.

### 2. Bind explicit targets and mixer operations (`lxhub-audio`, `lxhub-gui`)

1. Give `AudioControl` the device identity already available at session open (vendor ID, product ID, model/device names; `AudioControl::new` may stay compatible via an additive identity setter/constructor). Discover candidates when an audio session opens and on refresh.
2. Track `selected_sink: Option<String>` and `selected_source: Option<String>`, plus the candidate lists and the last discovery error. Auto-select only a unique candidate; preserve a selection across refreshes if still present; clear it if it disappears. Accept a new selection only from the discovered candidates of the requested kind.
3. Route all mixer helpers through the selected targets:
   - Mic gain/mute use the selected source.
   - Output volume/mute use the selected sink.
   - Use the existing pure sink/source argument builders and `run_pactl`; never substitute `@DEFAULT_SINK@`/`@DEFAULT_SOURCE@` when no target is selected.
   - Add output state (`output_volume`, `output_muted`) updated from the selected sink during discovery/refresh and after successful commands. A failed `pactl` call must return its error and leave cached state unchanged.
4. Keep clamping at both IPC and model boundaries (`0..=100`). Reject mute/volume operations with a clear message when the relevant target is unavailable.

### 3. Generate and load a target-aware EQ graph (`lxhub-audio`, `lxhub-gui`)

1. Extend filter-chain generation additively:
   - Preserve the existing targetless generator for compatibility.
   - Add a target-aware generator where the virtual equalizer sink (the node applications select) has `node.name = "lxhub_eq_sink"`, while the graph's playback side targets the selected physical Logitech sink rather than the default sink.
   - Escape node names used in SPA properties so a discovered name cannot break the generated config.
   - Assert in tests that the selected sink appears as the playback target, the virtual sink name is retained, and the default-sink placeholder is absent.
2. Surface filesystem failures: `AudioControl` must propagate errors from writing `eq-chain.conf` instead of discarding the `Result`. Write via a temporary file plus rename so a failed write leaves the previously working graph/config intact.
3. Add a small graph-process controller in `lxhub-gui` (or an `lxhub-audio` helper with an injectable command runner):
   - On a successful EQ/target change, stop the prior child (terminate, wait briefly, then kill), write the new config, and spawn `pipewire -c <config path>`.
   - Redirect stderr to a bounded log file rather than an unread pipe. If startup exits immediately, include its status/log tail in the returned error.
   - Reap/report later exits on `refreshAudio`; stop and reap the child when the session/control is dropped.
   - Changing to a missing target or failing to write/spawn must stop routing through a stale graph and record a visible error. A failed write before replacement keeps the old graph running.
4. Reorder session audio setup so identity discovery and unique-target selection happen before profiles trigger an EQ write/load. Avoid spawning and immediately replacing a graph during session open.
5. Record the last EQ write/load error in audio state. Return it from EQ-mutating operations so the existing toast path shows it, and expose it in the snapshot for persistent display with a retry command. Only EQ-chain errors change here; leave existing profile-JSON best-effort behavior unchanged.

### 4. Add IPC and view surface

1. Add commands and handlers in `crates/lxhub-gui/src/{messages.rs,ipc.rs,worker.rs,main.rs,session_audio.rs}`:
   - `set_output_volume(percent)` / `SetOutputVolume`
   - `set_output_mute(muted)` / `SetOutputMute`
   - `set_surround(enabled)` / `SetSurround`
   - `refresh_audio_nodes`
   - `select_audio_node(kind, node_name)` with `kind` limited to `sink`/`source`
   - `reload_eq_graph` for retrying after a surfaced error
2. Extend `DeviceSnapshot`/`AudioView` and TypeScript types with candidate sinks/sources, selected names, discovery/EQ errors, output volume/mute, and surround state. Project `has_surround` unchanged and include the live surround value only as state.
3. In `AudioControl::set_surround`, check `caps.has_surround` before changing anything; unsupported requests return an error. On target changes, rebuild/rebind mixer routing and reload the EQ graph with the new sink.
4. Add `api.ts` wrappers with camelCase argument mapping (`nodeName`, `gainDb` conventions already used by Tauri).

### 5. Add GUI controls and localization

1. Add a reusable playback controls card showing output volume and mute, used by `EqualizerPage.tsx` and `MicrophonePage.tsx`. Render the **Surround** switch inside it only under a literal `audio.hasSurround ? ... : null` condition; no disabled placeholder. UI controls reflect backend errors through the existing call/toast mechanism.
2. Add a reusable routing card with separate sink and source selectors. Show a selector only when that direction has multiple matching candidates; show a compact selected-node summary for a unique match, and a clear no-match/error state with Refresh. Place it on `EqualizerPage.tsx` and in an audio section of `SettingsPage.tsx` when the active device is audio. `MicrophonePage.tsx` uses the selected source for its existing controls.
3. Show the EQ error and a Retry action that invokes `reload_eq_graph`; do not hide normal EQ controls solely because loading failed.
4. Add every new label, hint, empty state, and error to both `locales/en.ts` and `locales/pl.ts`, and extend the typed English key union. Do not pass untranslated literals into `t`.

### 6. Tests and verification

1. Add `lxhub-audio` unit tests for discovery parsing/matching, ambiguous selection, explicit sink/source argument construction, target-aware config generation/escaping, atomic-write failure propagation, and graph start/stop argument building using an injected fake runner (no real `pactl`/`pipewire` calls).
2. Add `lxhub-gui` unit tests using injected runner/test hooks for:
   - output volume clamping and selected-sink validation;
   - selected-target use and failure propagation without state mutation;
   - selection rejection for non-candidate/reused-kind nodes;
   - `set_surround` accepting only `has_surround === true` and leaving state unchanged when rejected;
   - snapshot/view mapping for playback, surround, routing, and errors.
3. Preserve every existing test. Do not add tests requiring a live PipeWire session or installed audio hardware.
4. Run:
   - `cargo test -p lxhub-audio -p lxhub-gui`
   - `npm --prefix crates/lxhub-gui/frontend run build`

## Failure and lifecycle Notes

- Discovery errors must not be cached as an empty successful list; keep the error distinct so the UI can offer Refresh.
- A device can expose a sink, a source, or both. Missing one direction must not block controls for the other.
- Stop the EQ child before every replacement and on drop; do not leave multiple filter-chain instances sharing `lxhub_eq_sink`.
- Config generation remains pure; only the controller touches files and processes, keeping tests deterministic.
