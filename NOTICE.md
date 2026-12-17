# Legal Notices & Disclaimers

LX-Hub is an independent, community-oriented project maintained by **ATOM (Atom-66)** (<https://atomicmc.pl>). The project website is <https://lxhub.atomicmc.pl/>. This file collects the legal and privacy notices that apply to the project.

## Trademarks

- **Logitech**, **Logitech G**, **G HUB**, **LIGHTSPEED**, **G502**, **G502 HERO**, **G502 X**, **G502 X PLUS**, **G502 Proteus Spectrum**, and other Logitech product names are trademarks or registered trademarks of **Logitech International S.A.** and its subsidiaries. LX-Hub is **not affiliated with, endorsed by, or sponsored by Logitech**.
- **Valve**, **Steam**, and the Steam logo are trademarks and/or registered trademarks of **Valve Corporation**. LX-Hub's optional Valve GSI integration is an unofficial interoperability feature and is not affiliated with or endorsed by Valve.
- All other trademarks are the property of their respective owners and are used only for identification and interoperability purposes.

## Clean-room implementation

Every line of Rust, TypeScript and CSS in this repository was written from scratch. LX-Hub does **not** contain, copy or derive from Logitech's proprietary G HUB software or firmware.

For wire-format interoperability, we consult public HID++ 2.0 / 4.2 protocol documentation, USB VID/PID tables, button-slot mappings and onboard-memory byte-layout notes (for example Logitech's public `cpg-docs`, `libratbag`, `Solaar`, `cvuchener/hidpp`, `OpenRGB`, and direct hardware probes). These are used solely to speak the public protocol correctly.

## Mouse visuals

Six G502 descriptors in `devices/*.toml` carry a `visual.photo_url` pointing to a product photo hosted on Logitech's public content delivery network (`resource.logitechg.com`). Those photos are **loaded at runtime by the app** from Logitech's servers purely to render a preview of the connected mouse; they are **not bundled** with LX-Hub and remain the property of Logitech. Thirteen other mouse models reference bundled local SVG schematics under `crates/lxhub-gui/frontend/public/mice/`, which require no network access. If an image cannot be loaded (e.g. offline), the app automatically falls back to a bundled generic vector illustration. The static landing website does **not** load any remote images.

## Privacy

- **Zero telemetry, zero analytics, zero cookies.** LX-Hub does not collect, transmit or sell any usage data.
- Device control happens locally over `/dev/hidraw*` and, for audio controls, through local PipeWire/PulseAudio (including a managed per-device filter-chain graph for the 5-band equalizer).
- The diagnostics report (`lxhub diagnose` / the Diagnostics page) is privacy-safe: it reports device presence, HID++ feature availability and onboard profile health, but **never** includes serial numbers, raw HID report-descriptor bytes, or udev rule contents.
- The optional live-lighting integrations (PipeWire screen/audio sampling and the Valve GSI HTTP server) run entirely on the local machine. The GSI server binds to `127.0.0.1` only and is disabled unless configured.
- Optional desktop notifications use the local freedesktop D-Bus notification service.
- The manual update checker contacts GitHub Releases only when the user clicks it; nothing polls in the background.
- The static website at <https://lxhub.atomicmc.pl/> sets no cookies and loads no third-party trackers or analytics.
