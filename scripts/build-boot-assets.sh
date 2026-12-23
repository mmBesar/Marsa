#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build Marsa's boot assets from the GRUB platform packages installed here.
#
#   scripts/build-boot-assets.sh [OUTDIR]        (default: ./assets)
#
# Needs: grub-mkimage (grub2-common / grub-common), plus whichever platform
# packages you want images for:
#   Debian/Ubuntu: grub-efi-amd64-bin grub-efi-arm64-bin grub-pc-bin
#   Fedora:        grub2-efi-x64-modules grub2-efi-aa64-modules grub2-pc-modules
# Targets whose modules are not installed are skipped with a message.
# Secure Boot assets also need: curl patch gawk bison flex gettext autoconf automake
# python3 pkg-config (GRUB build) and sbsigntool (checks the shim), see CI.
set -euo pipefail

OUT="${1:-assets}"
GRUB_LIB="${GRUB_LIB:-}"
FONT="${GRUB_FONT:-}"
PREFIX="/marsa/grub"

MKIMAGE="$(command -v grub-mkimage || command -v grub2-mkimage || true)"
[ -n "$MKIMAGE" ] || { echo "error: grub-mkimage not found" >&2; exit 1; }

if [ -z "$GRUB_LIB" ]; then
  for d in /usr/lib/grub /usr/lib64/grub /usr/lib/grub2 /usr/lib64/grub2; do
    [ -d "$d" ] && GRUB_LIB="$d" && break
  done
fi
[ -n "$GRUB_LIB" ] || { echo "error: cannot find GRUB platform modules (set GRUB_LIB)" >&2; exit 1; }

if [ -z "$FONT" ]; then
  for f in /usr/share/grub/unicode.pf2 /usr/share/grub2/unicode.pf2 /boot/grub/fonts/unicode.pf2; do
    [ -f "$f" ] && FONT="$f" && break
  done
fi
[ -n "$FONT" ] || { echo "error: unicode.pf2 not found (set GRUB_FONT)" >&2; exit 1; }

# Modules every target gets (filtered to what exists for that target).
COMMON="normal configfile test regexp echo ls cat help true sleep halt reboot minicmd gzio \
part_msdos part_gpt fat exfat ntfs ext2 btrfs xfs iso9660 udf loopback \
search search_label search_fs_uuid search_fs_file probe blocklist linux chain boot \
serial terminal terminfo all_video video video_fb font gfxterm gfxmenu png \
gettext read loadenv"

pick_modules() { # $1 = target dir, rest = extra modules
  local dir="$1"; shift
  local out=""
  for m in $COMMON "$@"; do
    [ -f "$dir/$m.mod" ] && out="$out $m"
  done
  echo "$out"
}

rm -rf "$OUT"
mkdir -p "$OUT/fonts"
cp "$FONT" "$OUT/fonts/unicode.pf2"
built=()

build_efi() { # target outfile extra-modules...
  local target="$1" file="$2"; shift 2
  local dir="$GRUB_LIB/$target"
  if [ ! -d "$dir" ]; then echo "skip: $target (modules not installed)"; return; fi
  mkdir -p "$OUT/$(dirname "$file")"
  # shellcheck disable=SC2046
  "$MKIMAGE" -O "$target" -d "$dir" -p "$PREFIX" -o "$OUT/$file" $(pick_modules "$dir" "$@")
  echo "built: $file ($(stat -c %s "$OUT/$file") bytes)"
  built+=("$target")
}

