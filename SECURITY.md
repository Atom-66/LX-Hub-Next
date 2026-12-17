# Security Policy

LX-Hub Next is maintained by ATOM (`@Atom-66`) and consists of the `lxhub` CLI, the `lxhub-gui` Tauri v2 app (`pl.atomicmc.lxhub`), and the shared `lxhub-daemon` automation library embedded by the app.

## Supported Versions

Security fixes are provided for the latest release and the `main` branch. Older releases are not guaranteed to receive fixes.

| Version | Supported |
|---|---|
| Latest release | Yes |
| `main` branch | Yes |
| Older releases | No |

## Reporting a Vulnerability

Please report vulnerabilities privately through [GitHub Security Advisories](https://github.com/Atom-66/LX-Hub-Next/security/advisories/new). Do not open a public issue or disclose the details publicly until a fix and advisory are available.

Include, when possible:

- Affected version, commit, or release.
- Linux distribution, kernel version, and device or component involved.
- Impact and steps to reproduce.
- Any proposed mitigation or fix.

Do not include secrets, credentials, or unrelated personal data. Reports are reviewed by the maintainer on a best-effort basis.

## Scope

Security-relevant areas include:

- The Tauri app (`pl.atomicmc.lxhub`), its IPC commands, and local D-Bus notification integration.
- The CLI and embedded automation behavior, including macro recording/capture, input-device handling and GSI rule evaluation.
- udev rule generation and permission boundaries for `/dev/hidraw*` and `/dev/uinput`.
- Local `hidraw`, PipeWire, and screen/audio sampling access, including privilege boundaries.
- The optional Valve GSI HTTP server, which must remain bound to `127.0.0.1` only.
- Packaging, installer, and the manual GitHub Releases update check.

Ordinary bugs, feature requests, and requests for unsupported devices should be filed through the public issue templates instead. Issues that require an already-compromised root account, or vulnerabilities in Logitech firmware or third-party firmware, are generally outside this project's scope. This project does not offer a bug bounty or guarantee a response deadline.
