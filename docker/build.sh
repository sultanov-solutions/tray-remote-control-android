#!/usr/bin/env bash
# Builds Tray Remote Control (Android) inside the ANDROID_BUILDER container (see docker-compose.yml).
# Sources are sent into the container with tar. Set DOCKER_HOST (e.g. ssh://user@host) to build on another machine.
#
#   docker/build.sh test     cargo test (with the sshd integration test) + clippy of core/ + Kotlin unit tests
#   docker/build.sh apk      debug APK -> dist/trc-android-debug.apk
#   docker/build.sh release  release APKs (R8, one per ABI + universal) -> dist/; signed when TRC_KEYSTORE_* are set, else unsigned
#   docker/build.sh beta     the same for the side-by-side nightly app "TRC β" (flavor beta) -> dist/trc-android-beta-*
#   docker/build.sh shell    shell in the container with the sources in /work/src
set -euo pipefail
cd "$(dirname "$0")/.."

WHAT="${1:-apk}"
docker compose -f docker/docker-compose.yml up -d --build >/dev/null
IN="docker exec -i ANDROID_BUILDER sh -c"
# в контейнер .git не попадает: коммит и их число для BuildConfig.COMMIT и versionCode beta берутся здесь
GIT_ENV="TRC_COMMIT=$(git rev-parse HEAD 2>/dev/null || echo unknown) TRC_COMMIT_COUNT=$(git rev-list --count HEAD 2>/dev/null || echo 1)"

tar -cf - --exclude=.git --exclude=./dist --exclude=target --exclude=build --exclude=.gradle --exclude=jniLibs . |
    $IN 'mkdir -p /work/src && cd /work/src && find . -mindepth 1 -delete && tar -xf -'

case "$WHAT" in
    test)
        $IN 'cd /work/src/core && cargo test --locked --color never -- --include-ignored && cargo clippy --locked --all-targets --features cli --color never -- -D warnings &&
        cd /work/src/android && ./gradlew --no-daemon --console=plain testStableDebugUnitTest' ;;
    apk)
        # отладочная сборка по процессорам: для телефона - arm64-v8a, все архитектуры - universal
        $IN "cd /work/src/android && $GIT_ENV ./gradlew --no-daemon --console=plain assembleStableDebug -PtrcSplit"
        mkdir -p dist
        docker exec ANDROID_BUILDER cat /work/src/android/app/build/outputs/apk/stable/debug/app-stable-universal-debug.apk > dist/trc-android-debug.apk
        docker exec ANDROID_BUILDER cat /work/src/android/app/build/outputs/apk/stable/debug/app-stable-arm64-v8a-debug.apk > dist/trc-android-debug-arm64.apk
        ls -l dist/trc-android-debug*.apk ;;
    release|beta)
        FLAVOR=stable; [ "$WHAT" = beta ] && FLAVOR=beta
        # ключ - из окружения хоста: файл ключа копируется в контейнер на время сборки и удаляется
        ENVS=""; KS=""
        if [ -n "${TRC_KEYSTORE_FILE:-}" ] && [ -n "${TRC_KEYSTORE_PASSWORD:-}" ] && [ -n "${TRC_KEY_ALIAS:-}" ] && [ -n "${TRC_KEY_PASSWORD:-}" ]; then
            docker cp "$TRC_KEYSTORE_FILE" ANDROID_BUILDER:/tmp/trc.jks
            KS=1; ENVS="TRC_KEYSTORE_FILE=/tmp/trc.jks TRC_KEYSTORE_PASSWORD=$TRC_KEYSTORE_PASSWORD TRC_KEY_ALIAS=$TRC_KEY_ALIAS TRC_KEY_PASSWORD=$TRC_KEY_PASSWORD"
        else
            echo "TRC_KEYSTORE_* not set: building UNSIGNED release APKs"
        fi
        trap '[ -z "$KS" ] || docker exec ANDROID_BUILDER rm -f /tmp/trc.jks' EXIT
        docker exec -i ANDROID_BUILDER env $ENVS $GIT_ENV sh -c "cd /work/src/android && ./gradlew --no-daemon --console=plain assemble${FLAVOR^}Release"
        mkdir -p dist
        for f in $(docker exec ANDROID_BUILDER sh -c "ls /work/src/android/app/build/outputs/apk/$FLAVOR/release/*.apk"); do
            docker exec ANDROID_BUILDER cat "$f" > "dist/trc-android-$(basename "$f" | sed 's/^app-stable-//; s/^app-//')"
        done
        ls -l dist ;;
    shell)
        docker exec -it -w /work/src ANDROID_BUILDER bash ;;
    *) echo "unknown target: $WHAT (test | apk | release | beta | shell)"; exit 2 ;;
esac
