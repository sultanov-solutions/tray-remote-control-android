# Code copied from the tray

Tray repository: https://github.com/sultanov-solutions/tray-remote-control

Synced with the tray: `921416c0e2515bad6936dcb49ba9dc275f26d89d` (921416c)

Shared logic is changed in the tray only; `.github/workflows/upstream-sync.yml` brings each tray
release into these files (`scripts/upstream-sync.sh`). Phone-only code lives in other core files.

| Core file | Tray file @ commit | Changes |
|---|---|---|
| `core/src/lang.rs` | `src/lang.rs` @ 4ac1f2e | `crate::lang` -> `$crate::lang` in `tr!` (clippy) |
| `core/src/config.rs` | `src/config.rs` @ 4ac1f2e | removed: `TEMPLATE`/`TEMPLATE_EN` and `Config::load` (file reading is the app's job; use `Config::from_text`); `CHECK_FILES` (skip file-existence checks on Android) - its text already matches the tray after 0.5.1, where it moved upstream |
| `core/src/poll.rs` | `src/poll.rs` @ 4ac1f2e | removed everything about "this computer": `local_command`, `script_macos`, `local_windows`, `parse_local_docker`, `MOUNTS`, `container_names`, `mounts_args`, `host_path`, `apply_mounts`; `crate::ssh::first_line` -> `crate::ssh_text::first_line`; `#[allow(dead_code)]` kept |
| `core/src/kube.rs` | `src/kube.rs` @ 4ac1f2e | only the pure name checks `label_ok`, `name_ok`, `pattern_ok`, `context_ok`, `glob` (no kubectl, processes or menu code) |
| `core/src/ssh_text.rs` | `src/ssh.rs` @ 4ac1f2e | only `first_line`, `connection_dropped`, `explain` (pure string code, no process launching) |
| `core/src/tests.rs` | `src/tests.rs` @ 4ac1f2e | 11 tests on config and poll; `load` goes through `Config::from_text`; `remote_container_folders` is the poll half of `remote_folders_and_listing` |
