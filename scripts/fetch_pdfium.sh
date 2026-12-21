#!/usr/bin/env bash
# Downloads Pdfium for Windows into vendor/pdfium/. The version is pinned here, and only here.
set -euo pipefail

VERSION=8206
SHA256=6b24b1d1247e2471ef90042546ec8500bffc3d6948b03c367bc148e87dd45489

cd "$(dirname "${BASH_SOURCE[0]}")/.."
archive="$(mktemp)"
trap 'rm -f "$archive"' EXIT
curl -fsSLo "$archive" "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F${VERSION}/pdfium-win-x64.tgz"
echo "${SHA256}  ${archive}" | sha256sum -c - >/dev/null
mkdir -p vendor/pdfium
tar -xzf "$archive" -C vendor/pdfium
echo "Pdfium ${VERSION} is in vendor/pdfium"
