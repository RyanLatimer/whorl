#!/bin/sh
# Puts a finished Build run's downloads in the website's folder, with the signed list that Whorl
# reads to update itself. Commit and push the website to send it out.
#   ANDROID_HOME=~/Android/Sdk tools/publish.sh <run id> [website]
# The run is of the tag, so its jobs must have built: the release job isn't needed.
# The key is in ~/.config/whorl-release. Without it no update can be sent, so keep a copy safe.
set -eu
run=$1 site=${2:-$HOME/Projects/ryanlatimer.dev}
keys=${WHORL_KEYS:-$HOME/.config/whorl-release}
cd "$(dirname "$0")/.."
got=$(mktemp -d)
trap 'rm -rf "$got"' EXIT
[ "$(gh run view "$run" --json jobs -q '[.jobs[] | select(.name != "release") | .conclusion] | all(. == "success")')" = true ] || { echo "Run $run didn't pass." >&2; exit 1; }
# The version that was built, not the one being worked on.
commit=$(gh run view "$run" --json headSha -q .headSha)
version=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
gh run download "$run" -D "$got"
# Android is built unsigned in CI and signed here, with a key that never leaves this machine: an
# unsigned APK won't install. zipalign first, as signing settles the alignment.
tools=$(ls -d "${ANDROID_HOME:-$HOME/Android/Sdk}"/build-tools/*/ | sort -V | tail -1)
unsigned=$(find "$got" -name 'whorl-android-unsigned.apk')
[ -s "$unsigned" ] || { echo "The run has no whorl-android-unsigned.apk." >&2; exit 1; }
"$tools/zipalign" -f 4 "$unsigned" "$got/whorl-android-aligned.apk"
"$tools/apksigner" sign --ks "$keys/android.keystore" --ks-pass file:"$keys/android.pass" \
    --out "$got/whorl-android.apk" "$got/whorl-android-aligned.apk"
"$tools/apksigner" verify "$got/whorl-android.apk"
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
add android whorl-android.apk
add server whorl-server-linux-x86_64.tar.gz
add "" whorl-macos-apple-silicon.dmg
rsign sign -W -s "$keys/update.key" -p "$keys/update.pub" -x "$list.minisig" "$list" > /dev/null
rsign verify -p "$keys/update.pub" -x "$list.minisig" "$list" > /dev/null
find "$got" \( -name 'whorl-*.zip' -o -name 'whorl-*.xz' -o -name 'whorl-*.dmg' -o -name 'whorl-android.apk' -o -name 'whorl-server-*.tar.gz' -o -name 'latest.txt*' \) -type f -exec cp {} "$out/" \;
echo "Whorl $version is in $out. Build the website, then commit and push it."
