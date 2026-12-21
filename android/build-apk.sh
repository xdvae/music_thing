#!/usr/bin/env bash
# Build the Android app: the Rust library for arm64 phones, then the APK.
# Needs: Rust with the aarch64-linux-android target, the Android NDK
# (ANDROID_NDK_HOME), the Android SDK, Java 17 and Gradle. CI has all of it.
set -euo pipefail
cd "$(dirname "$0")/.."

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-}}"
if [ -z "$NDK" ]; then echo "set ANDROID_NDK_HOME" >&2; exit 1; fi
API=26
TC="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$TC/aarch64-linux-android$API-clang"
export AR_aarch64_linux_android="$TC/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TERM_COLOR=never

# On CI, failures are also printed as annotations (readable without logs).
report() {
    set +e +o pipefail
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        msg=$(grep -E -A16 "$2" "$1" | head -200 | sed ':a;N;$!ba;s/%/%25/g;s/\r/%0D/g;s/\n/%0A/g')
        echo "::error::${msg:-$(tail -60 "$1" | sed ':a;N;$!ba;s/%/%25/g;s/\n/%0A/g')}"
    fi
}

if ! cargo rustc --lib --release --target aarch64-linux-android --crate-type cdylib 2>&1 | tee /tmp/cargo.log; then
    report /tmp/cargo.log '^error'
    exit 1
fi
mkdir -p android/src/main/jniLibs/arm64-v8a
cp target/aarch64-linux-android/release/libtunebox.so android/src/main/jniLibs/arm64-v8a/

version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
IFS=. read -r major minor patch <<< "$version"
code=$((major * 10000 + minor * 100 + patch))
if ! gradle -p android assembleRelease -PversionName="$version" -PversionCode="$code" --no-daemon 2>&1 | tee /tmp/gradle.log; then
    report /tmp/gradle.log '(error|FAILURE|What went wrong)'
    exit 1
fi
cp android/build/outputs/apk/release/*.apk tunebox-android-arm64.apk
ls -la tunebox-android-arm64.apk