# EFI loaders. By default they are built from the pinned GRUB source with
# Marsa's owner-trust patch (needed for Secure Boot), for this machine's CPU
# type only: run this on an x86_64 machine for x86_64-efi and on an ARM64
# machine for arm64-efi (CI does both and merges). MARSA_GRUB_FROM_DISTRO=1
# uses the distro's own GRUB modules instead: quicker, but no Secure Boot.
HERE="$(cd "$(dirname "$0")" && pwd)"
build_efi_patched() { # target outfile
  local target="$1" file="$2"
  "$HERE/build-grub-efi.sh" "$target" "$OUT/$file"
  echo "owner-trust GRUB 2.12 (patches/grub)" > "$OUT/$(dirname "$file")/OWNER-TRUST"
  built+=("$target")
}
if [ "${MARSA_GRUB_FROM_DISTRO:-0}" = 1 ]; then
  build_efi x86_64-efi x86_64-efi/BOOTX64.EFI efi_gop efi_uga efifwsetup
  build_efi arm64-efi  arm64-efi/BOOTAA64.EFI  efi_gop efifwsetup
else
  case "$(uname -m)" in
    x86_64)  build_efi_patched x86_64-efi x86_64-efi/BOOTX64.EFI ;;
    aarch64) build_efi_patched arm64-efi  arm64-efi/BOOTAA64.EFI ;;
  esac
  if [ "${MARSA_NO_SHIM:-0}" != 1 ]; then "$HERE/fetch-shim.sh" "$OUT" || echo "warning: no shim; Secure Boot sticks will not be possible from these assets"; fi
fi

# BIOS. On an x86_64 machine it is built from the same patched GRUB source as the
# EFI loader (so BIOS gets the same boot features); MARSA_GRUB_FROM_DISTRO=1 or a
# build machine that cannot do it falls back to the distro's modules.
if [ "${MARSA_GRUB_FROM_DISTRO:-0}" != 1 ] && [ "$(uname -m)" = x86_64 ] \
   && "$HERE/build-grub-efi.sh" i386-pc "$OUT/i386-pc"; then
  echo "owner-trust GRUB 2.12 (patches/grub)" > "$OUT/i386-pc/OWNER-TRUST"
  built+=("i386-pc")
else
  PC="$GRUB_LIB/i386-pc"
  if [ -d "$PC" ] && [ -f "$PC/boot.img" ]; then
    mkdir -p "$OUT/i386-pc"
    cp "$PC/boot.img" "$OUT/i386-pc/boot.img"
    # The ESP is always partition 2 in Marsa's layouts.
    # shellcheck disable=SC2046
    "$MKIMAGE" -O i386-pc -d "$PC" -p "(,msdos2)$PREFIX" -o "$OUT/i386-pc/core-msdos.img" $(pick_modules "$PC" biosdisk vbe vga video_bochs video_cirrus)
    # shellcheck disable=SC2046
    "$MKIMAGE" -O i386-pc -d "$PC" -p "(,gpt2)$PREFIX"   -o "$OUT/i386-pc/core-gpt.img"   $(pick_modules "$PC" biosdisk vbe vga video_bochs video_cirrus)
    echo "built: i386-pc core images from the distro ($(stat -c %s "$OUT/i386-pc/core-msdos.img") / $(stat -c %s "$OUT/i386-pc/core-gpt.img") bytes)"
    built+=("i386-pc")
  else
    echo "skip: i386-pc (modules not installed)"
  fi
fi

[ "${#built[@]}" -gt 0 ] || { echo "error: nothing was built" >&2; exit 1; }

{
  echo "marsa boot assets"
  echo "built: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "grub-mkimage: $("$MKIMAGE" --version)"
  echo "targets: ${built[*]}"
  if command -v dpkg-query >/dev/null 2>&1; then
    dpkg-query -W -f='package: ${Package} ${Version}\n' grub-efi-amd64-bin grub-efi-arm64-bin grub-pc-bin grub-common 2>/dev/null || true
  fi
} > "$OUT/BUILD-INFO.txt"

( cd "$OUT" && find . -type f ! -name SHA256SUMS | sort | sed 's#^\./##' | xargs sha256sum > SHA256SUMS )
echo "wrote $OUT/SHA256SUMS ($(wc -l < "$OUT/SHA256SUMS") files)"
