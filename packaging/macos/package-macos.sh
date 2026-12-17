#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.0.0}"
ARCH_LABEL="${2:-arm64}" # arm64 or x64
RUST_TARGET="${3:-}"     # e.g. aarch64-apple-darwin or x86_64-apple-darwin

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
DIST_DIR="$REPO_ROOT/dist"

if [[ -n "$RUST_TARGET" ]]; then
  TARGET_BIN="$REPO_ROOT/target/$RUST_TARGET/release"
else
  TARGET_BIN="$REPO_ROOT/target/release"
fi

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  echo "Building macOS release binaries (${RUST_TARGET:-host})..."
  if [[ -n "$RUST_TARGET" ]]; then
    (cd "$REPO_ROOT" && cargo build --release --target "$RUST_TARGET" -p jdi-desktop -p jdi-native-host)
  else
    (cd "$REPO_ROOT" && cargo build --release -p jdi-desktop -p jdi-native-host)
  fi
fi

mkdir -p "$DIST_DIR"
DMG_STAGE="$DIST_DIR/stage-macos-${ARCH_LABEL}"
APP_BUNDLE="$DMG_STAGE/JustDownIt V2.app"
rm -rf "$DMG_STAGE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$TARGET_BIN/jdi-desktop" "$APP_BUNDLE/Contents/MacOS/jdi-desktop"
cp "$TARGET_BIN/jdi-native-host" "$APP_BUNDLE/Contents/MacOS/jdi-native-host"
chmod 755 "$APP_BUNDLE/Contents/MacOS/jdi-desktop" "$APP_BUNDLE/Contents/MacOS/jdi-native-host"
cp -R "$REPO_ROOT/extension" "$APP_BUNDLE/Contents/Resources/extension"
cp "$REPO_ROOT/LICENSE" "$APP_BUNDLE/Contents/Resources/LICENSE"
cp "$REPO_ROOT/NOTICE" "$APP_BUNDLE/Contents/Resources/NOTICE"
cp "$REPO_ROOT/DISCLAIMER.md" "$APP_BUNDLE/Contents/Resources/DISCLAIMER.md"
cp "$REPO_ROOT/PRIVACY.md" "$APP_BUNDLE/Contents/Resources/PRIVACY.md"
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$APP_BUNDLE/Contents/Resources/THIRD_PARTY_NOTICES.md"

sed "s/__VERSION__/${VERSION}/g" "$SCRIPT_DIR/Info.plist" > "$APP_BUNDLE/Contents/Info.plist"

# Generate macOS AppIcon.icns from AppIconSource.png if iconutil & sips are present.
if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET="$DMG_STAGE/AppIcon.iconset"
  mkdir -p "$ICONSET"
  SRC_PNG="$REPO_ROOT/assets/AppIconSource.png"
  for sz in 16 32 128 256 512; do
    sips -z $sz $sz "$SRC_PNG" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z $sz2 $sz2 "$SRC_PNG" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP_BUNDLE/Contents/Resources/AppIcon.icns"
  rm -rf "$ICONSET"
fi

# Ad-hoc sign inside-out (helper first, then bundle) without deprecated --deep so Apple Silicon accepts it.
xattr -cr "$APP_BUNDLE"
codesign --force --sign - "$APP_BUNDLE/Contents/MacOS/jdi-native-host"
codesign --force --sign - "$APP_BUNDLE"
ln -s /Applications "$DMG_STAGE/Applications"

if [[ "$ARCH_LABEL" == "arm64" ]]; then
  DMG_OUT="$DIST_DIR/JustDownIt_v2_v${VERSION}_macOS_AppleSilicon_arm64.dmg"
else
  DMG_OUT="$DIST_DIR/JustDownIt_v2_v${VERSION}_macOS_Intel_x64.dmg"
fi
rm -f "$DMG_OUT"
hdiutil create -volname "JustDownIt V2 v${VERSION}" \
  -srcfolder "$DMG_STAGE" \
  -ov -format UDZO \
  "$DMG_OUT"

rm -rf "$DMG_STAGE"
echo "Created $DMG_OUT"
