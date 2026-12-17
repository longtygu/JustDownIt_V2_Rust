#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.0.0}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
DIST_DIR="$REPO_ROOT/dist"
TARGET_BIN="$REPO_ROOT/target/release"

mkdir -p "$DIST_DIR"

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  echo "Building Linux release binaries..."
  (cd "$REPO_ROOT" && cargo build --release -p jdi-desktop -p jdi-native-host)
fi

# 1. Portable .tar.gz archive
TAR_STAGE="$DIST_DIR/stage-linux-tar/JustDownIt_v2_v${VERSION}_Linux_x64-Portable"
rm -rf "$DIST_DIR/stage-linux-tar"
mkdir -p "$TAR_STAGE"
cp "$TARGET_BIN/jdi-desktop" "$TAR_STAGE/jdi-desktop"
cp "$TARGET_BIN/jdi-native-host" "$TAR_STAGE/jdi-native-host"
chmod 755 "$TAR_STAGE/jdi-desktop" "$TAR_STAGE/jdi-native-host"
cp -R "$REPO_ROOT/extension" "$TAR_STAGE/extension"
cp "$REPO_ROOT/LICENSE" "$TAR_STAGE/LICENSE"
cp "$REPO_ROOT/NOTICE" "$TAR_STAGE/NOTICE"
cp "$REPO_ROOT/DISCLAIMER.md" "$TAR_STAGE/DISCLAIMER.md"
cp "$REPO_ROOT/PRIVACY.md" "$TAR_STAGE/PRIVACY.md"
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$TAR_STAGE/THIRD_PARTY_NOTICES.md"
[[ -f "$REPO_ROOT/README.md" ]] && cp "$REPO_ROOT/README.md" "$TAR_STAGE/README.md"
tar -C "$DIST_DIR/stage-linux-tar" -czf "$DIST_DIR/JustDownIt_v2_v${VERSION}_Linux_x64-Portable.tar.gz" "JustDownIt_v2_v${VERSION}_Linux_x64-Portable"
rm -rf "$DIST_DIR/stage-linux-tar"
echo "Created $DIST_DIR/JustDownIt_v2_v${VERSION}_Linux_x64-Portable.tar.gz"

# 2. Debian .deb package
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_STAGE="$DIST_DIR/stage-deb"
  rm -rf "$DEB_STAGE"
  mkdir -p "$DEB_STAGE/DEBIAN" \
           "$DEB_STAGE/usr/bin" \
           "$DEB_STAGE/usr/share/justdownit" \
           "$DEB_STAGE/usr/share/applications" \
           "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps"

  cp "$TARGET_BIN/jdi-desktop" "$DEB_STAGE/usr/bin/jdi-desktop"
  cp "$TARGET_BIN/jdi-native-host" "$DEB_STAGE/usr/bin/jdi-native-host"
  chmod 755 "$DEB_STAGE/usr/bin/jdi-desktop" "$DEB_STAGE/usr/bin/jdi-native-host"
  cp -R "$REPO_ROOT/extension" "$DEB_STAGE/usr/share/justdownit/extension"
  mkdir -p "$DEB_STAGE/usr/share/doc/justdownit-v2"
  cp "$REPO_ROOT/LICENSE" "$DEB_STAGE/usr/share/doc/justdownit-v2/LICENSE"
  cp "$REPO_ROOT/NOTICE" "$DEB_STAGE/usr/share/doc/justdownit-v2/NOTICE"
  cp "$REPO_ROOT/DISCLAIMER.md" "$DEB_STAGE/usr/share/doc/justdownit-v2/DISCLAIMER.md"
  cp "$REPO_ROOT/PRIVACY.md" "$DEB_STAGE/usr/share/doc/justdownit-v2/PRIVACY.md"
  cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$DEB_STAGE/usr/share/doc/justdownit-v2/THIRD_PARTY_NOTICES.md"
  cp "$SCRIPT_DIR/justdownit-v2.desktop" "$DEB_STAGE/usr/share/applications/justdownit-v2.desktop"
  cp "$REPO_ROOT/assets/AppIconSource.png" "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps/justdownit-v2.png"

  cat > "$DEB_STAGE/DEBIAN/control" <<EOF
Package: justdownit-v2
Version: ${VERSION}
Section: net
Priority: optional
Architecture: amd64
Maintainer: longtygu <https://github.com/longtygu/JustDownIt_V2_Rust>
Depends: libc6, libgtk-3-0, libdbus-1-3, libxkbcommon0, libxdo3, libayatana-appindicator3-1 | libappindicator3-1
Description: JustDownIt V2 — High-Speed Multi-Platform Rust Download Manager
 Adaptive multi-segment HTTP/FTP/SFTP, BitTorrent, yt-dlp media, and browser
 integration built in Pure Rust.
EOF

  dpkg-deb --build --root-owner-group "$DEB_STAGE" "$DIST_DIR/JustDownIt_v2_v${VERSION}_Ubuntu_x64.deb"
  rm -rf "$DEB_STAGE"
  echo "Created $DIST_DIR/JustDownIt_v2_v${VERSION}_Ubuntu_x64.deb"
fi

# 3. Portable AppImage (if appimagetool is available)
if command -v appimagetool >/dev/null 2>&1; then
  APPDIR="$DIST_DIR/JustDownIt.AppDir"
  rm -rf "$APPDIR"
  mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/justdownit" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/512x512/apps"

  cp "$TARGET_BIN/jdi-desktop" "$APPDIR/usr/bin/jdi-desktop"
  cp "$TARGET_BIN/jdi-native-host" "$APPDIR/usr/bin/jdi-native-host"
  chmod 755 "$APPDIR/usr/bin/jdi-desktop" "$APPDIR/usr/bin/jdi-native-host"
  cp -R "$REPO_ROOT/extension" "$APPDIR/usr/share/justdownit/extension"
  cp "$REPO_ROOT/assets/AppIconSource.png" "$APPDIR/justdownit-v2.png"
  cp "$REPO_ROOT/assets/AppIconSource.png" "$APPDIR/usr/share/icons/hicolor/512x512/apps/justdownit-v2.png"
  sed 's|Exec=/usr/bin/jdi-desktop|Exec=jdi-desktop|g' "$SCRIPT_DIR/justdownit-v2.desktop" > "$APPDIR/justdownit-v2.desktop"
  cp "$APPDIR/justdownit-v2.desktop" "$APPDIR/usr/share/applications/justdownit-v2.desktop"

  cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export PATH="$HERE/usr/bin:$PATH"
exec "$HERE/usr/bin/jdi-desktop" "$@"
EOF
  chmod 755 "$APPDIR/AppRun"

  ARCH=x86_64 appimagetool --no-appstream "$APPDIR" "$DIST_DIR/JustDownIt_v2_v${VERSION}_Linux_x64.AppImage"
  rm -rf "$APPDIR"
  echo "Created $DIST_DIR/JustDownIt_v2_v${VERSION}_Linux_x64.AppImage"
fi
