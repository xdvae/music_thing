#!/usr/bin/env bash
# Build the iPhone app's Rust part and the Xcode project around it.
# Needs macOS with Xcode, Rust (rustup target add aarch64-apple-ios) and
# xcodegen (brew install xcodegen).
#   bash ios/build-ios.sh            # → ios/tunebox.xcodeproj, ready to open
#   bash ios/build-ios.sh --ipa      # also an unsigned tunebox-ios.ipa
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)

# the Rust library, and the system libraries it needs at link time
LIBS=$(cargo rustc --lib --release --target aarch64-apple-ios --crate-type staticlib -- --print native-static-libs 2>&1 \
  | tee /dev/stderr | grep 'native-static-libs:' | tail -1 | sed 's/.*native-static-libs: //')
mkdir -p ios/lib
cp target/aarch64-apple-ios/release/libtunebox.a ios/lib/
echo "OTHER_LDFLAGS = -ltunebox $LIBS" > ios/Rust.xcconfig
echo "Rust.xcconfig: $(cat ios/Rust.xcconfig)"

cd ios
sed "s/\"VERSION\"/\"$VERSION\"/" project.yml > project.gen.yml
xcodegen generate --spec project.gen.yml --project .
rm project.gen.yml

if [ "${1:-}" = "--ipa" ]; then
  # an unsigned build to check it links, packed as an .ipa for sideloading tools
  xcodebuild -project tunebox.xcodeproj -scheme tunebox -configuration Release -sdk iphoneos \
    -derivedDataPath build CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build | tail -20
  rm -rf Payload && mkdir Payload
  cp -R build/Build/Products/Release-iphoneos/tunebox.app Payload/
  zip -qry ../tunebox-ios.ipa Payload
  rm -rf Payload
fi
