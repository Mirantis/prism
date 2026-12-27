#!/usr/bin/env bash
#
# Build Prism for Mac and package it for a GitHub release. `.github/workflows/mac.yml` and
# `release-production.yml` run this script.
#
# Env:
#   VERSION                   release tag (vYYYY.M.N), or `dev` (default)
#   SIGN_IDENTITY             code signing identity (default: `-`, an ad hoc signature)
#   MAC_UPDATE_PUBLIC_KEY     EdDSA key that the app checks an update with
#   MAC_UPDATE_PRIVATE_KEY    EdDSA key that signs the update feed; without it, no feed is written
#   MAC_FEED_URL              the update feed's address, for a test of updates
#   MAC_DOWNLOAD_PREFIX       where the feed says the archives are, for a test of updates
#   PREVIOUS_ARCHIVES         folder with the archives of earlier releases, for updates that hold only the difference
#   AUTOMATION                non-empty: build the app with its automation socket, for e2e/mac
#   SKIP_ARCHIVE              non-empty: stop after the app
#
# Output, in dist-mac/ (dist-mac-automation/ with AUTOMATION):
#   Prism.app
#   prism-<version>-mac-app.zip, prism-<version>-mac-app.dmg, a .sha256 for each
#   prism-mac-appcast.xml, and a .delta file for each earlier release
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${VERSION:-dev}"
OUT="$ROOT/dist-mac${AUTOMATION:+-automation}"
DERIVED="$ROOT/mac/.build/xcode${AUTOMATION:+-automation}"

if [[ "$VERSION" =~ ^v[0-9]{4}\.[0-9]{1,2}\.[0-9]+$ ]]; then NUMBER="${VERSION#v}"; else NUMBER="0.0.0"; fi

SETTINGS=(ARCHS=arm64 ONLY_ACTIVE_ARCH=NO MARKETING_VERSION="$NUMBER" CURRENT_PROJECT_VERSION="$NUMBER"
  CODE_SIGN_IDENTITY="${SIGN_IDENTITY:--}" PRISM_UPDATE_KEY="${MAC_UPDATE_PUBLIC_KEY:-}")
[ -n "${MAC_FEED_URL:-}" ] && SETTINGS+=(PRISM_FEED_URL="$MAC_FEED_URL")
[ -n "${AUTOMATION:-}" ] && SETTINGS+=(OTHER_SWIFT_FLAGS="-DAUTOMATION")

LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT
if ! xcodebuild -project "$ROOT/mac/Prism.xcodeproj" -scheme Prism -configuration Release -derivedDataPath "$DERIVED" \
  -destination 'generic/platform=macOS' "${SETTINGS[@]}" build >"$LOG" 2>&1; then
  grep -E "error:|BUILD FAILED" "$LOG" >&2 || tail -40 "$LOG" >&2
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT"
APP="$OUT/Prism.app"
ditto "$DERIVED/Build/Products/Release/Prism.app" "$APP"

# Sparkle's XPC services are for apps in a sandbox, which this one is not in.
FRAMEWORK="$APP/Contents/Frameworks/Sparkle.framework"
rm -rf "$FRAMEWORK/XPCServices" "$FRAMEWORK/Versions/B/XPCServices" "$FRAMEWORK/Headers" "$FRAMEWORK/PrivateHeaders" "$FRAMEWORK/Modules" \
  "$FRAMEWORK/Versions/B/Headers" "$FRAMEWORK/Versions/B/PrivateHeaders" "$FRAMEWORK/Versions/B/Modules"
find "$FRAMEWORK" -type f -perm +111 | while read -r file; do
  if lipo "$file" -verify_arch arm64 2>/dev/null && [ "$(lipo -archs "$file")" != arm64 ]; then lipo "$file" -thin arm64 -output "$file"; fi
done
sign() { codesign --force --options runtime --sign "${SIGN_IDENTITY:--}" ${SIGN_IDENTITY:+--timestamp} "$@" 2>/dev/null; }
sign "$FRAMEWORK/Versions/B/Autoupdate"
sign "$FRAMEWORK/Versions/B/Updater.app"
sign "$FRAMEWORK"
# An ad hoc signature has no team, so the hardened runtime would refuse Sparkle's framework.
ENTITLEMENTS="$ROOT/mac/App/Prism.entitlements"
if [ -z "${SIGN_IDENTITY:-}" ]; then
  cp "$ENTITLEMENTS" "$LOG"
  /usr/libexec/PlistBuddy -c "Add :com.apple.security.cs.disable-library-validation bool true" "$LOG" >/dev/null
  ENTITLEMENTS="$LOG"
fi
sign --entitlements "$ENTITLEMENTS" "$APP"
codesign --verify --deep --strict "$APP"
echo "Built $APP ($(du -sh "$APP" | cut -f1 | tr -d ' '))"

[ -n "${SKIP_ARCHIVE:-}" ] && exit 0

NAME="prism-$VERSION-mac-app"
cd "$OUT"
ditto -c -k --keepParent --norsrc Prism.app "$NAME.zip"

STAGE="$(mktemp -d)"
ditto Prism.app "$STAGE/Prism.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname Prism -srcfolder "$STAGE" -format ULMO -ov "$NAME.dmg"
rm -rf "$STAGE"
for file in "$NAME.zip" "$NAME.dmg"; do shasum -a 256 "$file" >"$file.sha256"; done

if [ -n "${MAC_UPDATE_PRIVATE_KEY:-}" ]; then
  FEED="$(mktemp -d)"
  cp "$NAME.zip" "$FEED/"
  if [ -n "${PREVIOUS_ARCHIVES:-}" ]; then cp "$PREVIOUS_ARCHIVES"/*.zip "$FEED/" 2>/dev/null || true; fi
  PREFIX="${MAC_DOWNLOAD_PREFIX:-https://github.com/Mirantis/prism/releases/download/$VERSION/}"
  TOOLS="$(find "$DERIVED/SourcePackages/artifacts" -type f -name generate_appcast -not -path '*old_dsa*' | head -1)"
  printf '%s' "$MAC_UPDATE_PRIVATE_KEY" | "$TOOLS" --ed-key-file - --download-url-prefix "$PREFIX" --link https://github.com/Mirantis/prism \
    --maximum-versions 1 -o prism-mac-appcast.xml "$FEED"
  find "$FEED" -name '*.delta' -exec cp {} . \;
  rm -rf "$FEED"
fi
du -h ./*.zip ./*.dmg ./*.xml ./*.delta 2>/dev/null || true
