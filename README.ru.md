# Tray Remote Control для Android

Спутник трея [Tray Remote Control](https://github.com/sultanov-solutions/tray-remote-control) для
телефона: видно, какие машины Linux доступны, можно перезапустить службу или контейнер, открыть
терминал или файл и выйти.

> English version: [README.md](README.md) · План: [PLAN.md](PLAN.md) · Разработка: [AGENTS.md](AGENTS.md)

**Статус: ранняя разработка.** Есть только каркас репозитория: приложение показывает версию ядра на Rust.

- `core/` - `trc-core`, библиотека на Rust, общая с треем, для Kotlin доступна через UniFFI.
- `android/` - приложение (Kotlin, Jetpack Compose).
- `docker/` - контейнер сборки (JDK, Android SDK/NDK, Rust, cargo-ndk).

## Сборка

Нужен только Docker:

```
docker/build.sh test     # тесты ядра и clippy
docker/build.sh apk      # dist/trc-android-debug.apk
docker/build.sh shell    # оболочка внутри контейнера сборки
```

Контейнер `ANDROID_BUILDER` (образ `trc-android-build`); тома `trc-android_work`,
`trc-android_cargo`, `trc-android_gradle` хранят исходники, crates и кэш Gradle.

## Лицензия

MIT, см. [LICENSE](LICENSE).
