# Defined build environment for all Isotherm builds on a host: ./dmake <target>
# runs the Makefile in a container of this image (see ../dmake).
#
# Every version is fixed here. Changing this file gives a new image (its tag
# is the hash of this file), so all machines build with the same tools.
#
# Not in here: the Flatpak (flatpak-builder needs bubblewrap, which does not
# run inside an unprivileged container; GitHub builds it) and the Windows .exe
# (built on a Windows runner on GitHub; here only `make windows-check`).

FROM debian:bookworm-slim

ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=22.24.0
ARG GRADLE_VERSION=8.11.1
ARG ANDROID_CMDLINE_TOOLS=11076708
ARG ANDROID_PLATFORM=35
ARG ANDROID_BUILD_TOOLS=35.0.0
ARG ANDROID_NDK=27.2.12479018
ARG CARGO_NDK_VERSION=4.1.2

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8

# Compilers and linkers: native (glibc), static (musl), Raspberry Pi
# (aarch64), Windows check (mingw); JDK for Android; python3 for `make viewer`.
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl git make xz-utils unzip python3 \
        build-essential pkg-config clang musl-tools \
        gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
        gcc-mingw-w64-x86-64 \
        openjdk-17-jdk-headless \
    && rm -rf /var/lib/apt/lists/*

# Rust, with every target the Makefile builds for. Toolchain and tools live
# in the image; the registry cache comes from the host (CARGO_HOME below).
ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo-tools/bin:/opt/rustup-cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | CARGO_HOME=/opt/rustup-cargo sh -s -- -y --no-modify-path \
        --profile minimal --default-toolchain ${RUST_VERSION} --component rustfmt \
    && rustup target add \
        x86_64-unknown-linux-musl aarch64-unknown-linux-gnu \
        wasm32-unknown-unknown x86_64-pc-windows-gnu \
        aarch64-linux-android armv7-linux-androideabi x86_64-linux-android \
    && CARGO_HOME=/tmp/cargo cargo install --locked --root /opt/cargo-tools cargo-ndk --version ${CARGO_NDK_VERSION} \
    && rm -rf /tmp/cargo \
    && chmod -R a+rX /opt

# Node.js (web UI, game, viewer).
RUN curl -fsSL https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz \
      | tar -xJ -C /opt && ln -s /opt/node-v${NODE_VERSION}-linux-x64 /opt/node
ENV PATH=/opt/node/bin:$PATH

# Gradle and the Android SDK (platform, build tools, NDK).
ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_NDK_HOME=/opt/android-sdk/ndk/${ANDROID_NDK} \
    JAVA_HOME=/usr/lib/jvm/java-17-openjdk-amd64
RUN curl -fsSL -o /tmp/gradle.zip https://services.gradle.org/distributions/gradle-${GRADLE_VERSION}-bin.zip \
    && unzip -q /tmp/gradle.zip -d /opt && ln -s /opt/gradle-${GRADLE_VERSION}/bin/gradle /usr/local/bin/gradle \
    && rm /tmp/gradle.zip \
    && mkdir -p ${ANDROID_HOME}/cmdline-tools \
    && curl -fsSL -o /tmp/tools.zip https://dl.google.com/android/repository/commandlinetools-linux-${ANDROID_CMDLINE_TOOLS}_latest.zip \
    && unzip -q /tmp/tools.zip -d ${ANDROID_HOME}/cmdline-tools \
    && mv ${ANDROID_HOME}/cmdline-tools/cmdline-tools ${ANDROID_HOME}/cmdline-tools/latest \
    && rm /tmp/tools.zip \
    && yes | ${ANDROID_HOME}/cmdline-tools/latest/bin/sdkmanager --licenses >/dev/null \
    && ${ANDROID_HOME}/cmdline-tools/latest/bin/sdkmanager --install \
        "platforms;android-${ANDROID_PLATFORM}" "build-tools;${ANDROID_BUILD_TOOLS}" \
        "platform-tools" "ndk;${ANDROID_NDK}" >/dev/null \
    && chmod -R a+rX ${ANDROID_HOME}

# Caches (cargo registry, npm, Gradle, debug signing key) come from the host
# under /cache; the workspace is mounted at its own path (see dmake). Rust
# builds go to target/docker/ so they do not mix with host builds (glibc).
ENV CARGO_HOME=/cache/cargo \
    npm_config_cache=/cache/npm \
    GRADLE_USER_HOME=/cache/gradle \
    HOME=/cache/home \
    CARGO_TARGET_DIR=target/docker \
    ISOTHERM_DOCKER=1

CMD ["make"]
