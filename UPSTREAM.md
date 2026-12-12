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
| `core/src/kube.rs` | `src/kube.rs` @ v0.6.0 | only pure items (sync mode `items`), unchanged: name checks `label_ok`, `name_ok`, `pattern_ok`, `context_ok`, `glob`; pod parsing and status `Pod`, `Health`, `parse_pods`, `parse_time`, `pod_status`, `family`, `pod_from`, `str_at`, `wanted`, `Answer`, `suggestions`, `age`, `now`, `MAX_PODS`, `MAX_ANSWER`; the pod console launcher `console_script`, `PICK_TERM`, `BASH_RC`, `SH_RC`, `b64`; texts `clean_text`, `explain`, `short`. Not copied: kubectl, processes, SOCKS (`Socks`), `poll`, `parse_compact`/`POD_FIELDS`, `contexts`. The phone asks the API server itself in `core/src/kube_api.rs` (phone-only). File header lines (`use`) are ours: `crate::ssh_text as ssh` stands for the tray's `crate::ssh` in `explain`/`short` |
| `core/src/ssh_text.rs` | `src/ssh.rs` @ v0.6.0 | only `first_line`, `connection_dropped`, `explain` (pure string code, no process launching) |
| `core/src/files.rs` | `src/files.rs` @ v0.6.0 | only items without processes, ssh or kubectl, unchanged (sync mode `items`: functions, structs, consts, impl blocks): scripts `LIST READ WRITE MKDIR RENAME PACK UNPACK MEASURE DELETE_TREE DELETE`, `Entry`, `path_ok`, `name_ok`, `local_name_ok`, `join`, `explain`, `parse_list`, `Tree`, `inside`, `new_dir`, `unpack`, `TarGuard`, `header_size`, `pax_size`, `bad`, limits `MAX_*`, and the helpers they call (`Progress`, `track`, `current`, `expect`, `Counting`, `counting`, `mark_downloaded`), and `pod_script` (the pod wrapper of every script). Not copied: `Remote`, `PodTarget`, `command`, `run*`, `list`, `download*`, `upload*`, `read_head`, `delete`... (they start processes); the phone version is in `core/src/phone_files.rs` (child module, sees the private items). File header lines (imports, `#![allow]`, `mod phone`) are ours |
| `core/src/tests.rs` | `src/tests.rs` @ 4ac1f2e | 14 tests on config, poll and files (`remote_listing` is the listing half of `remote_folders_and_listing`, `names_from_machines_stay_in_their_folder`, `hostile_folder_stream_stays_inside`); `load` goes through `Config::from_text`; `remote_container_folders` is the poll half of `remote_folders_and_listing` |
