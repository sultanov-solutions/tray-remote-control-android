# Build container for Tray Remote Control (Android): JDK, Android SDK/NDK, Rust with the Android targets, cargo-ndk.
# Sources are sent into the /work volume (see build.sh), results are fetched back.
FROM eclipse-temurin:17-jdk-noble

# Versions are pinned here; keep them in step with android/gradle/libs.versions.toml and android/app/build.gradle.kts
ARG CMDLINE_TOOLS=17093898
ARG ANDROID_PLATFORM=android-37.1
ARG BUILD_TOOLS=36.0.0
ARG NDK=30.0.16248370
ARG RUST=1.100.1
ARG CARGO_NDK=4.1.2

ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_NDK_HOME=/opt/android-sdk/ndk/${NDK} \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    CARGO_TARGET_DIR=/work/target \
    GRADLE_USER_HOME=/gradle
ENV PATH=/usr/local/cargo/bin:/opt/android-sdk/cmdline-tools/latest/bin:/opt/android-sdk/platform-tools:/opt/android-sdk/build-tools/${BUILD_TOOLS}:${PATH}

RUN apt-get update && apt-get install -y --no-install-recommends curl unzip ca-certificates build-essential \
    && rm -rf /var/lib/apt/lists/*

# Android SDK: command-line tools, platform, build-tools, NDK. The licences are accepted non-interactively,
# the documented way for CI images.
RUN mkdir -p ${ANDROID_HOME}/cmdline-tools \
    && curl -fsSL -o /tmp/cmdline.zip https://dl.google.com/android/repository/commandlinetools-linux-${CMDLINE_TOOLS}_latest.zip \
    && unzip -q /tmp/cmdline.zip -d ${ANDROID_HOME}/cmdline-tools && mv ${ANDROID_HOME}/cmdline-tools/cmdline-tools ${ANDROID_HOME}/cmdline-tools/latest \
    && rm /tmp/cmdline.zip \
    && (yes || true) | sdkmanager --licenses >/dev/null \
    && sdkmanager "platform-tools" "platforms;${ANDROID_PLATFORM}" "build-tools;${BUILD_TOOLS}" "ndk;${NDK}"

RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST} \
        -t aarch64-linux-android -t armv7-linux-androideabi -t x86_64-linux-android -c clippy \
    && cargo install cargo-ndk --locked --version ${CARGO_NDK} \
    && rm -rf ${CARGO_HOME}/registry

# Временный sshd и ssh-keygen для интеграционных тестов транспорта ядра (core/tests/ssh.rs). Отдельный слой в конце,
# чтобы не пересобирать Android SDK. sshd не запускается сам: его поднимает только тест и сам же гасит.
RUN apt-get update && apt-get install -y --no-install-recommends openssh-server openssh-client \
    && mkdir -p /run/sshd && rm -rf /var/lib/apt/lists/*

WORKDIR /work
CMD ["sleep", "infinity"]
