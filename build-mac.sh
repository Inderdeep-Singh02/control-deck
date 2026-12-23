#!/bin/sh
# Makes "Control Deck.app" and a zip of it. Run it on a Mac that has Rust (https://rustup.rs).
#   ./build-mac.sh              for this Mac
#   ./build-mac.sh universal    for every Mac, both Apple and Intel
set -eu
cd "$(dirname "$0")"

export MACOSX_DEPLOYMENT_TARGET=12.0
export CARGO_TARGET_DIR="$PWD/target"
folder=target/mac
app="$folder/Control Deck.app"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)

mkdir -p "$folder"
rm -rf "$app" "$folder/Control-Deck.zip"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if [ "${1:-}" = universal ]; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
    lipo -create -output "$app/Contents/MacOS/ControlDeck" \
        target/aarch64-apple-darwin/release/ControlDeck target/x86_64-apple-darwin/release/ControlDeck
else
    cargo build --release --locked
    cp target/release/ControlDeck "$app/Contents/MacOS/"
fi
cp assets/icon.icns "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key><string>Control Deck</string>
	<key>CFBundleDisplayName</key><string>Control Deck</string>
	<key>CFBundleIdentifier</key><string>app.control-deck</string>
	<key>CFBundleExecutable</key><string>ControlDeck</string>
	<key>CFBundleIconFile</key><string>icon</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$version</string>
	<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
	<key>LSUIElement</key><true/>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
END
plutil -lint -s "$app/Contents/Info.plist"
# "-" means without an Apple developer account. Apple's processors run nothing without at least this.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "$folder/Control-Deck.zip"
echo "Made $app"
