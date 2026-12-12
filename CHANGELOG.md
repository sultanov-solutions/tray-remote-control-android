# Changelog

## [Unreleased]

- Daily sync of the shared core files with the newest tray release (CI-checked before it reaches main).
- Repository skeleton: `core/` (trc-core with `lang`, UniFFI), `android/` (Compose app showing the core version), build container, CI.
- Core: settings parsing and validation (`config`) and the machine poll script and answer parser (`poll`) copied from the tray; Kotlin gets `parse_settings` and `set_language`.
- Core: SSH transport on russh (ring backend): host-key check before login, jump host, `exec` with output cap and timeout, `poll_machine`; Kotlin gets `host_fingerprint` and `poll`. Integration test against a temporary sshd in the build container.
