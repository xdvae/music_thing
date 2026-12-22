#!/usr/bin/env bash
# Build the iPhone app's Rust part and the Xcode project around it.
# Needs macOS with Xcode, Rust (rustup target add aarch64-apple-ios) and
# xcodegen (brew install xcodegen).
#   bash ios/build-ios.sh            # → ios/tunebox.xcodeproj, ready to open
#   bash ios/build-ios.sh --ipa      # also an unsigned tunebox-ios.ipa
#   bash ios/build-ios.sh --sim      # a build for the iOS Simulator (ios/build/…-iphonesimulator)
set -euo pipefail
cd "$(dirname "$0")/.."

# On CI, show what went wrong as annotations (they're readable without logs).
report() {
  [ -n "${GITHUB_ACTIONS:-}" ] || return 0
  set +e +o pipefail
  grep -E -B2 -A8 'error:|error\[|BUILD FAILED|Undefined symbol' "$1" | grep -v 'WARNING: Using the first' | head -80 > /tmp/err.txt
  [ -s /tmp/err.txt ] || tail -40 "$1" > /tmp/err.txt
  printf '::error::%s\n' "$(sed ':a;N;$!ba;s/%/%25/g;s/\r/%0D/g;s/\n/%0A/g' /tmp/err.txt)"
}
export CARGO_TERM_COLOR=never
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
TARGET=aarch64-apple-ios
[ "${1:-}" = "--sim" ] && TARGET=aarch64-apple-ios-sim

# the Rust library, and the system libraries it needs at link time
if ! cargo rustc --lib --release --target $TARGET --crate-type staticlib -- --print native-static-libs > /tmp/cargo.log 2>&1; then
  cat /tmp/cargo.log; report /tmp/cargo.log; exit 1
fi
LIBS=$(grep 'native-static-libs:' /tmp/cargo.log | tail -1 | sed 's/.*native-static-libs: //')
mkdir -p ios/lib
cp target/$TARGET/release/libtunebox.a ios/lib/
echo "OTHER_LDFLAGS = -ltunebox $LIBS" > ios/Rust.xcconfig
echo "Rust.xcconfig: $(cat ios/Rust.xcconfig)"

cd ios
sed "s/\"VERSION\"/\"$VERSION\"/" project.yml > project.gen.yml
xcodegen generate --spec project.gen.yml --project .
rm project.gen.yml

if [ "${1:-}" = "--sim" ]; then
  if ! xcodebuild -project tunebox.xcodeproj -scheme tunebox -configuration Release -sdk iphonesimulator \
    -derivedDataPath build ARCHS=arm64 ONLY_ACTIVE_ARCH=NO EXCLUDED_ARCHS=x86_64 CODE_SIGNING_ALLOWED=NO build > /tmp/xcode.log 2>&1; then
    tail -80 /tmp/xcode.log; report /tmp/xcode.log; exit 1
  fi
  tail -5 /tmp/xcode.log
fi

if [ "${1:-}" = "--ipa" ]; then
  # an unsigned build to check it links, packed as an .ipa for sideloading tools
  if ! xcodebuild -project tunebox.xcodeproj -scheme tunebox -configuration Release -sdk iphoneos \
    -derivedDataPath build CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build > /tmp/xcode.log 2>&1; then
    tail -80 /tmp/xcode.log; report /tmp/xcode.log; exit 1
  fi
  tail -5 /tmp/xcode.log
  rm -rf Payload && mkdir Payload
  cp -R build/Build/Products/Release-iphoneos/tunebox.app Payload/
  zip -qry ../tunebox-ios.ipa Payload
  rm -rf Payload
fi
