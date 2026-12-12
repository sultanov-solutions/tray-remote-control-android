# Changelog

## [Unreleased]

- Daily sync of the shared core files with the newest tray release (CI-checked before it reaches main).
- Repository skeleton: `core/` (trc-core with `lang`, UniFFI), `android/` (Compose app showing the core version), build container, CI.
- Core: settings parsing and validation (`config`) and the machine poll script and answer parser (`poll`) copied from the tray; Kotlin gets `parse_settings` and `set_language`.
- Core: SSH transport on russh (ring backend): host-key check before login, jump host, `exec` with output cap and timeout, `poll_machine`; Kotlin gets `poll`. Integration test against a temporary sshd in the build container.
- SSH key manager: up to 10 named keys; created keys are ECDSA P-256 in the Android Keystore (StrongBox if present) and sign through a UniFFI callback (russh `authenticate_publickey_with`), imported keys stay encrypted with the Keystore wrap key; the key for a machine is the phone key named like the tray key in `identity`, else the default key. Old `key.enc` migrates to a key named `imported`.
- Terminal: SSH session with a pty (russh) shown by the Termux `terminal-view` / `terminal-emulator` libraries; machine terminal starts `tmux new -A -s trc`, else `screen -xRR -S trc`, else the login shell, and re-attaches after a network drop. Every configured command runs in the terminal like in the tray (the background execution of commands is removed), and a container menu has a console (`docker exec -it`). Extra-keys row, paste, font size.
