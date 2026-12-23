#!/usr/bin/env bash
# Has Apple's CoreUI read the Assets.car files compote writes, on a Mac. A catalog it does not
# expect makes it abort, which on an iPhone takes the icons of every app: see "Asset catalogs"
# in docs/how-it-works.md.
#
# First the witnesses: the file that crashed an iPhone must crash here too, and the same catalog
# compiled by Apple's actool must pass. Without them, a check that sees nothing would pass.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname)" = Darwin ] || { echo "this check needs a Mac" >&2; exit 2; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sw_vers
clang -fobjc-arc -O1 -o "$work/check" scripts/check-assets-car/main.m \
  -framework Foundation -framework CoreGraphics

failed=0
fail() { echo "FAILED: $*"; failed=1; }
# Its exit code, in $code. In a shell of its own, which says "Abort trap" and goes on.
run() {
  code=0
  ( "$work/check" "$@" ) || code=$?
}

echo "== the file that crashed an iPhone"
run rust/crates/compote/src/build/assets/fixtures/IconIndexOverflow.car icon:AppIcon
# 128 + SIGABRT
[ "$code" = 134 ] || fail "it exits with $code and not of SIGABRT: this check does not see the bug"

echo "== catalogs compiled by compote"
(cd rust && COMPOTE_SAMPLES="$work/samples" \
  cargo test --locked -p compote --bin compote writes_the_samples -- --ignored)

all=(icon:AppIcon icon:Other image:Logo image:Drawn image:Bubble
  color:Brand color:Gray color:System)
what() {
  case $1 in
    icon | variants) echo icon:AppIcon ;;
    alternates) echo icon:AppIcon icon:Other ;;
    colors) echo color:Brand color:Gray color:System ;;
    images) echo image:Logo image:Drawn image:Bubble ;;
    all) echo "${all[@]}" ;;
    *) return 1 ;;
  esac
}

echo "== the same catalogs compiled by actool"
# Its Assets.car for the sample $1, in $work/apple-$1. What CoreUI says of it is in apple-$1.txt.
apple() {
  mkdir "$work/apple-$1"
  xcrun actool --compile "$work/apple-$1" --platform iphoneos --minimum-deployment-target 17.0 \
    --target-device iphone --target-device ipad --app-icon AppIcon --include-all-app-icons \
    --output-partial-info-plist "$work/apple-$1/Info.plist" "$work/samples/$1.xcassets" \
    >"$work/actool.txt" || { cat "$work/actool.txt"; exit 1; }
  # shellcheck disable=SC2046 # a list
  run "$work/apple-$1/Assets.car" $(what "$1") >"$work/apple-$1.txt"
  cat "$work/apple-$1.txt"
  [ "$code" = 0 ] || fail "$1: actool's catalog exits with $code: this check asks for too much"
}
for name in icon variants alternates all; do
  echo "== $name, by actool"
  apple "$name"
done

count=0
for car in "$work"/samples/*.car; do
  name=$(basename "$car" .car)
  echo "== $name"
  count=$((count + 1))
  wanted=$(what "$name") || { fail "$name is not a sample this check knows"; continue; }
  # shellcheck disable=SC2086 # a list
  run "$car" $wanted >"$work/ours.txt"
  cat "$work/ours.txt"
  [ "$code" = 0 ] || fail "$name: CoreUI exits with $code"
  # The same icons in light, dark and tinted as from actool's catalog of the same images.
  if [ -e "$work/apple-$name.txt" ]; then
    grep -q '^look' "$work/apple-$name.txt" || fail "$name: actool's catalog has no look"
    diff <(grep '^look' "$work/apple-$name.txt") <(grep '^look' "$work/ours.txt") ||
      fail "$name: the icons are not those of actool's catalog"
  fi
  if ! assetutil --info "$car" >"$work/info.json" 2>"$work/info.txt"; then
    cat "$work/info.txt"
    fail "$name: assetutil can't read it"
    continue
  fi
  for item in $wanted; do
    grep -q "\"Name\" : \"${item#*:}\"" "$work/info.json" || fail "$name: assetutil has no $item"
  done
done
[ "$count" = 6 ] || fail "$count samples and not 6"
exit "$failed"
