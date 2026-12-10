#!/usr/bin/env bash
# Builds Whorl for the browser into server/web, where whorl-server serves it at /.
# Extra arguments go to Rune's web-build.sh (for example --dev --watch).
# A release build is tuned for size (opt-level z, panic=abort; the desktop
# profile is untouched), the JS and wasm get content-hash file names so they
# can be cached forever, every file gets .br/.gz copies for the server to
# negotiate, and the page plus service worker come from tools/index.html
# and tools/sw.js. --dev/--watch builds skip the release-only steps.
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

# Release-only steps below don't apply to --dev/--watch.
release=true
for arg in "$@"; do
    [[ $arg == --dev || $arg == --watch ]] && release=false
done

# Size over speed: the wasm is the load. (wasm-opt --opt shrinks the raw
# file but grows the compressed one, so it is off unless WHORL_WASM_OPT=1.)
opt_flag=()
if $release && command -v wasm-opt >/dev/null && [[ ${WHORL_WASM_OPT:-0} == 1 ]]; then
    opt_flag=(--opt)
fi
export CARGO_PROFILE_RELEASE_OPT_LEVEL=${CARGO_PROFILE_RELEASE_OPT_LEVEL:-z}
export CARGO_PROFILE_RELEASE_PANIC=${CARGO_PROFILE_RELEASE_PANIC:-abort}

# Font faces from an earlier build (Rune copies them only with embedded-fonts).
rm -f server/web/Inter-*.ttf

bash "$web_build" whorl --out server/web ${opt_flag[@]} "$@"

if ! $release; then
    sed -i 's|<title>Rune</title>|<title>Whorl</title>|' server/web/index.html
    exit 0
fi

web=server/web
shopt -s nullglob
# Last build's hashed files and compressed copies go, so nothing stale is served.
rm -f "$web"/app.*.js "$web"/app_bg.*.wasm
find "$web" -name '*.br' -delete -o -name '*.gz' -delete

hash_of() { sha256sum "$1" | cut -c1-12; }
wasm_hash=$(hash_of "$web/app_bg.wasm")
mv "$web/app_bg.wasm" "$web/app_bg.$wasm_hash.wasm"
sed -i "s/app_bg\\.wasm/app_bg.$wasm_hash.wasm/g" "$web/app.js"
js_hash=$(hash_of "$web/app.js")
mv "$web/app.js" "$web/app.$js_hash.js"

sed -e "s/__APP_JS__/app.$js_hash.js/g" -e "s/__WASM__/app_bg.$wasm_hash.wasm/g" \
    tools/index.html > "$web/index.html"

assets=$(python3 - "$web" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
keep = {".js", ".wasm", ".ttf"}
files = ["/index.html"] + [
    "/" + p.relative_to(root).as_posix()
    for p in sorted(root.rglob("*"))
    if p.is_file() and p.suffix in keep
]
print(json.dumps(files))
PY
)
sed -e "s/__CACHE__/whorl-$js_hash/" -e "s|__ASSETS__|$assets|" tools/sw.js > "$web/sw.js"

# Precompress: the server picks .br/.gz by Accept-Encoding.
python3 - "$web" <<'PY'
import gzip, pathlib, shutil, subprocess, sys
root = pathlib.Path(sys.argv[1])
keep = {".html", ".js", ".css", ".wasm", ".json", ".svg", ".txt", ".ttf", ".md"}
cli = shutil.which("brotli")
try:
    import brotli
except ImportError:
    brotli = None
if not cli and brotli is None:
    print("no brotli (CLI or module): serving gzip only", file=sys.stderr)
for p in sorted(root.rglob("*")):
    if not p.is_file() or p.suffix not in keep:
        continue
    data = p.read_bytes()
    p.with_name(p.name + ".gz").write_bytes(gzip.compress(data, 9, mtime=0))
    if cli:
        subprocess.run([cli, "-q", "11", "-f", str(p)], check=True)
    elif brotli is not None:
        p.with_name(p.name + ".br").write_bytes(brotli.compress(data, quality=11))
PY
raw=$(wc -c < "$web/app_bg.$wasm_hash.wasm")
br=$(wc -c < "$web/app_bg.$wasm_hash.wasm.br" 2>/dev/null || echo "?")
gz=$(wc -c < "$web/app_bg.$wasm_hash.wasm.gz")
echo "wasm: $raw raw, $br brotli, $gz gzip (app.$js_hash.js)"
