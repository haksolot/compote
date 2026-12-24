#!/usr/bin/env bash
# Fails when the repository holds the identifier (UDID) of a real iPhone, iPad or Apple Watch,
# or the Apple team ID of one of us: this repository is public, and a UDID names one device for
# good, a team ID one developer account.
#
#   scripts/check-identifiers.sh           the tracked files, as they are now
#   scripts/check-identifiers.sh <range>   what the commits of <range> add, even if a later
#                                          one removes it: origin/main..HEAD before a push
#
# In code, tests, docs and ank entries, write 00008030-001A2B3C4D5E802E and
# TEAMID1234 instead.
# Vendored code is left out: its identifiers are its authors'.

set -euo pipefail

# Made up, free to use.
MADE_UP='
00008030-001A2B3C4D5E802E
00008110-000000000000001E
00008110-001A2B3C00000000
'

# SHA-256 of the real ones published before this check existed, in ank entries that can't be
# rewritten. They pass there and nowhere else. Never add one.
PUBLISHED='
77e4534b1d19464b0a1108907dad8a03e4d72baabaca130f1b894227c2498ac8
3fc3bdd2b0a7037773d86955822c77ec1e8833031101e129b6fda43c66209a1c
'

# SHA-256 of our team IDs: ten letters and digits look like many other things, so only known ones
# are found. The ank entries published with one can't be rewritten: they pass when the tracked
# files are read, not in a range of commits.
TEAMS='
7bb9bf2a674d37ea313d9dc7a2b03e4fd8d19888619086d6821b6542742e50f0
'

TEAM='[0-9A-Za-z]{10}'
UDID='[0-9A-Fa-f]{8}-[0-9A-Fa-f]{16}'
FILES=(':/' ':(top,exclude,glob)rust/crates/*/vendor/**')

cd "$(git rev-parse --show-toplevel)"

# Lines of <place><tab><text>.
if [ $# -gt 0 ]; then
  git rev-list "$@" -- >/dev/null
  # The messages of all the commits, then what they add; a merge adds what neither side had.
  lines=$(
    git log --format='commit %h%n%B' "$@" -- | awk '
      /^commit [0-9a-f]+$/ { place = $2; next }
                           { print place " message\t" $0 }'
    git log -p --diff-merges=cc --no-color --no-ext-diff --format='commit %h' "$@" -- "${FILES[@]}" | awk '
      /^commit [0-9a-f]+$/ { place = $2; next }
      /^\+\+\+ /           { file = substr($0, 7); next }
      /^\+/                { print place " " file "\t" $0 }'
  )
else
  lines=$(git grep -InE "$UDID|$TEAM" -- "${FILES[@]}" | sed -E 's/^([^:]*:[0-9]+):/\1\t/' || true)
fi

found=0
while IFS=$'\t' read -r place text; do
  for udid in $(grep -oE "(^|[^0-9A-Fa-f])$UDID([^0-9A-Fa-f]|$)" <<<"$text" | grep -oE "$UDID" | tr a-f A-F | sort -u); do
    grep -qxF "$udid" <<<"$MADE_UP" && continue
    if [[ $place == *.ank/* ]] && grep -qxF "$(printf %s "$udid" | sha256sum | cut -d' ' -f1)" <<<"$PUBLISHED"; then
      continue
    fi
    # Its end only: CI's output is public too.
    echo "$place: the identifier of a real device, ending in ${udid: -4}" >&2
    found=1
  done
done < <(grep -E "$UDID" <<<"$lines" || true)

# In capitals or not. Each distinct one is hashed once, if it has both letters and digits.
while IFS= read -r place; do
  [[ $# -eq 0 && $place == .ank/* ]] && continue
  echo "$place: the team ID of a real developer account" >&2
  found=1
done < <(TEAMS="$TEAMS" perl -MDigest::SHA=sha256_hex -ne '
  BEGIN { %team = map { $_ => 1 } split " ", $ENV{TEAMS} }
  ($place, $text) = split /\t/, $_, 2;
  while (($text // "") =~ /(?<![0-9A-Za-z])(?=[A-Za-z]*[0-9])(?=[0-9]*[A-Za-z])([0-9A-Za-z]{10})(?![0-9A-Za-z])/g) {
    $id = uc $1;
    $real{$id} //= $team{sha256_hex($id)} // 0;
    if ($real{$id}) { print "$place\n"; last }
  }' <<<"$lines")

if [ $found = 1 ]; then
  echo "Use 00008030-001A2B3C4D5E802E and TEAMID1234 instead. If a commit not pushed yet holds one, rewrite that commit." >&2
  exit 1
fi
echo "No identifier of a real device."
