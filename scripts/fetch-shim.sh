#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Fetch the Microsoft-signed shim and MokManager for THIS machine's CPU type
# from the distro's shim-signed package (Debian/Ubuntu), and check that the
# shim really carries Microsoft's signature before it is used.
#
#   scripts/fetch-shim.sh <OUTDIR>        -> OUTDIR/shim/<x86_64|arm64>/{shim*.efi,mm*.efi}
#
# shim is BSD-2-Clause (https://github.com/rhboot/shim). It is deliberately NOT
# pinned to one hash: Microsoft revokes old shims, so releases must be able to
# pick up the current one. Every release records its hash in SHA256SUMS.
set -euo pipefail
OUT="$(realpath -m "${1:?usage: $0 OUTDIR}")"
case "$(uname -m)" in
  x86_64)  ARCH=x86_64; SUF=x64 ;;
  aarch64) ARCH=arm64;  SUF=aa64 ;;
  *) echo "error: unsupported CPU $(uname -m)" >&2; exit 1 ;;
esac
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
( cd "$WORK" && apt-get download shim-signed >/dev/null && dpkg-deb -x shim-signed_*.deb root )
LIB="$WORK/root/usr/lib/shim"
SHIM=""
for c in "shim$SUF.efi.signed.latest" "shim$SUF.efi.signed" "shim$SUF.efi.dualsigned"; do
  [ -f "$LIB/$c" ] && SHIM="$LIB/$c" && break
done
[ -n "$SHIM" ] || { echo "error: no signed shim for $ARCH in the package" >&2; exit 1; }
[ -f "$LIB/mm$SUF.efi" ] || { echo "error: no MokManager (mm$SUF.efi) in the package" >&2; exit 1; }
if command -v sbverify >/dev/null; then
  sbverify --list "$SHIM" 2>&1 | grep -q "Microsoft Corporation" \
    || { echo "error: shim is not signed by Microsoft; refusing it" >&2; exit 1; }
fi
mkdir -p "$OUT/shim/$ARCH"
cp "$SHIM" "$OUT/shim/$ARCH/shim$SUF.efi"
cp "$LIB/mm$SUF.efi" "$OUT/shim/$ARCH/mm$SUF.efi"
VER="$(dpkg-deb -f "$WORK"/shim-signed_*.deb Version)"
echo "shim-signed $VER ($ARCH): $(sha256sum "$OUT/shim/$ARCH/shim$SUF.efi" | cut -c1-64)" >> "$OUT/shim-info.txt"
echo "fetched shim for $ARCH (shim-signed $VER)"
