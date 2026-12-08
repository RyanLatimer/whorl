#!/bin/sh
# Builds Whorl and installs it for this user, so .whorl files open in it.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 target/release/whorl "$HOME/.local/bin/whorl"
install -Dm644 assets/icon.svg "$data/icons/hicolor/scalable/apps/whorl.svg"
install -Dm644 linux/whorl.xml "$data/mime/packages/whorl.xml"
install -Dm644 linux/whorl.desktop "$data/applications/whorl.desktop"
# The desktop may not have ~/.local/bin on its path.
sed -i "s|^Exec=whorl|Exec=\"$HOME/.local/bin/whorl\"|" "$data/applications/whorl.desktop"
update-mime-database "$data/mime" || true
update-desktop-database "$data/applications" || true
xdg-mime default whorl.desktop text/x-whorl || true
echo "Installed. Run whorl, or open a .whorl file."
