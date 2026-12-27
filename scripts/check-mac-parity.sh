#!/usr/bin/env bash
#
# Fail when a change to the web UI's screens comes without a change to the Mac app or to mac/docs/PARITY.md.
#
#   scripts/check-mac-parity.sh <base> <head>
#
# Env:
#   IS_UNAFFECTED    `true` when the pull request has the label `mac-unaffected`
set -euo pipefail

files="$(git diff --name-only "$1" "$2")"
# A test of a screen changes no feature.
web="$(grep -E '^web/src/(routes|components)/' <<<"$files" | grep -vE '\.(test|spec)\.tsx?$|/__tests__/' || true)"
[ -n "$web" ] || exit 0
! grep -qE '^mac/(Sources/|App/|docs/PARITY\.md$)' <<<"$files" || exit 0
if [ "${IS_UNAFFECTED:-}" = true ]; then
  echo "The label mac-unaffected says that no feature changed."
  exit 0
fi

echo "::error::This pull request changes the web UI and leaves the Mac app as it is."
printf 'Changed screens:\n%s\n\n' "$web"
cat <<'TEXT'
Do one of these:
  - Make the same feature in mac/.
  - Record the difference and its reason in mac/docs/PARITY.md.
  - Add the label mac-unaffected when the change adds or changes no feature.
TEXT
exit 1
