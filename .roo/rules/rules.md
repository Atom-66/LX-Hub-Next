# LX-Hub Next — Roo Code & Orchestrator Rules

## Clean-room & Licensing
- All Rust and frontend (Tauri v2 / TypeScript / CSS) source code in this workspace is written from scratch. Never copy/paste source code from external repositories.
- You MAY use public HID++ 2.0 / 4.2 protocol specifications, hardware notes, USB VID/PID tables, button slot mappings, and onboard memory byte-layout documentation (e.g., Logitech `cpg-docs`, `libratbag`, `Solaar`, `cvuchener/hidpp`, `OpenRGB`, `HeadsetControl`) as technical references for wire-format interoperability.
- Brand owner & maintainer: ATOM (Atom-66), https://atomicmc.pl, App ID `pl.atomicmc.lxhub`.

## Orchestrator Workflow (Token Efficiency & Safety)
- When running in **Orchestrator** mode across multiple stages from `PROMPTS.md`:
  1. Always delegate each stage to a **fresh `code` subtask** (`new_task`) so context stays small and prompt cache hits stay high.
  2. Never touch more crates than needed for the current stage; keep files < 300 lines.
  3. Every subtask MUST finish by verifying:
     - `npm --prefix crates/lxhub-gui/frontend run build` (if frontend files were changed),
     - `cargo test --workspace`,
     - `cargo clippy --workspace --all-targets` (no new warnings).
  4. Before starting each stage, require a clean Git worktree (including untracked files); otherwise stop without changing or committing anything. Do not work concurrently in the same worktree. Only after all checks pass with exit code 0, create a clean atomic git commit for that stage:
     `git add -A && git commit -m "Stage <ID>: <concise summary>"`
     (Note: `PROMPTS.md`, `target/`, `node_modules/`, and `**/dist/` are already in `.gitignore`.)
  5. Never force-push or rewrite git history. Do NOT `git push` automatically unless the user explicitly asked for it in the prompt.

## Hardware & UI Guardrails
- HID++ 2.0 byte 3 = `(function_id << 4) | software_id` (`sw_id == 0` = notification); errors use `feature_index == 0xFF`.
- OnboardProfiles (`0x8100`) sector `0x0000` is the profile directory — never write a profile payload to sector `0x0000`.
- Never fake hardware capabilities: hide RGB when `rgb_zones == 0`, hide Battery when `!has_battery`, hide G-Shift when `!has_gshift`.
- Zero polling loops on the UI thread; all HID++ I/O runs on the dedicated Rust worker thread.
- Keep the premium 3-pane dark studio aesthetic (`#07090e` void, `#0e121b` panel, `#141925` cards, `#22d3ee` accent, Lucide SVG icons only).
