#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)"
TARGET="${TARGET:-}"
SKIP_BUILD="${SKIP_BUILD:-0}"
CODESIGN_IDENTITY="${CODESIGN_IDENTITY:--}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      TARGET="$2"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --identity)
      CODESIGN_IDENTITY="$2"
      shift 2
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [[ -n "$TARGET" ]]; then
  ARCH_TAG="${TARGET%%-*}"
  BIN_PATH="$ROOT_DIR/target/$TARGET/release/jetman"
  BUILD_ARGS=(--release --locked --target "$TARGET")
else
  HOST_ARCH="$(uname -m)"
  ARCH_TAG="$HOST_ARCH"
  BIN_PATH="$ROOT_DIR/target/release/jetman"
  BUILD_ARGS=(--release --locked)
fi

case "$ARCH_TAG" in
  arm64|aarch64) ARCH_LABEL="arm64" ;;
  x86_64)        ARCH_LABEL="x64" ;;
  *)             ARCH_LABEL="$ARCH_TAG" ;;
esac

echo "==> Building JetMan v${VERSION} (${ARCH_LABEL})"
if [[ "$SKIP_BUILD" != "1" ]]; then
  cargo build "${BUILD_ARGS[@]}"
fi

if [[ ! -f "$BIN_PATH" ]]; then
  echo "ERROR: release binary not found at $BIN_PATH" >&2
  exit 1
fi

if command -v lipo >/dev/null 2>&1; then
  echo "==> Binary architecture: $(lipo -info "$BIN_PATH")"
fi

DIST_DIR="$ROOT_DIR/dist"
APP_BUNDLE="$DIST_DIR/JetMan.app"
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/jetman"
chmod +x "$APP_BUNDLE/Contents/MacOS/jetman"
sed "s/__VERSION__/${VERSION}/g" "$ROOT_DIR/packaging/macos/Info.plist" > "$APP_BUNDLE/Contents/Info.plist"
printf 'APPL????' > "$APP_BUNDLE/Contents/PkgInfo"

# Use checked-in AppIcon.icns (guaranteed in headless CI), or regenerate from assets/mark.svg
ICON_TMP="$(mktemp -d)"
trap 'rm -rf "$ICON_TMP"' EXIT
if [[ -f "$ROOT_DIR/packaging/macos/AppIcon.icns" ]]; then
  cp "$ROOT_DIR/packaging/macos/AppIcon.icns" "$APP_BUNDLE/Contents/Resources/AppIcon.icns"
  echo "==> Embedded packaging/macos/AppIcon.icns"
else
  ICONSET="$ICON_TMP/AppIcon.iconset"
  mkdir -p "$ICONSET"
  BASE_PNG=""
  if command -v qlmanage >/dev/null 2>&1; then
    qlmanage -t -s 1024 -o "$ICON_TMP" "$ROOT_DIR/assets/mark.svg" >/dev/null 2>&1 || true
    [[ -f "$ICON_TMP/mark.svg.png" ]] && BASE_PNG="$ICON_TMP/mark.svg.png"
  fi
  if [[ -z "$BASE_PNG" ]] && command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w 1024 -h 1024 "$ROOT_DIR/assets/mark.svg" -o "$ICON_TMP/mark.png"
    BASE_PNG="$ICON_TMP/mark.png"
  fi
  if [[ -n "$BASE_PNG" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    for sz in 16 32 128 256 512; do
      sz2=$((sz * 2))
      sips -z "$sz" "$sz" "$BASE_PNG" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
      sips -z "$sz2" "$sz2" "$BASE_PNG" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET" -o "$APP_BUNDLE/Contents/Resources/AppIcon.icns"
    echo "==> Generated AppIcon.icns"
  fi
fi

if command -v codesign >/dev/null 2>&1; then
  echo "==> Signing JetMan.app (identity: ${CODESIGN_IDENTITY})"
  codesign --force --deep --sign "$CODESIGN_IDENTITY" "$APP_BUNDLE"
fi

TAR_NAME="JetMan-v${VERSION}-macos-${ARCH_LABEL}.app.tar.gz"
DMG_NAME="JetMan-v${VERSION}-macos-${ARCH_LABEL}.dmg"

echo "==> Archiving ${TAR_NAME}"
tar -C "$DIST_DIR" -czf "$DIST_DIR/$TAR_NAME" "JetMan.app"

if command -v hdiutil >/dev/null 2>&1; then
  echo "==> Creating ${DMG_NAME}"
  DMG_STAGE="$ICON_TMP/dmg"
  mkdir -p "$DMG_STAGE"
  cp -R "$APP_BUNDLE" "$DMG_STAGE/JetMan.app"
  ln -s /Applications "$DMG_STAGE/Applications"
  rm -f "$DIST_DIR/$DMG_NAME"
  hdiutil create \
    -volname "JetMan ${VERSION}" \
    -srcfolder "$DMG_STAGE" \
    -ov \
    -format UDZO \
    "$DIST_DIR/$DMG_NAME" >/dev/null
fi

(
  cd "$DIST_DIR"
  shasum -a 256 "$TAR_NAME" ${DMG_NAME:+"$DMG_NAME"} > "SHA256SUMS-macos-${ARCH_LABEL}.txt"
)

echo "==> Done! Artifacts in $DIST_DIR:"
ls -lh "$DIST_DIR"
