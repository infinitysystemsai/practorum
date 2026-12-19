#!/bin/sh
# The Python the app ships to run its engine: a pinned python-build-standalone release, checked against its SHA-256,
# with what the engine does not use taken out, put in desktop/src-tauri/python (gitignored) for `tauri build`.
# Usage: fetch-python.sh [target triple]   (default: TAURI_ENV_TARGET_TRIPLE, else this machine)
# macOS: with APPLE_SIGNING_IDENTITY set (its certificate in a keychain), every binary in it is signed with that
# identity, the hardened runtime and a timestamp, as notarization needs; the bundler signs only the app's own binary.
set -eu

VERSION=3.12.16
RELEASE=20261215
desktop=$(cd "$(dirname "$0")/.." && pwd)
out="$desktop/src-tauri/python"

target=${1:-${TAURI_ENV_TARGET_TRIPLE:-}}
if [ -z "$target" ]; then
    case "$(uname -s)-$(uname -m)" in
        Darwin-arm64) target=aarch64-apple-darwin ;;
        Darwin-x86_64) target=x86_64-apple-darwin ;;
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Linux-aarch64) target=aarch64-unknown-linux-gnu ;;
        *) echo "fetch-python: no bundled Python for $(uname -s) $(uname -m)" >&2; exit 1 ;;
    esac
fi
# from the release's SHA256SUMS
case "$target" in
    aarch64-apple-darwin) sha=608715a9847420a9928bdf8d2fb8138b85fdd688880a5f957c25513160597255 ;;
    x86_64-apple-darwin) sha=c6383b7e07bfda82bde259e716b1a66b57e794601bc883c4a60a14d5685fa995 ;;
    x86_64-unknown-linux-gnu) sha=482ab7e324d42b0701f9ae88a8a86e9591b84a9a89d69e91d760796474609aad ;;
    aarch64-unknown-linux-gnu) sha=377068f63325422b75679c9c1b3f9a73d5630ea545b289cfe4bc6b969dfd1c20 ;;
    *) echo "fetch-python: no bundled Python for $target" >&2; exit 1 ;;
esac
name="cpython-$VERSION+$RELEASE-$target-install_only_stripped.tar.gz"
sign=""
case "$target" in *-apple-darwin) sign=${APPLE_SIGNING_IDENTITY:-} ;; esac
stamp="$name ${sign:-unsigned}"
if [ "$(cat "$out/.fetched" 2>/dev/null)" = "$stamp" ]; then
    echo "fetch-python: $out is up to date ($name)"
    exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "fetch-python: downloading $name"
curl -fsSL --retry 3 -o "$tmp/python.tar.gz" "https://github.com/astral-sh/python-build-standalone/releases/download/$RELEASE/$name"
if command -v sha256sum >/dev/null 2>&1; then got=$(sha256sum "$tmp/python.tar.gz"); else got=$(shasum -a 256 "$tmp/python.tar.gz"); fi
if [ "${got%% *}" != "$sha" ]; then
    echo "fetch-python: SHA-256 mismatch for $name: got ${got%% *}, want $sha" >&2
    exit 1
fi
mkdir "$tmp/x"
tar -xzf "$tmp/python.tar.gz" -C "$tmp/x"
py="$tmp/x/python"
lib="$py/lib/python3.12"

# The engine is stdlib only and never needs a GUI, pip, tests, headers or docs. The interpreter is linked statically,
# so the libpython copies go too.
rm -rf "$py/include" "$py/share" "$py/lib/pkgconfig" "$py/lib"/libpython3* "$py/lib"/libtcl* "$py/lib"/tcl* \
    "$py/lib"/tk* "$py/lib"/itcl* "$py/lib"/thread* "$lib"/config-3.12-* "$lib"/site-packages/pip* \
    "$lib"/test "$lib"/idlelib "$lib"/tkinter "$lib"/turtledemo "$lib"/turtle.py "$lib"/ensurepip "$lib"/lib2to3 \
    "$lib"/pydoc_data "$lib"/lib-dynload/_tkinter.* "$lib"/lib-dynload/_xxtestfuzz.* "$lib"/lib-dynload/xxsubtype.*
# One real binary, bin/python3, and no symbolic links: the bundler copies files, not links.
mv "$py/bin/python3.12" "$tmp/python3"
rm -rf "$py/bin"
mkdir "$py/bin"
mv "$tmp/python3" "$py/bin/python3"
find "$py" -type l -exec rm -f {} +

if [ -n "$sign" ]; then
    find "$py" -type f \( -perm -u+x -o -name '*.so' -o -name '*.dylib' \) | while read -r f; do
        if file -b "$f" | grep -q Mach-O; then
            codesign --force --timestamp --options runtime --sign "$sign" "$f"
        fi
    done
    echo "fetch-python: signed its binaries as $sign"
fi

# Where it can run here: compile the standard library once (the engine runs with -B, so it would compile what it
# imports at every start, about 0.15 s), then check that the engine still imports with what is left.
case "$(uname -s)-$(uname -m)-$target" in
    Darwin-arm64-aarch64-apple-darwin|Darwin-x86_64-x86_64-apple-darwin|Linux-x86_64-x86_64-unknown-linux-gnu|Linux-aarch64-aarch64-unknown-linux-gnu)
        "$py/bin/python3" -I -m compileall -q -j0 --invalidation-mode unchecked-hash "$lib" >/dev/null
        (cd "$desktop/.." && "$py/bin/python3" -B -c "import ssl, sqlite3, practorum.cli, practorum.engine.cli_agent") ;;
esac

echo "$stamp" > "$py/.fetched"
rm -rf "$out"
mv "$py" "$out"
echo "fetch-python: $out ready ($(du -sh "$out" | cut -f1))"
