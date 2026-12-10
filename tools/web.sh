#!/usr/bin/env bash
# Builds Whorl for the browser into server/web, where whorl-server serves it at /.
# Extra arguments go to Rune's web-build.sh (for example --dev --watch).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo_home=${CARGO_HOME:-$HOME/.cargo}
# Fetch first, so Rune's checkout (with web-build.sh in it) is there even on a fresh machine.
cargo fetch >/dev/null 2>&1 || true
web_build=$(find "$cargo_home/git/checkouts" -maxdepth 4 -path '*/scripts/web-build.sh' 2>/dev/null | grep '/rune-' | sort | tail -n 1)
if [[ -z $web_build ]]; then
    echo "Rune's scripts/web-build.sh not found under $cargo_home/git/checkouts (cargo fetch first)." >&2
    exit 1
fi

# The wasm target and the wasm-bindgen CLI at the version Cargo.lock pins.
rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
if ! command -v wasm-bindgen >/dev/null; then
    version=$(python3 -c 'import tomllib,sys; print(next(p["version"] for p in tomllib.load(open(sys.argv[1],"rb"))["package"] if p["name"]=="wasm-bindgen"))' Cargo.lock)
    cargo install wasm-bindgen-cli --version "$version" --locked
fi

bash "$web_build" whorl --out server/web "$@"
sed -i 's|<title>Rune</title>|<title>Whorl</title>|' server/web/index.html
