#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Spike: how does a stock Debian installer ISO (netinst or DVD) behave when the ISO is
# only a FILE on a disk, as on a Marsa stick? Marsa and GRUB are not involved here: the
# installer's own kernel and initrd are started directly in QEMU, so the answer is about
# the installer, nothing else.
#
#   tests/spikes/debian-installer.sh <installer.iso> <outdir> [seconds]
#
# Writes <outdir>/REPORT.md. Needs: xorriso cpio gzip e2fsprogs qemu-system-x86.
set -uo pipefail
ISO=$(realpath "${1:?usage: $0 <iso> <outdir> [seconds]}")
OUT=$(realpath -m "${2:?usage: $0 <iso> <outdir> [seconds]}")
SECS=${3:-150}
mkdir -p "$OUT/x"; R="$OUT/REPORT.md"; : > "$R"
say() { printf '%s\n' "$*" >> "$R"; }

say "# Debian installer ISO spike"
say ""; say "ISO: \`$(basename "$ISO")\`  ($(stat -c %s "$ISO") bytes)"
say ""; say "## 1. What is on the ISO"
xorriso -indev "$ISO" -find / -maxdepth 2 -type d 2>/dev/null | sed 's/^/    /' > "$OUT/dirs.txt"
say '```'; head -40 "$OUT/dirs.txt" >> "$R"; say '```'

say ""; say "## 1b. Kernel-module packages (udebs) on the ISO that matter for loop-mounting"
xorriso -indev "$ISO" -find /pool -type f -name '*.udeb' 2>/dev/null | tr -d "'" | sed 's|.*/||' | sort -u > "$OUT/udebs.txt"
say "udebs on the ISO: $(wc -l < "$OUT/udebs.txt")"
say '```'
grep -E '^(loop|ext4|jbd|crc|mbcache|dm-|exfat|ntfs|fat|isofs|cdrom-core|usb-storage|squashfs|nls|iso-scan|hd-media|load-iso)' "$OUT/udebs.txt" >> "$R" || say "(none of loop, ext4, dm, exfat, ntfs, fat, isofs, iso-scan found)"
say '```'

# the installer kernel and initrd (amd64 layout)
KDIR=""
for d in install.amd install; do
  xorriso -osirrox on -indev "$ISO" -extract "/$d" "$OUT/x/$d" >/dev/null 2>&1 && [ -f "$OUT/x/$d/vmlinuz" ] && KDIR="$OUT/x/$d" && break
done
if [ -z "$KDIR" ]; then say ""; say "No /install.amd/vmlinuz on this ISO: stop here."; cat "$R"; exit 0; fi
say ""; say "Installer files: \`$(cd "$KDIR" && ls -1 | tr '\n' ' ')\`"
chmod -R u+rwX "$OUT/x"

unpack() { # initrd -> stdout cpio
  if gzip -t "$1" 2>/dev/null; then zcat "$1"; elif command -v zstd >/dev/null && zstd -t "$1" >/dev/null 2>&1; then zstdcat "$1"; elif xz -t "$1" 2>/dev/null; then xzcat "$1"; else cat "$1"; fi
}

say ""; say "## 2. Does the installer initrd contain the ISO-search step?"
for rd in "$KDIR"/initrd.gz "$KDIR"/gtk/initrd.gz; do
  [ -f "$rd" ] || continue
  n=${rd#$OUT/x/}
  unpack "$rd" | cpio -t 2>/dev/null > "$OUT/list-$(echo "$n" | tr / _).txt"
  say ""; say "### \`$n\` ($(stat -c %s "$rd") bytes, $(wc -l < "$OUT/list-$(echo "$n" | tr / _).txt") files)"
  say '```'
  unpack "$rd" | cpio -i --to-stdout --quiet var/lib/dpkg/status 2>/dev/null \
    | grep -E '^Package: (iso-scan|cdrom-detect|load-cdrom|hd-media|media-retriever|load-iso|cdrom-core|usb-storage-modules.*|ata-modules.*)' | sort -u >> "$R" || true
  say '```'
  say "key kernel modules inside this initrd:"; say '```'
  for m in loop ext4 jbd2 vfat fat isofs udf exfat ntfs3 squashfs dm-mod brd usb-storage sr_mod xhci-pci; do
    if grep -q "/${m}\.ko" "$OUT/list-$(echo "$n" | tr / _).txt"; then echo "  present: $m" >> "$R"; else echo "  missing: $m" >> "$R"; fi
  done
  say '```'
  say "files mentioning iso-scan:"; say '```'
  grep -i 'iso-scan\|isoscan' "$OUT/list-$(echo "$n" | tr / _).txt" | head -15 >> "$R" || true
  say '```'
done

# kernel + initrd to boot
INITRD="$KDIR/initrd.gz"
KERNEL="$KDIR/vmlinuz"
ACCEL="tcg"; [ -w /dev/kvm ] && ACCEL="kvm:tcg"
boot() { # label, qemu-extra..., -- append
  local label=$1; shift
  local log="$OUT/boot-$label.log"; rm -f "$log"
  timeout "$SECS" qemu-system-x86_64 -accel "$ACCEL" -m 2G -display none -serial "file:$log" -no-reboot \
    -kernel "$KERNEL" -initrd "$INITRD" "$@" >/dev/null 2>&1 || true
  say ""; say "### $label"
  say '```'
  # installer messages (not the kernel's timestamped lines)
  sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' "$log" | tr -d '\r' | grep -av '^\[ *[0-9]' \
    | grep -aiE 'iso-scan|iso image|installation media|cdrom|cd-rom|no debian|detect|mount|error|fail|scan|select|language' | tail -25 >> "$R"
  say '```'
  say "last lines:"; say '```'
  sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' "$log" | tr -d '\r' | grep -a . | tail -8 | cut -c1-200 >> "$R"
  say '```'
}

say ""; say "## 3. Boot experiments (installer started directly, serial console)"
say ""; say "A is the control: the ISO as a real CD-ROM, the normal way. B is the Marsa case: the ISO as a file on an ext4 disk, found through \`iso-scan/filename=\`."
# Preseed language and keyboard so the installer goes straight on to "detect installation media".
APP="console=ttyS0 DEBIAN_FRONTEND=text priority=critical auto-install/enable=false debian-installer/locale=en_US.UTF-8 debian-installer/language=en debian-installer/country=US keyboard-configuration/xkb-keymap=us keyboard-configuration/layoutcode=us netcfg/get_hostname=marsa netcfg/get_domain=local"
boot "A-as-cdrom" -cdrom "$ISO" -append "$APP"

D="$OUT/disk"; rm -rf "$D"; mkdir -p "$D/isos"; cp "$ISO" "$D/isos/installer.iso"
truncate -s $(( $(stat -c %s "$ISO") + 300*1024*1024 )) "$OUT/disk.img"
mke2fs -q -t ext4 -L MARSA -d "$D" "$OUT/disk.img" 2>/dev/null
boot "B-iso-as-file-iso-scan" -drive file="$OUT/disk.img",format=raw,if=ide \
  -append "$APP iso-scan/filename=/isos/installer.iso"

say ""; say "## 4. Reading this"
say "* If **A** finds its media and **B** does not mention iso-scan at all, the stock initrd has no ISO-search step: Marsa has to supply one (a small extra initrd that finds and loop-mounts the ISO)."
say "* If **B** reports it is scanning for or mounting an ISO, the existing parameters are enough and only a profile is needed."
cat "$R"
