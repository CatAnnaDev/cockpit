#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export IPHONEOS_DEPLOYMENT_TARGET=15.0
cargo build --release -p cockpit-app -p cockpit-launcher --target aarch64-apple-ios
bundle=target/Cockpit.app
rm -rf "$bundle"
mkdir -p "$bundle"
cp ios/Info.plist "$bundle/Info.plist"
cp target/aarch64-apple-ios/release/cockpit-app "$bundle/cockpit-app"
ldid -Sios/entitlements.plist "$bundle/cockpit-app"
cp target/aarch64-apple-ios/release/cockpit-launcher target/cockpitd
ldid -Sios/launcher-entitlements.plist target/cockpitd
cp ios/dev.catanna.cockpitd.plist target/
echo "$bundle"
