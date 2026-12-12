#!/usr/bin/env bash
# Builds Tray Remote Control (Android) inside the ANDROID_BUILDER container (see docker-compose.yml).
# Sources are sent into the container with tar. Set DOCKER_HOST (e.g. ssh://user@host) to build on another machine.
#
#   docker/build.sh test     cargo test (with the sshd integration test) + clippy of core/ + Kotlin unit tests
#   docker/build.sh apk      debug APK -> dist/trc-android-debug.apk
#   docker/build.sh shell    shell in the container with the sources in /work/src
set -euo pipefail
cd "$(dirname "$0")/.."

WHAT="${1:-apk}"
docker compose -f docker/docker-compose.yml up -d --build >/dev/null
IN="docker exec -i ANDROID_BUILDER sh -c"

tar -cf - --exclude=.git --exclude=./dist --exclude=target --exclude=build --exclude=.gradle --exclude=jniLibs . |
    $IN 'mkdir -p /work/src && cd /work/src && find . -mindepth 1 -delete && tar -xf -'

case "$WHAT" in
    test)
        $IN 'cd /work/src/core && cargo test --locked --color never -- --include-ignored && cargo clippy --locked --all-targets --features cli --color never -- -D warnings &&
        cd /work/src/android && ./gradlew --no-daemon --console=plain testDebugUnitTest' ;;
    apk)
        $IN 'cd /work/src/android && ./gradlew --no-daemon --console=plain assembleDebug'
        mkdir -p dist
        docker exec ANDROID_BUILDER cat /work/src/android/app/build/outputs/apk/debug/app-debug.apk > dist/trc-android-debug.apk
        ls -l dist/trc-android-debug.apk ;;
    shell)
        docker exec -it -w /work/src ANDROID_BUILDER bash ;;
    *) echo "unknown target: $WHAT (test | apk | shell)"; exit 2 ;;
esac
