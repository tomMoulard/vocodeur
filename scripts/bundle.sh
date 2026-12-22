#!/bin/sh
# Builds dist/Vocodeur.app. As an application, Vocodeur starts without a terminal and has
# its own microphone permission.
set -eu
cd "$(dirname "$0")/.."
cargo build --release
app=dist/Vocodeur.app
mkdir -p "$app/Contents/MacOS"
cp assets/Info.plist "$app/Contents/Info.plist"
cp target/release/vocodeur "$app/Contents/MacOS/vocodeur"
codesign --force --sign - "$app"
echo "$app"
