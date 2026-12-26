#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_BIN="$ROOT/dist/JetMan.app/Contents/MacOS/jetman"
DOCS_SHOTS="$ROOT/docs/shots"
SITE_SHOTS="$ROOT/site/assets/shots"
HELPER_SWIFT="/tmp/jetman_find_window.swift"

if [[ ! -x "$APP_BIN" ]]; then
  echo "Error: $APP_BIN not found. Run scripts/bundle-macos.sh first." >&2
  exit 1
fi

mkdir -p "$DOCS_SHOTS" "$SITE_SHOTS"

cat > "$HELPER_SWIFT" << 'SWIFT'
import AppKit
import CoreGraphics
import Foundation

guard CommandLine.arguments.count >= 2, let targetPid = Int32(CommandLine.arguments[1]) else {
    exit(1)
}
NSRunningApplication(processIdentifier: targetPid)?.activate()
let opts: CGWindowListOption = [.optionAll]
guard let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else {
    exit(1)
}
var bestId: Int = 0
var bestArea: Double = 0
for info in list {
    guard let ownerPid = info[kCGWindowOwnerPID as String] as? Int32, ownerPid == targetPid else { continue }
    guard let layer = info[kCGWindowLayer as String] as? Int, layer == 0 else { continue }
    guard let bounds = info[kCGWindowBounds as String] as? [String: Any],
          let w = bounds["Width"] as? Double,
          let h = bounds["Height"] as? Double,
          w >= 600, h >= 400 else { continue }
    let area = w * h
    if area > bestArea, let wid = info[kCGWindowNumber as String] as? Int {
        bestArea = area
        bestId = wid
    }
}
if bestId > 0 {
    print(bestId)
    exit(0)
}
exit(1)
SWIFT

FIND_BIN="/tmp/jetman_find_window"
swiftc -O "$HELPER_SWIFT" -o "$FIND_BIN"

capture_one() {
  local page="$1"
  local mode="$2"
  local lang="$3"
  local lang_short="$4"
  local extra_env="${5:-}"
  local out_name="${page}-${mode}-${lang_short}.png"
  local raw_tmp="/tmp/jetman_shot_${out_name}"
  local dst_site="$SITE_SHOTS/${out_name}"

  echo "==> Capturing ${out_name} (page=${page} appearance=${mode} lang=${lang})"
  pkill -x jetman 2>/dev/null || true
  sleep 0.3

  env JETMAN_DEMO=1 JETMAN_PAGE="$page" JETMAN_APPEARANCE="$mode" JETMAN_LANG="$lang" \
    $extra_env "$APP_BIN" >/tmp/jetman_capture.log 2>&1 &
  local pid=$!

  local wid=""
  for _ in $(seq 1 40); do
    if wid="$("$FIND_BIN" "$pid" 2>/dev/null)" && [[ -n "$wid" ]]; then
      break
    fi
    sleep 0.25
  done

  if [[ -z "$wid" ]]; then
    echo "Failed to detect JetMan window for $out_name" >&2
    kill "$pid" 2>/dev/null || true
    exit 1
  fi

  # Let GPUI complete initial paint & spring transitions
  sleep 1.4
  screencapture -l "$wid" -o -x "$raw_tmp"
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true

  # Resize to crisp 1680px max width for fast web/README loading while keeping Retina sharpness
  sips --resampleWidth 1680 "$raw_tmp" --out "$dst_site" >/dev/null
  rm -f "$raw_tmp"
}

for pair in "en:en" "zh-CN:zh"; do
  lang="${pair%%:*}"
  short="${pair##*:}"
  for mode in dark light; do
    capture_one "traffic"  "$mode" "$lang" "$short" "JETMAN_INSPECTOR_TAB=overview"
    capture_one "compose"  "$mode" "$lang" "$short" ""
    capture_one "rules"    "$mode" "$lang" "$short" ""
    capture_one "mobile"   "$mode" "$lang" "$short" ""
    capture_one "settings" "$mode" "$lang" "$short" "JETMAN_SETTINGS_TAB=appearance"
  done
done

# Copy curated README hero & gallery shots into docs/shots
cp "$SITE_SHOTS/traffic-dark-en.png"   "$DOCS_SHOTS/"
cp "$SITE_SHOTS/traffic-dark-zh.png"   "$DOCS_SHOTS/"
cp "$SITE_SHOTS/compose-dark-en.png"   "$DOCS_SHOTS/"
cp "$SITE_SHOTS/compose-dark-zh.png"   "$DOCS_SHOTS/"
cp "$SITE_SHOTS/mobile-dark-en.png"    "$DOCS_SHOTS/"
cp "$SITE_SHOTS/mobile-dark-zh.png"    "$DOCS_SHOTS/"
cp "$SITE_SHOTS/settings-dark-en.png"  "$DOCS_SHOTS/"
cp "$SITE_SHOTS/settings-dark-zh.png"  "$DOCS_SHOTS/"

echo "All 20 real screenshots captured cleanly into $SITE_SHOTS and $DOCS_SHOTS"
