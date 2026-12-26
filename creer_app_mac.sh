#!/bin/bash
# Crée « Word en PDF.app ». À lancer sur un Mac : bash creer_app_mac.sh
set -e
cd "$(dirname "$0")"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

if ! command -v cargo >/dev/null; then
  echo "Installe d'abord Rust depuis https://rustup.rs puis relance ce script."
  exit 1
fi
if ! xcode-select -p >/dev/null 2>&1; then
  echo "Il manque les outils Apple : accepte leur installation, puis relance ce script."
  xcode-select --install
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=11.0
cargo test --locked
if [ -n "$UNIVERSEL" ]; then
  # Une seule app pour les Mac Intel et Apple Silicon.
  CIBLES="aarch64-apple-darwin x86_64-apple-darwin"
  rustup target add $CIBLES
  for c in $CIBLES; do cargo build --release --locked --target-dir target --target "$c"; done
  mkdir -p target/release
  lipo -create -output target/release/word-en-pdf \
    target/aarch64-apple-darwin/release/word-en-pdf target/x86_64-apple-darwin/release/word-en-pdf
else
  cargo build --release --locked --target-dir target
fi

APP="dist/Word en PDF.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/word-en-pdf "$APP/Contents/MacOS/"
cp assets/icone.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<'FIN'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Word en PDF</string>
  <key>CFBundleDisplayName</key><string>Word en PDF</string>
  <key>CFBundleIdentifier</key><string>fr.wordenpdf.app</string>
  <key>CFBundleExecutable</key><string>word-en-pdf</string>
  <key>CFBundleIconFile</key><string>icone</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0.0</string>
  <key>CFBundleVersion</key><string>1.0.0</string>
  <key>CFBundleDevelopmentRegion</key><string>fr</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key>
  <string>Pour demander à Microsoft Word de créer les PDF.</string>
</dict></plist>
FIN
codesign --force --sign - "$APP"
echo "Terminé : $PWD/$APP"
[ -n "$CI" ] || open dist
