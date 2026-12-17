#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Marsa early-boot helper.
#
# Some installers only look for their ISO on a CD-ROM or a raw disk and cannot
# use an ISO that is just a file on a USB stick. Marsa starts the kernel with
# `rdinit=/marsa/hook.sh`, so this script runs first, inside the initramfs. It
# finds the stick's data partition, opens the ISO file, shows it to the
# installer the way that installer expects, and then starts the installer's own
# /init unchanged.
#
# Plain POSIX sh plus the commands every initramfs already has (busybox or
# util-linux/kmod): the same file works on x86_64 and ARM64. If anything goes
# wrong it says so and still starts the installer, so you are never stuck on a
# black screen.
#
# Kernel command line (written by Marsa's menu):
#   marsa_hook=NAME        debian | alpine | proxmox
#   marsa_iso="/path.iso"  path of the ISO on the data partition
#   marsa_uuid=UUID        UUID of the data partition (used to try it first)

export PATH=/sbin:/usr/sbin:/bin:/usr/bin

say() {
	echo "marsa: $*"
	echo "marsa: $*" >/dev/console 2>/dev/null
}

DATA=/marsa/data
# Mount devtmpfs before anything redirects to /dev/null: a redirect into an empty
# /dev would create /dev/null as a plain file and upset the installer's own init.
mounted_proc= mounted_sys= mounted_dev=
[ -d /dev ] || mkdir /dev
mount -t devtmpfs devtmpfs /dev && mounted_dev=1
mkdir -p /proc /sys "$DATA" 2>/dev/null
mount -t proc proc /proc 2>/dev/null && mounted_proc=1
mount -t sysfs sysfs /sys 2>/dev/null && mounted_sys=1

cmdline=" $(cat /proc/cmdline 2>/dev/null)"
get() { # value of key=value, "key=value with spaces" or key="value"
	case "$cmdline" in
	*" \"$1="*)
		v=${cmdline#*" \"$1="}
		echo "${v%%\"*}"
		;;
	*" $1=\""*)
		v=${cmdline#*" $1=\""}
		echo "${v%%\"*}"
		;;
	*)
		v=${cmdline#*" $1="}
		[ "$v" = "$cmdline" ] && return
		echo "${v%% *}"
		;;
	esac
}
HOOK=$(get marsa_hook)
ISO=$(get marsa_iso)
UUID=$(get marsa_uuid)

cleanup_and_run() {
	[ -n "$mounted_dev" ] && umount -l /dev 2>/dev/null
	[ -c /dev/null ] || rm -f /dev/null
	[ -n "$mounted_sys" ] && umount -l /sys 2>/dev/null
	[ -n "$mounted_proc" ] && umount -l /proc 2>/dev/null
	# The installer's own /init, with the arguments the kernel gave us.
	if [ -x /init ]; then
		exec /init $ARGS
	fi
	say "no /init to hand over to"
	exec /bin/sh
}

# Load a module quietly (names with - or _ both work).
mod() { modprobe -q "$@" 2>/dev/null; }

# Modules the ISO's installer ships as separate packages (Debian .udeb files that
# Marsa's menu copied in as /marsa/inject/*.udeb).
unpack_injected() {
	for u in /marsa/inject/*.udeb; do
		[ -f "$u" ] || continue
		work=/tmp/marsa-udeb
		rm -rf "$work"
		mkdir -p "$work"
		(
			cd "$work" || exit 1
			ar x "$u" 2>/dev/null
			for d in data.tar.xz data.tar.gz data.tar.zst data.tar; do
				[ -f "$d" ] || continue
				case "$d" in
				*.xz) xzcat "$d" | tar -x -C / ;;
				*.gz) zcat "$d" | tar -x -C / ;;
				*.zst) zstd -dc "$d" 2>/dev/null | tar -x -C / ;;
				*) tar -x -C / -f "$d" ;;
				esac
				break
			done
		)
		rm -rf "$work"
		unpacked=1
	done
	[ -n "$unpacked" ] && depmod -a 2>/dev/null
}

# Bring up the storage controllers (USB, SATA, NVMe, SD...) the way hotplug would.
coldplug() {
	for m in usb-storage uas sd_mod xhci_pci ehci_pci ahci nvme virtio_blk mmc_block; do mod "$m"; done
	for f in $(find /sys/devices -name modalias 2>/dev/null); do
		a=$(cat "$f" 2>/dev/null)
		[ -n "$a" ] && mod "$a"
	done
}

# Print the device holding our ISO, mounted read-only at $DATA.
find_and_mount_data() {
	try=0
	while [ "$try" -lt 40 ]; do
		for d in /dev/sd?* /dev/vd?* /dev/nvme?n?p* /dev/mmcblk?p* /dev/hd?*; do
			[ -b "$d" ] || continue
			# The partition with our UUID first, then any partition that has the ISO.
			if [ -n "$UUID" ] && command -v blkid >/dev/null 2>&1; then
				case "$(blkid "$d" 2>/dev/null)" in
				*"$UUID"*) ;;
				*) continue ;;
				esac
			fi
			if mount -o ro "$d" "$DATA" 2>/dev/null; then
				if [ -f "$DATA$ISO" ]; then
					DEV=$d
					return 0
				fi
				umount "$DATA" 2>/dev/null
			fi
		done
		try=$((try + 1))
		# Without blkid, or while the stick is still waking up, try again; after a
		# while stop insisting on the UUID.
		[ "$try" -eq 8 ] && UUID=
		sleep 1
	done
	return 1
}

fail() {
	say "$*"
	say "starting the installer anyway; it may not find the ISO."
	sleep 5
	cleanup_and_run
}

[ -n "$HOOK" ] || cleanup_and_run
[ -n "$ISO" ] || fail "no ISO path was given"

say "preparing $ISO for the $HOOK installer"
mod loop
unpack_injected
mod loop
mod ext4
mod isofs
mod iso9660
mod squashfs
coldplug
find_and_mount_data || fail "could not find the ISO on the stick"
say "found it on $DEV"

FILE=$DATA$ISO
case "$HOOK" in
debian)
	# Debian's installer skips its own media search when something is already
	# mounted on /cdrom that has /.disk/info.
	mkdir -p /cdrom
	mount -t iso9660 -o loop,ro "$FILE" /cdrom 2>/dev/null ||
		mount -o loop,ro "$FILE" /cdrom ||
		fail "could not open the ISO as a disc"
	say "the ISO is now the install disc (/cdrom)"
	;;
alpine)
	# Alpine's init collects the package repositories (and the modloop) from
	# every directory under /media that holds a .boot_repository.
	mkdir -p /media/marsa-iso
	mount -t iso9660 -o loop,ro "$FILE" /media/marsa-iso 2>/dev/null ||
		mount -o loop,ro "$FILE" /media/marsa-iso ||
		fail "could not open the ISO"
	say "the ISO is now available as /media/marsa-iso"
	;;
proxmox)
	# Proxmox's installer uses /proxmox.iso when it exists (made for network boot).
	ln -sf "$FILE" /proxmox.iso
	say "the ISO is now /proxmox.iso"
	;;
*)
	fail "unknown hook '$HOOK'"
	;;
esac

cleanup_and_run
