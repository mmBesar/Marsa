#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Build tiny synthetic "distro" ISOs that boot a real kernel into a busybox
# initramfs which prints its kernel command line and MARSA-TEST-OK.
# Usage: make-test-assets.sh <kernel-vmlinuz> <outdir>
# Needs: xorriso, busybox (static), cpio, gzip.
set -euo pipefail
KERNEL=${1:?kernel image}; OUT=${2:?output dir}
mkdir -p "$OUT"; W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
BB=$(command -v busybox)

# --- initramfs
mkdir -p "$W/rd"/{bin,proc,sys,dev}
cp "$BB" "$W/rd/bin/busybox"
cat > "$W/rd/init" <<'INIT'
#!/bin/busybox sh
/bin/busybox mount -t proc proc /proc
/bin/busybox mount -t devtmpfs dev /dev 2>/dev/null || true
[ -c /dev/console ] || /bin/busybox mknod /dev/console c 5 1
exec >/dev/console 2>&1 </dev/console
echo "MARSA-CMDLINE: $(/bin/busybox cat /proc/cmdline)"
echo "MARSA-TEST-OK"
/bin/busybox poweroff -f
INIT
chmod +x "$W/rd/init"
(cd "$W/rd" && find . | cpio -o -H newc --quiet | gzip -9) > "$W/initrd.img"

mk() { # name label tree-setup-function
  local name=$1 label=$2; shift 2
  local t="$W/iso-$name"; mkdir -p "$t"; "$@" "$t"
  xorriso -as mkisofs -quiet -R -J -V "$label" -o "$OUT/$name.iso" "$t" 2>/dev/null
  echo "wrote $OUT/$name.iso"
}
ubuntu()  { mkdir -p "$1/casper"; cp "$KERNEL" "$1/casper/vmlinuz"; cp "$W/initrd.img" "$1/casper/initrd"; }
fedora()  { mkdir -p "$1/LiveOS" "$1/images/pxeboot"; echo x > "$1/LiveOS/squashfs.img"; cp "$KERNEL" "$1/images/pxeboot/vmlinuz"; cp "$W/initrd.img" "$1/images/pxeboot/initrd.img"; }
arch()    { mkdir -p "$1/arch/boot/x86_64"; cp "$KERNEL" "$1/arch/boot/x86_64/vmlinuz-linux"; cp "$W/initrd.img" "$1/arch/boot/x86_64/initramfs-linux.img"; }
debian()  { mkdir -p "$1/live"; cp "$KERNEL" "$1/live/vmlinuz-6.1.0-test"; cp "$W/initrd.img" "$1/live/initrd.img-6.1.0-test"; }
fedoraalt() { mkdir -p "$1/LiveOS" "$1/boot"; echo x > "$1/LiveOS/squashfs.img"; cp "$KERNEL" "$1/boot/vmlinuz-6.99.1-test"; cp "$W/initrd.img" "$1/boot/initramfs-6.99.1-test.img"; }
void()    { mkdir -p "$1/LiveOS" "$1/boot"; echo x > "$1/LiveOS/squashfs.img"; cp "$KERNEL" "$1/boot/vmlinuz"; cp "$W/initrd.img" "$1/boot/initrd"; }
minisim() { cp "$KERNEL" "$1/linux"; cp "$W/initrd.img" "$1/initrd.gz"; mkdir -p "$1/isolinux"; echo x > "$1/isolinux/isolinux.cfg"; }
mk ubuntu-test UBUNTU_TEST ubuntu
mk mini-test MINI_TEST minisim
mk fedora-test FEDORA_TEST fedora
mk fedoraalt-test FEDORA_ALT fedoraalt
mk void-test VOID_LIVE void
mk arch-test ARCH_TEST arch
mk debian-test DEBIAN_TEST debian
