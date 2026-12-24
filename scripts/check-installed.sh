#!/bin/sh
# Installs the unpacked archive of a release as get.sh does, and runs it. release.yml uses it on a
# system that didn't build the archive, Linux or macOS.
#
#   sh scripts/check-installed.sh <folder> <tag>
set -eu

mkdir -p "$HOME"
COMPOTE_FROM="$1" sh "$(dirname "$0")/get.sh"
compote="$HOME/.local/bin/compote"
printed="$("$compote" --version)"
[ "$printed" = "compote $2" ] || { echo "error: compote --version printed $printed" >&2; exit 1; }
"$HOME/.local/lib/compote/compote-device" --help >/dev/null

# Exit status 1 means problems found, expected here (no Swift, no login); a missing library or a
# crash exits otherwise.
status=0
report="$("$compote" doctor --no-devices)" || status=$?
printf '%s\n' "$report"
[ "$status" -le 1 ] || { echo "error: compote doctor exited with $status" >&2; exit 1; }
case "$report" in
    *"compote-adi $2 found"*) ;;
    *) echo "error: compote doesn't find compote-adi" >&2; exit 1 ;;
esac
