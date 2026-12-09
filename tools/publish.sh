#!/bin/sh
# Puts a finished Build run's downloads in the website's folder, with the signed list that Whorl
# reads to update itself. Commit and push the website to send it out.
#   tools/publish.sh <run id> [website]
# The key is in ~/.config/whorl-release. Without it no update can be sent, so keep a copy safe.
set -eu
run=$1 site=${2:-$HOME/Projects/ryanlatimer.dev}
keys=${WHORL_KEYS:-$HOME/.config/whorl-release}
cd "$(dirname "$0")/.."
got=$(mktemp -d)
trap 'rm -rf "$got"' EXIT
[ "$(gh run view "$run" --json conclusion -q .conclusion)" = success ] || { echo "Run $run didn't pass." >&2; exit 1; }
# The version that was built, not the one being worked on.
commit=$(gh run view "$run" --json headSha -q .headSha)
version=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
gh run download "$run" -D "$got"
out=$site/public/whorl
list=$got/latest.txt
echo "version $version" > "$list"
add() {
    file=$(find "$got" -name "$2")
    [ -s "$file" ] || { echo "The run has no $2." >&2; exit 1; }
    [ -z "$1" ] || echo "$1 $(sha256sum "$file" | cut -d' ' -f1) $2" >> "$list"
}
add macos whorl-macos-apple-silicon.zip
add windows whorl-windows-x86_64.zip
add linux whorl-linux-x86_64.tar.xz
add "" whorl-macos-apple-silicon.dmg
rsign sign -W -s "$keys/update.key" -p "$keys/update.pub" -x "$list.minisig" "$list" > /dev/null
rsign verify -p "$keys/update.pub" -x "$list.minisig" "$list" > /dev/null
find "$got" \( -name 'whorl-*.zip' -o -name 'whorl-*.xz' -o -name 'whorl-*.dmg' -o -name 'latest.txt*' \) -type f -exec cp {} "$out/" \;
echo "Whorl $version is in $out. Build the website, then commit and push it."
