# Changelog

## [Unreleased]

- Repository skeleton: `core/` (trc-core with `lang`, UniFFI), `android/` (Compose app showing the core version), build container, CI.
- Core: settings parsing and validation (`config`) and the machine poll script and answer parser (`poll`) copied from the tray; Kotlin gets `parse_settings` and `set_language`.
