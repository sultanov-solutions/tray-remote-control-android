# Tray Remote Control for Android

A phone companion of [Tray Remote Control](https://github.com/sultanov-solutions/tray-remote-control):
see which Linux machines are up, restart a service or a container, open a terminal or a file, leave.

> Русская версия: [README.ru.md](README.ru.md) · Plan: [PLAN.md](PLAN.md) · Developing: [AGENTS.md](AGENTS.md)

**Status: first release in preparation (0.1.0).**

## What it does

- **Machines:** the list from the tray's settings, with a status dot and the reason when a machine is not reachable (SSH, optionally through a jump host).
- **Settings import:** from the tray's settings file, or from another computer by QR code (the tray shows it; the phone scans it with the camera, or takes a `.trcpair` file). Imports are validated; notes about odd entries are shown.
- **Keys:** up to 10 SSH keys. Created keys are ECDSA P-256 in the Android Keystore (the private key never leaves it); imported keys are stored encrypted. Host keys are trusted only by an explicit confirmation and a changed key is refused.
- **Actions:** services, commands and containers of a machine, as in the tray; every command runs in the terminal.
- **Terminal:** SSH session with a pty, re-attaches to `tmux` / `screen` after a network drop, extra-keys row, paste, font size.
- **Files:** browse, download and upload files and whole folders, on the host or inside a container.
- **Lock:** optional screen lock for the app with the phone's biometrics or screen lock.
- English and Russian interface; Android 8.0 or newer.

## Install

Download an APK from [Releases](https://github.com/sultanov-solutions/tray-remote-control-android/releases)
and open it on the phone (allow installing from the browser or file manager when asked). For most phones
choose `arm64-v8a`; `armeabi-v7a` is for old 32-bit phones, `x86_64` for emulators and Chromebooks, and
`universal` works everywhere but is larger. Check the download against the `.sha256` file; the APKs are
signed with the project key (`apksigner verify --print-certs <apk>`). Updates install over the previous
version.

### Updates and the beta app

The app updates itself: Settings, "Check for updates" (and a quiet check once a day on opening); a found
update shows a banner on the Machines screen, with the release notes before installing. The APK for the
phone's processor is downloaded from this repository's releases, checked against its `.sha256` and
installed by Android (the signature must match; the first time Android asks to allow installing apps
from TRC).

Two apps can live side by side: **TRC** (releases) and **TRC β** (`.beta`, orange icon): a build of every
commit of `main` that passed CI, from the pre-release `nightly`. They keep separate data and each
updates through its own channel.

## Repository

- `core/` - `trc-mobile-core`, the phone part of the Rust core (the logic shared with the tray is the [trc-core](https://github.com/sultanov-solutions/trc-core) crate), exposed to Kotlin through UniFFI.
- `android/` - the app (Kotlin, Jetpack Compose).
- `docker/` - build container (JDK, Android SDK/NDK, Rust, cargo-ndk).

## Build

Needs only Docker:

```
docker/build.sh test     # core tests + clippy + Kotlin unit tests
docker/build.sh apk      # dist/trc-android-debug.apk
docker/build.sh release  # dist/trc-android-*-release*.apk (unsigned without TRC_KEYSTORE_* variables)
docker/build.sh shell    # shell inside the build container
```

The container is `ANDROID_BUILDER` (image `trc-android-build`); volumes `trc-android_work`,
`trc-android_cargo`, `trc-android_gradle` keep sources, crates and the Gradle cache.
Publishing a release: [docs/release.md](docs/release.md). Bundled components: [THIRD_PARTY.md](THIRD_PARTY.md).

## License

MIT, see [LICENSE](LICENSE).
