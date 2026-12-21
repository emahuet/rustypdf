#!/usr/bin/env bash
# From WSL: builds rustyPDF and installs it in %LOCALAPPDATA%\rustypdf (or the folder given
# as argument). A window already open keeps running the old version until it is closed.
set -euo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -n "${1:-}" ]; then
    DEST="$1"
else
    DEST="$(wslpath "$(cmd.exe /c 'echo %LOCALAPPDATA%' 2>/dev/null | tr -d '\r')")/rustypdf"
fi

cd "$SRC"
[ -f vendor/pdfium/bin/pdfium.dll ] || scripts/fetch_pdfium.sh
cargo build --release --locked

mkdir -p "$DEST"
# Windows does not let a running exe or a loaded dll be replaced, but they can be renamed.
# The renamed ones go at the next install, once nothing uses them.
rm -f "$DEST"/*.old-* "$DEST/rustypdf.old.exe" 2>/dev/null || true
install_file() {
    local new="$1" old
    old="$DEST/$(basename "$1")"
    cmp -s "$new" "$old" && return
    if [ -f "$old" ]; then
        mv "$old" "$old.old-$(date +%s)"
    fi
    cp "$new" "$DEST/"
}
install_file vendor/pdfium/bin/pdfium.dll
install_file target/x86_64-pc-windows-gnu/release/rustypdf.exe
echo "installed in $DEST"
