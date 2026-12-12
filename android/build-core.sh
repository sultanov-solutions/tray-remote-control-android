#!/usr/bin/env bash
# Собирает ядро (core/) для Android и генерирует Kotlin-привязки UniFFI. Зовётся из Gradle (preBuild).
# Нужны cargo, cargo-ndk, ANDROID_NDK_HOME (в контейнере сборки всё есть).
set -euo pipefail
cd "$(dirname "$0")/../core"

cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ../android/app/src/main/jniLibs build --release --locked
# привязки читают описание интерфейса из символов библиотеки, а в релизной сборке они вырезаны (strip):
# берём хостовую сборку без strip, интерфейс у неё тот же
export CARGO_PROFILE_RELEASE_STRIP=none
cargo build --release --locked --lib
cargo run --release --locked --features cli --bin uniffi-bindgen -- generate \
    --library "${CARGO_TARGET_DIR:-target}/release/libtrc_core.so" \
    --language kotlin --out-dir ../android/app/build/generated/uniffi
