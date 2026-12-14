# Changelog

## [Unreleased]

### Added

- Machine screen: the address the SSH connection arrived at ("Connected to").
- Production machines (`"prod": true`, or the switch in machine settings): a red PROD badge, and risky actions on them ask to type the machine name.

### Changed

- trc-core pinned by tag `core-v0.6.0`.

## [0.2.0] - 2026-12-13

Self-update, the TRC β app for nightly builds, pod console and files, all pods of a cluster with filters, machine groups.

### Added

- Self-update in the app (Settings, "Check for updates"; a quiet check once a day; a banner with the release notes). The APK is checked by its SHA-256 and installed with the system installer.
- A second app, TRC β (`solutions.sultanov.trc.beta`, own icon): nightly builds of `main` from the pre-release `nightly`, built by the new workflow `nightly.yml`.

- Pods: console (the tray's launcher, bash or sh) and files (list, open and edit text, download, upload, rename, delete, folders) through the Kubernetes exec API, directly or through the cluster's jump machine.
- Cluster screen: namespace drop-down with multi-select and search, pod search by text or `*` patterns (several, comma-separated), "only failing", remembered per cluster. The phone lists all pods of the cluster; the computer's namespace choice is only the initial selection.
- Cluster settings on the phone: label, context and the jump machine (`via`).
- Machine groups (from the tray's settings or set on the phone) shown as sections of the machine list.

### Changed

- The logic shared with the tray now comes from the `trc-core` crate (tag `core-v0.1.0`) instead of copies; the core package is `trc-mobile-core`.
- Cluster buttons no longer squeeze into a circle on narrow screens.

## [0.1.0] - 2026-12-13

First release: the phone companion of Tray Remote Control.

### Added

- Machines screen: the machines of the tray's settings with a status dot and the reason when a machine is not reachable; SSH, optionally through a jump host, one pooled connection per machine while the app is open.
- Import of the tray's settings from a file or from another computer by an encrypted QR code (camera) or a `.trcpair` file, with a preview of every host fingerprint; the phone keeps its own machine list and can add and edit machines.
- Actions of a machine as in the tray: services, commands and containers (start, stop, restart, console).
- Terminal: SSH session with a pty (tmux, screen or the login shell) that re-attaches after a network drop; extra-keys row, paste, font size.
- Files of a machine and of a container's mounted folders: list, open and edit text, download, upload, rename, delete, new folder, whole folders.
- Kubernetes clusters of the tray's settings: pods per namespace with status, restarts and age exactly as in the tray, pod logs (last 200 lines), restart (delete the pod) with confirmation. Direct HTTPS or through a machine (`via`, SSH `direct-tcpip`). The kubeconfig is imported on the phone, stored encrypted and never shown or exported; helper-program logins (exec, cloud plugins) are refused with an explanation. Console and pod files come later.
- English and Russian interface.
- "Open-source licenses" screen in Settings.
- Release APKs: one per ABI (arm64-v8a, armeabi-v7a, x86_64) and a universal one, minified with R8, signed with the project key, with `.sha256` files.

### Security

- SSH keys: up to 10 named keys; created keys are ECDSA P-256 in the Android Keystore (StrongBox when present, bound to user authentication for 10 minutes), imported keys are stored encrypted.
- Host keys are trusted only by an explicit confirmation; a changed host key is refused.
- Optional app lock with fingerprint or screen lock (on start and after a minute away).
- No backups of the app's data; only the INTERNET and CAMERA (QR scan, optional) permissions.

[0.2.0]: https://github.com/sultanov-solutions/tray-remote-control-android/releases/tag/v0.2.0
[0.1.0]: https://github.com/sultanov-solutions/tray-remote-control-android/releases/tag/v0.1.0
