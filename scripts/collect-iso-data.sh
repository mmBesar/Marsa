#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Collects the small boot-related files from ISOs (menus, the installer's start
# script, file lists, and for Debian the kernel plus two module packages) so a
# Marsa profile can be written for them. Nothing is changed on your system and no
# whole ISO is copied.
#
#   bash collect-iso-data.sh [--boot-files] alpine.iso nixos.iso ...
#
# --boot-files also copies the kernel and initrd (up to ~100 MB each) so the boot can
# be reproduced and tested without the whole ISO.
#
# Needs: xorriso, python3, and gzip/xz/zstd for the initrd formats the ISO uses.
set -u
BOOTFILES=0
if [ "${1:-}" = "--boot-files" ]; then BOOTFILES=1; shift; fi
[ $# -ge 1 ] || { echo "usage: $0 file.iso [more.iso ...]"; exit 1; }
command -v xorriso >/dev/null || { echo "xorriso is needed (sudo dnf install xorriso)"; exit 1; }
command -v python3 >/dev/null || { echo "python3 is needed"; exit 1; }

OUT="$(mktemp -d)/marsa-iso-data"
mkdir -p "$OUT"
HERE="$(mktemp -d)"

# Reads a (possibly compressed) initramfs and saves its file list, `init` and the
# small shell scripts inside it.
cat >"$HERE/initrd.py" <<'PY'
import sys, os, gzip, lzma, subprocess, io
src, dest = sys.argv[1], sys.argv[2]
raw = open(src, 'rb').read()

def decomp(b):
    if b[:2] == b'\x1f\x8b':
        return gzip.decompress(b)
    if b[:6] == b'\xfd7zXZ\x00':
        return lzma.decompress(b)
    if b[:4] == b'\x28\xb5\x2f\xfd':
        return subprocess.run(['zstd', '-dc'], input=b, capture_output=True).stdout
    if b[:4] in (b'\x04\x22\x4d\x18', b'\x02\x21\x4c\x18'):
        return subprocess.run(['lz4', '-dc'], input=b, capture_output=True).stdout
    return b

def segments(b):
    """Yield decompressed cpio data; handles several archives glued together."""
    pos = 0
    out = []
    while pos < len(b):
        if b[pos:pos+6] == b'070701':
            # an uncompressed cpio archive: walk to its trailer
            p = pos
            while b[p:p+6] == b'070701':
                namesz = int(b[p+94:p+102], 16)
                filesz = int(b[p+54:p+62], 16)
                name = b[p+110:p+110+namesz-1]
                hdr = (110 + namesz + 3) & ~3
                p += hdr + ((filesz + 3) & ~3)
                if name == b'TRAILER!!!':
                    break
            out.append(b[pos:p])
            pos = p
            while pos < len(b) and b[pos] == 0:
                pos += 1
            continue
        d = decomp(b[pos:])
        if d is b[pos:] or d == b[pos:]:
            break
        out.append(d)
        break
    return out

os.makedirs(dest, exist_ok=True)
names, saved, total = [], 0, 0
for seg in segments(raw):
    p = 0
    while p + 110 <= len(seg) and seg[p:p+6] == b'070701':
        mode = int(seg[p+14:p+22], 16)
        filesz = int(seg[p+54:p+62], 16)
        namesz = int(seg[p+94:p+102], 16)
        name = seg[p+110:p+110+namesz-1].decode('utf-8', 'replace')
        start = (p + 110 + namesz + 3) & ~3
        data = seg[start:start+filesz]
        p = (start + filesz + 3) & ~3
        if name == 'TRAILER!!!':
            break
        names.append(name)
        isreg = (mode & 0o170000) == 0o100000
        if isreg and filesz < 400_000 and total < 3_000_000 and saved < 600:
            top = name.lstrip('./')
            keep = data[:2] == b'#!' or top in ('init', 'etc/fstab', 'etc/os-release') \
                or top.endswith('.conf') and top.startswith('etc/')
            if keep:
                path = os.path.join(dest, 'files', top)
                os.makedirs(os.path.dirname(path), exist_ok=True)
                open(path, 'wb').write(data)
                saved += 1
                total += len(data)
open(os.path.join(dest, 'file-list.txt'), 'w').write('\n'.join(sorted(names)) + '\n')
print(f"  {len(names)} files in the initrd, {saved} scripts saved")
PY

for iso in "$@"; do
  [ -f "$iso" ] || { echo "skipping $iso (not a file)"; continue; }
  name="$(basename "$iso")"
  d="$OUT/$name"
  mkdir -p "$d"
  echo "== $name"
  X() { xorriso -abort_on NEVER -osirrox on -indev "$iso" "$@" 2>/dev/null; }
  {
    echo "size: $(stat -c %s "$iso")"
    xorriso -indev "$iso" -pvd_info 2>/dev/null | sed -n '1,40p'
  } >"$d/iso-info.txt"
  X -find / -maxdepth 4 >"$d/tree.txt"
  X -find / -type f -size -3000k \( -name '*.cfg' -o -name '*.conf' -o -name '*.lst' -o -name 'grub.cfg' \
      -o -name '.disk' -o -name 'info' -o -name '.treeinfo' -o -name 'release' -o -name '*release*' -o -name '*.txt' \) \
      | grep -vE "^'/(doc|pool|dists|firmware)/" | grep "^'" >"$d/small.list"
  n=0
  while IFS= read -r f; do
    f="${f#\'}"; f="${f%\'}"
    [ -n "$f" ] || continue
    mkdir -p "$d/files$(dirname "$f")"
    X -extract "$f" "$d/files$f" >/dev/null && n=$((n+1))
    [ $n -ge 400 ] && break
  done <"$d/small.list"
  rm -f "$d/small.list"
  echo "  $n small files"

  # every kernel-like and initrd-like file, with sizes
  X -find / -type f \( -name 'vmlinuz*' -o -name 'bzImage*' -o -name 'linux*' -o -name 'initrd*' \
      -o -name 'initramfs*' -o -name '*.img' -o -name '*.squashfs' -o -name '*.sfs' \) -exec lsdl >"$d/boot-files.txt"

  # initrds: look inside for the start script
  X -find / -maxdepth 8 -type f \( -name 'initrd*' -o -name 'initramfs*' -o -name 'initrd.img' \) -size -300000k >"$d/initrd.list"
  while IFS= read -r f; do
    f="${f#\'}"; f="${f%\'}"
    [ -n "$f" ] || continue
    tmp="$HERE/initrd.bin"
    rm -f "$tmp"
    X -extract "$f" "$tmp" >/dev/null || continue
    echo "  looking into $f"
    python3 -I "$HERE/initrd.py" "$tmp" "$d/initrd$(echo "$f" | tr '/' '_')" || true
  done <"$d/initrd.list"
  rm -f "$d/initrd.list"

  if [ "$BOOTFILES" = 1 ]; then
    mkdir -p "$d/bootfiles"
    X -find / -maxdepth 8 -type f -size -100000k \( -name 'vmlinuz*' -o -name 'bzImage*' -o -name 'linux26' \
        -o -name 'Image' -o -name 'Image.gz' -o -name 'initrd*' -o -name 'initramfs*' \) >"$d/bf.list"
    # one kernel and one initrd are enough to reproduce the boot
    gotk= goti=
    while IFS= read -r f; do
      f="${f#\'}"; f="${f%\'}"
      [ -n "$f" ] || continue
      case "$(basename "$f")" in
      initrd*|initramfs*) [ -n "$goti" ] && continue; goti=1 ;;
      *) [ -n "$gotk" ] && continue; gotk=1 ;;
      esac
      mkdir -p "$d/bootfiles$(dirname "$f")"
      X -extract "$f" "$d/bootfiles$f" >/dev/null
    done <"$d/bf.list"
    rm -f "$d/bf.list"
    echo "  kernel and initrd copied"
  fi

  # Debian installer: the kernel and the module packages that add loop and ext4
  if grep -qE "/install(\.amd|\.a64)?/vmlinuz" "$d/boot-files.txt" 2>/dev/null; then
    mkdir -p "$d/debian"
    for k in /install.amd/vmlinuz /install.a64/vmlinuz /install/vmlinuz; do
      X -extract "$k" "$d/debian$k" >/dev/null
    done
    X -find /pool -type f \( -name 'loop-modules*' -o -name 'ext4-modules*' -o -name 'isofs-modules*' \
        -o -name 'squashfs-modules*' -o -name 'fat-modules*' -o -name 'usb-storage-modules*' \
        -o -name 'cdrom-core-modules*' -o -name 'scsi-modules*' -o -name 'nvme-modules*' -o -name 'virtio-modules*' \) >"$d/udebs.list"
    while IFS= read -r f; do
      f="${f#\'}"; f="${f%\'}"
      [ -n "$f" ] || continue
      mkdir -p "$d/debian/udebs"
      X -extract "$f" "$d/debian/udebs/$(basename "$f")" >/dev/null
    done <"$d/udebs.list"
    echo "  Debian installer files saved"
  fi
done

STAMP=$(date +%H%M%S)
ARCHIVE="$PWD/marsa-iso-data-$STAMP.tar.gz"
tar -C "$(dirname "$OUT")" -czf "$ARCHIVE" marsa-iso-data
echo
SIZE=$(stat -c %s "$ARCHIVE")
if [ "$SIZE" -gt 26000000 ]; then
  split -b 25M -d "$ARCHIVE" "$ARCHIVE.part"
  rm -f "$ARCHIVE"
  echo "Done. It was large, so it was cut into pieces of at most 25 MB:"
  ls -1 "$ARCHIVE".part* | sed 's/^/  /'
  echo "Please send me all of those files."
else
  echo "Done: $ARCHIVE ($(du -h "$ARCHIVE" | cut -f1)). Please send me this one file."
fi
