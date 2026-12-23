#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build Marsa's EFI GRUB from the pinned upstream source plus our patch.
#
#   scripts/build-grub-efi.sh <x86_64-efi|arm64-efi> <output.efi>
#   scripts/build-grub-efi.sh i386-pc <output-dir>      (BIOS: boot.img + core images)
#
# Needs: gcc make bison flex gawk gettext autoconf automake python3 pkg-config
#        curl xz-utils patch
# On an ARM64 machine build arm64-efi, on x86_64 build x86_64-efi (no cross compiler needed).
set -euo pipefail

TARGET="${1:?usage: $0 <x86_64-efi|arm64-efi> <output.efi>}"
OUTFILE="$(realpath -m "${2:?usage: $0 <target> <output.efi>}")"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
PREFIX="/marsa/grub"

# Pinned source. Override GRUB_TARBALL to use a local copy with the same hash.
GRUB_URL="${GRUB_URL:-https://archive.ubuntu.com/ubuntu/pool/main/g/grub2/grub2_2.12.orig.tar.xz}"
GRUB_SHA256="f3c97391f7c4eaa677a78e090c7e97e6dc47b16f655f04683ebd37bef7fe0faa"
CACHE="${GRUB_CACHE:-${TMPDIR:-/tmp}/marsa-grub-cache}"
mkdir -p "$CACHE"

case "$TARGET" in
  x86_64-efi) CPU=x86_64;  EXTRA="efi_uga"; PLAT=efi ;;
  arm64-efi)  CPU=aarch64; EXTRA="";        PLAT=efi ;;
  i386-pc)    CPU=i386;    EXTRA="biosdisk vbe vga video_bochs video_cirrus"; PLAT=pc ;;
  *) echo "error: unknown target $TARGET" >&2; exit 1 ;;
esac

TARBALL="${GRUB_TARBALL:-$CACHE/grub-2.12.tar.xz}"
if [ ! -f "$TARBALL" ]; then
  curl -fsSL --retry 3 -o "$TARBALL.part" "$GRUB_URL"
  mv "$TARBALL.part" "$TARBALL"
fi
echo "$GRUB_SHA256  $TARBALL" | sha256sum -c - >/dev/null \
  || { echo "error: GRUB source tarball does not match the pinned SHA-256" >&2; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
tar -C "$WORK" -xf "$TARBALL"
SRC="$WORK/grub-2.12"
for p in "$HERE"/patches/grub/*.patch; do
  patch -d "$SRC" -p1 --silent < "$p"
done
touch "$SRC/grub-core/extra_deps.lst"   # missing from the tarball, make wants it

mkdir "$WORK/build" && cd "$WORK/build"
"$SRC/configure" --with-platform="$PLAT" --target="$CPU" \
  --disable-werror --disable-nls --disable-grub-mkfont --disable-grub-themes \
  --disable-grub-emu-sdl --disable-grub-emu-pci >configure.log 2>&1 || { tail -30 configure.log; exit 1; }
make -j"$(nproc)" >make.log 2>&1 || { tail -40 make.log; exit 1; }

MODS=""
for m in normal configfile test regexp echo ls cat help true sleep halt reboot minicmd gzio \
  part_msdos part_gpt fat exfat ntfs ext2 btrfs xfs iso9660 udf loopback \
  search search_label search_fs_uuid search_fs_file probe blocklist linux chain boot \
  serial terminal terminfo all_video video video_fb font gfxterm gfxmenu png \
  gettext read loadenv efi_gop efifwsetup $EXTRA; do
  [ -f "grub-core/$m.mod" ] && MODS="$MODS $m"
done

if [ "$TARGET" = i386-pc ]; then
  # BIOS: every module is baked into the core image; the ESP is partition 2.
  mkdir -p "$OUTFILE"
  cp grub-core/boot.img "$OUTFILE/boot.img"
  ./grub-mkimage -O i386-pc -d grub-core -p "(,msdos2)$PREFIX" -o "$OUTFILE/core-msdos.img" $MODS
  ./grub-mkimage -O i386-pc -d grub-core -p "(,gpt2)$PREFIX"   -o "$OUTFILE/core-gpt.img"   $MODS
  echo "built: BIOS images in $OUTFILE (core $(stat -c %s "$OUTFILE/core-gpt.img") bytes), GRUB 2.12 + Marsa patches"
  exit 0
fi

mkdir -p "$(dirname "$OUTFILE")"
./grub-mkimage --disable-shim-lock --sbat "$HERE/patches/grub/sbat.csv" \
  -O "$TARGET" -d grub-core -p "$PREFIX" -o "$OUTFILE" $MODS
echo "built: $OUTFILE ($(stat -c %s "$OUTFILE") bytes), GRUB 2.12 + Marsa owner-trust patch"
