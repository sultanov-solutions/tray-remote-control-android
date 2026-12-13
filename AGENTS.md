# Tray Remote Control for Android: rules for agents

Layout: `core/` (Rust, `trc-mobile-core`, UniFFI), `android/` (Kotlin + Compose), `docker/` (build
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
  the tray (`config.*`, `files.*` and so on) live in `trc-core` (`lang/*.json`), not here.
- Anything from settings or machines that reaches a command line or a path is validated first;
  prefer argument lists to shells.
- No new crate or library without a reason; release builds of the core are size-optimised.
- Generated UniFFI bindings and `jniLibs` are never committed.

**Shared logic (trc-core)**
- Settings checks, the poll script and its parser, name checks, ssh error texts, files, cluster
  helpers, texts and settings transfer live in the crate `trc-core`
  (https://github.com/sultanov-solutions/trc-core, git dependency in `core/Cargo.toml`). Change them
  there, not here; both apps (tray and phone) must pass their tests before a core tag. The dependency
  is pinned by a core tag (`tag = "core-vX.Y.Z"`). Before a trc-core change that may affect the
  tray, message the tray's session; a new tag only after both apps pass on that commit.
  Phone-only code lives in `transport.rs`, `phone_*.rs`, `lib.rs` and the like.
