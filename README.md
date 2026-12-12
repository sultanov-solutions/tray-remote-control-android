# Tray Remote Control for Android

A phone companion of [Tray Remote Control](https://github.com/sultanov-solutions/tray-remote-control):
see which Linux machines are up, restart a service or a container, open a terminal or a file, leave.

> Русская версия: [README.ru.md](README.ru.md) · Plan: [PLAN.md](PLAN.md) · Developing: [AGENTS.md](AGENTS.md)

**Status: early development.** Only the repository skeleton exists: the app shows the version of the
Rust core.

- `core/` - `trc-core`, Rust library shared with the tray, exposed to Kotlin through UniFFI.
- `android/` - the app (Kotlin, Jetpack Compose).
- `docker/` - build container (JDK, Android SDK/NDK, Rust, cargo-ndk).

## Build

Needs only Docker:

```
docker/build.sh test     # core tests + clippy
docker/build.sh apk      # dist/trc-android-debug.apk
docker/build.sh shell    # shell inside the build container
```

The container is `ANDROID_BUILDER` (image `trc-android-build`); volumes `trc-android_work`,
`trc-android_cargo`, `trc-android_gradle` keep sources, crates and the Gradle cache.

## License

MIT, see [LICENSE](LICENSE).
