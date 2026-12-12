# Code copied from the tray

Tray repository: https://github.com/sultanov-solutions/tray-remote-control

Synced with the tray: `2cc2f4782d58e3f3ecb313d895642cfcd9e24333` (v0.6.0)

Shared logic is changed in the tray only; `.github/workflows/upstream-sync.yml` brings each tray
release into these files (`scripts/upstream-sync.sh`). Phone-only code lives in other core files.

| Core file | Tray file @ commit | Changes |
|---|---|---|
| `core/src/lang.rs` | `src/lang.rs` @ v0.6.0 | `crate::lang` -> `$crate::lang` in `tr!` (clippy `crate_in_macro_def`); otherwise identical |
| `core/lang/ru.json`, `core/lang/en.json` | `lang/ru.json`, `lang/en.json` @ v0.6.0 | none (whole-file merge); embedded by `lang.rs`. Phone-only texts live in `core/lang-phone/*.json` (keys `phone.*`, registered by `phone_lang.rs`) |
| `core/src/pair.rs` | `src/pair.rs` @ v0.6.0 | none (whole-file merge) |
| `core/src/config.rs` | `src/config.rs` @ v0.6.0 | removed: `TEMPLATE`/`TEMPLATE_EN` and `Config::load` (file reading is the app's job; use `Config::from_text`); `CHECK_FILES` (skip file-existence checks on Android) - its text already matches the tray after 0.5.1, where it moved upstream |
| `core/src/poll.rs` | `src/poll.rs` @ v0.6.0 | removed everything about "this computer": `local_command`, `script_macos`, `local_windows`, `parse_local_docker`, `MOUNTS`, `container_names`, `mounts_args`, `host_path`, `apply_mounts`; `crate::ssh::first_line` -> `crate::ssh_text::first_line`; `#[allow(dead_code)]` kept |
| `core/src/kube.rs` | `src/kube.rs` @ v0.6.0 | only the pure name checks `label_ok`, `name_ok`, `pattern_ok`, `context_ok`, `glob` (no kubectl, processes or menu code) |
| `core/src/ssh_text.rs` | `src/ssh.rs` @ v0.6.0 | only `first_line`, `connection_dropped`, `explain` (pure string code, no process launching) |
| `core/src/tests.rs` | `src/tests.rs` @ 4ac1f2e | 11 tests on config and poll; `load` goes through `Config::from_text`; `remote_container_folders` is the poll half of `remote_folders_and_listing` |
