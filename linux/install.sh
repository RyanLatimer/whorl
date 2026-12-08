#!/bin/sh
# Installs Whorl for this user, so .whorl files open in it. Builds it first if it didn't come built.
set -eu
cd "$(dirname "$0")"
bin=whorl icon=icon.svg
if [ ! -x whorl ]; then
    (cd .. && cargo build --release --locked)
    bin=../target/release/whorl icon=../assets/icon.svg
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 "$bin" "$HOME/.local/bin/whorl"
install -Dm644 "$icon" "$data/icons/hicolor/scalable/apps/whorl.svg"
install -Dm644 whorl.xml "$data/mime/packages/whorl.xml"
install -Dm644 whorl.desktop "$data/applications/whorl.desktop"
# The desktop may not have ~/.local/bin on its path.
sed -i "s|^Exec=whorl|Exec=\"$HOME/.local/bin/whorl\"|" "$data/applications/whorl.desktop"
update-mime-database "$data/mime" || true
update-desktop-database "$data/applications" || true
xdg-mime default whorl.desktop text/x-whorl || true
echo "Installed. Open Whorl from your apps, or run ~/.local/bin/whorl."
