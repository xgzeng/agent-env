#!/bin/sh
set -eu

if [ "$(uname -s)" != Darwin ]; then
    echo "Build the desktop bundle on macOS." >&2
    exit 1
fi

desktop=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$desktop/../.." && pwd)
output=${1:-"$desktop/.nsh/out"}
mkdir -p "$output"
output=$(CDPATH='' cd -- "$output" && pwd)
bundle="$output/agent-env.app"
if [ -e "$bundle" ] || [ -L "$bundle" ]; then
    echo "Choose an output directory without an existing agent-env.app." >&2
    exit 1
fi

cargo build --manifest-path "$root/Cargo.toml" --target-dir "$root/target" \
    --release --locked --package agent-env-desktop
stage=$(mktemp -d "$output/.agent-env.XXXXXX")
trap 'rm -rf -- "$stage"' 0
staged_bundle="$stage/agent-env.app"
mkdir -p "$staged_bundle/Contents/MacOS" "$staged_bundle/Contents/Resources"
install -m 644 "$desktop/assets/agents/LICENSE" "$staged_bundle/Contents/Resources/AgentIcons-LICENSE.txt"
install -m 755 "$root/target/release/agent-env-desktop" "$staged_bundle/Contents/MacOS/agent-env"

metadata="$desktop/nsh.json"
plist="$staged_bundle/Contents/Info.plist"
plutil -create xml1 "$plist"
plutil -insert CFBundleName -string "$(plutil -extract name raw "$metadata")" "$plist"
plutil -insert CFBundleIdentifier -string "$(plutil -extract id raw "$metadata")" "$plist"
plutil -insert CFBundleShortVersionString -string "$(plutil -extract version raw "$metadata")" "$plist"
plutil -insert CFBundleVersion -string "$(plutil -extract build raw "$metadata")" "$plist"
plutil -insert CFBundleExecutable -string agent-env "$plist"
plutil -insert CFBundlePackageType -string APPL "$plist"
plutil -insert LSMinimumSystemVersion -string 14.0 "$plist"
plutil -lint "$plist"

codesign --sign - "$staged_bundle"
codesign --verify --strict "$staged_bundle"
mkdir "$bundle"
mv "$staged_bundle/Contents" "$bundle/"
printf '%s\n' "$bundle"
