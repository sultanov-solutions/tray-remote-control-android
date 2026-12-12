# Tray Remote Control for Android: rules for agents

Layout: `core/` (Rust, `trc-core`, UniFFI), `android/` (Kotlin + Compose), `docker/` (build
container). Build and test only through `docker/build.sh` (see README). Plan: `PLAN.md`.

## Rules

**Owner and publishing**
- Commit locally. Push, tag or open a pull request only when the repository owner says so; CI
  runs on every push to `main`, so pushes are not free.
- Never put personal data into the repository: IP addresses, host names, user names, cluster or
  company names, e-mails, paths of a real user. Examples use `10.0.0.x`, `example.com`, `shop-*`.
  Grep the diff before every commit.

**Live systems**
- Test against real machines only in temporary folders under `/tmp`, and remove them afterwards.
- Never run shutdown, reboot, service toggles, container stop/restart or anything destructive on
  someone's machine as a test.
- Do not print secrets (keys, tokens) and do not take screenshots of the user's screen.

**Code**
- Comments and doc comments in the code are in Russian.
- Every user-visible string exists in both languages: a key in `core/lang-phone/{ru,en}.json` (`phone.*`,
  `ptr!("phone.x", name = v)` / `phone_lang::t`) in the core, `values/` and `values-ru/` in the app. Texts of
  the tray (`core/lang/*.json`) are synced, not edited here.
- Anything from settings or machines that reaches a command line or a path is validated first;
  prefer argument lists to shells.
- No new crate or library without a reason; release builds of the core are size-optimised.
- Generated UniFFI bindings and `jniLibs` are never committed.

**Stage 1 (code copied from the tray)**
- Every file copied from the tray is listed in `UPSTREAM.md` with the tray commit and the changes,
  so fixes can be carried over. Update it in the same commit as the copy.
- **Shared logic is changed in the tray only** (settings checks, the poll script and its parser,
  name checks, ssh error texts). The workflow `upstream-sync.yml` brings every tray release into the
  copied core files (`scripts/upstream-sync.sh`: three-way merge; parts cut from the core stay cut;
  `kube.rs` and `ssh_text.rs` follow only the functions they contain). Do not edit those parts here:
  a change in the core is lost or conflicts at the next sync. Phone-only code lives in its own core
  files (`transport.rs`, `lib.rs`).
- A conflict or a red CI in "Sync with the tray" leaves the branch `auto/upstream` with a pull
  request: resolve the `<<<<<<< core` / `>>>>>>> tray` markers there, run the tests, merge.
