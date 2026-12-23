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

# Some initramfs (Alpine) start with only /bin/busybox and no command links yet.
# Their own init would run this too; doing it first is harmless. (No redirects to
# /dev/null yet: /dev is still empty and the shell would create it as a plain file.)
[ -e /bin/mount ] || [ -e /sbin/mount ] || [ -e /usr/bin/mount ] || /bin/busybox --install -s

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
BLOCKS=$(get marsa_blocks)

cleanup_and_run() {
	# Give the installer a clean slate. /dev goes last and nothing after it may
	# redirect to /dev/null (an empty /dev would get a plain file of that name).
	[ -n "$mounted_sys" ] && umount -l /sys 2>/dev/null
	[ -n "$mounted_proc" ] && umount -l /proc 2>/dev/null
	[ -n "$mounted_dev" ] && umount -l /dev 2>&-
	[ -c /dev/null ] || rm -f /dev/null
	# The installer's own /init, with the arguments the kernel gave us.
	if [ -x /init ]; then
		exec /init $ARGS
	fi
	echo "marsa: no /init to hand over to"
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
	for m in usb-storage uas sd_mod xhci_pci ehci_pci ohci_pci uhci_hcd ahci nvme virtio_blk virtio_scsi mmc_block sdhci_pci; do mod "$m"; done
	# Only the drivers a storage device needs (the installer starts udev itself later);
	# loading everything the machine has made booting very slow.
	for a in $(find /sys/devices -name modalias -exec cat {} + 2>/dev/null); do
		case "$a" in
		pci:*bc01sc* | usb:*ic08* | virtio:d00000002v* | virtio:d00000008v* | mmc:*) mod "$a" ;;
		esac
	done
}

# Expose the ISO as a loop device straight from the partition's disk blocks (the
# menu passes them as marsa_blocks=sector+count,...; sectors of 512 bytes counted
# from the start of the data partition). This needs no filesystem driver at all,
# but only works when the ISO file is stored in one piece.
# First loop device that is not in use (not every losetup has -f).
free_loop() {
	d=$(losetup -f 2>/dev/null)
	if [ -n "$d" ]; then
		echo "$d"
		return 0
	fi
	for d in /dev/loop0 /dev/loop1 /dev/loop2 /dev/loop3 /dev/loop4 /dev/loop5 /dev/loop6 /dev/loop7; do
		[ -b "$d" ] || continue
		if ! losetup "$d" >/dev/null 2>&1; then
			echo "$d"
			return 0
		fi
	done
	return 1
}

attach_raw() {
	command -v losetup >/dev/null 2>&1 || return 1
	[ -n "$BLOCKS" ] && [ -n "$UUID" ] || { say "raw: no block list or uuid"; return 1; }
	command -v blkid >/dev/null 2>&1 || { say "raw: no blkid"; return 1; }
	case "$BLOCKS" in *"["*) return 1 ;; esac
	# Merge neighbouring pieces; TABLE gets one device-mapper line per piece.
	start= next= total= pieces=0 table= pos=0 first=
	oldifs=$IFS
	IFS=,
	for e in $BLOCKS; do
		s=${e%%+*}
		n=${e#*+}
		if [ "$s" = "$e" ] || [ -z "$n" ]; then
			IFS=$oldifs
			return 1
		fi
		if [ -n "$start" ] && [ "$s" -eq "$next" ]; then
			total=$((total + n))
		else
			if [ -n "$start" ]; then
				table="$table$pos $total $start
"
				pos=$((pos + total))
			else
				first=$s
			fi
			start=$s
			total=$n
			pieces=$((pieces + 1))
		fi
		next=$((s + n))
	done
	IFS=$oldifs
	[ -n "$start" ] || return 1
	table="$table$pos $total $start
"
	try=0
	PART=
	while [ "$try" -lt 30 ] && [ -z "$PART" ]; do
		for d in /dev/sd?* /dev/vd?* /dev/nvme?n?p* /dev/mmcblk?p* /dev/hd?*; do
			[ -b "$d" ] || continue
			case "$(blkid "$d" 2>/dev/null)" in
			*"$UUID"*)
				PART=$d
				break
				;;
			esac
		done
		[ -n "$PART" ] || { try=$((try + 1)); sleep 1; }
	done
	[ -n "$PART" ] || { say "raw: no partition with uuid $UUID"; return 1; }
	if [ "$pieces" -eq 1 ]; then
		LOOPDEV=$(free_loop)
		[ -n "$LOOPDEV" ] || { say "raw: no free loop device"; return 1; }
		off=$((start * 512))
		size=$((total * 512))
		losetup -r -o "$off" --sizelimit "$size" "$LOOPDEV" "$PART" 2>/dev/null ||
			losetup -r -o "$off" -s "$size" "$LOOPDEV" "$PART" 2>/dev/null ||
			losetup -r -o "$off" "$LOOPDEV" "$PART" || { say "raw: losetup failed"; return 1; }
		return 0
	fi
	# Stored in several pieces (normal after copying onto a used stick): present them
	# as one disk with the device mapper.
	command -v dmsetup >/dev/null 2>&1 || { say "raw: no dmsetup"; return 1; }
	mod dm-mod
	i=0
	while [ "$i" -lt 10 ] && [ ! -e /dev/mapper/control ]; do
		dmsetup version >/dev/null 2>&1
		i=$((i + 1))
		sleep 1
	done
	dmt=
	while read -r dpos dlen dstart; do
		[ -n "$dlen" ] || continue
		dmt="$dmt$dpos $dlen linear $PART $dstart
"
	done <<EOT
$table
EOT
	printf '%s' "$dmt" | dmsetup create marsa-iso --readonly --noudevsync || { say "raw: dmsetup failed"; return 1; }
	LOOPDEV=/dev/mapper/marsa-iso
	# Without a running udev the node has to be made by hand.
	[ -b "$LOOPDEV" ] || dmsetup mknodes marsa-iso >/dev/null 2>&1
	if [ ! -b "$LOOPDEV" ]; then
		mm=$(dmsetup info -c --noheadings --separator : -o major,minor marsa-iso 2>/dev/null)
		mkdir -p /dev/mapper
		[ -n "$mm" ] && mknod "$LOOPDEV" b "${mm%%:*}" "${mm##*:}" 2>/dev/null
	fi
	[ -b "$LOOPDEV" ] || { say "raw: no $LOOPDEV node"; return 1; }
	# Put an ordinary loop device on top: installers and udev treat those like any disk
	# (volume labels, by-label links), which they do not for device-mapper disks.
	LD=$(free_loop)
	if [ -n "$LD" ] && losetup -r "$LD" "$LOOPDEV" 2>/dev/null; then
		LOOPDEV=$LD
	fi
	say "the ISO is attached from disk blocks ($pieces pieces)"
	return 0
}

# Make the ISO available as a block device: $LOOPDEV. Prefers the raw way; falls back
# to mounting the data partition and attaching the file.
attach_iso() {
	if attach_raw; then
		# Sanity check: a file with holes in it would give a wrong block list.
		case "$(blkid "$LOOPDEV" 2>/dev/null)" in
		*iso9660* | *udf*) return 0 ;;
		esac
		say "raw: the attached disc does not look like an ISO; using the slower way"
		losetup -d "$LOOPDEV" 2>/dev/null
		dmsetup remove marsa-iso 2>/dev/null
	fi
	command -v losetup >/dev/null 2>&1 || return 1
	find_and_mount_data || return 1
	LOOPDEV=$(free_loop) || return 1
	[ -n "$LOOPDEV" ] || return 1
	losetup -r "$LOOPDEV" "$DATA$ISO" || return 1
	return 0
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
# Without udev there are no loop device nodes yet; losetup needs them.
[ -e /dev/loop-control ] || mknod /dev/loop-control c 10 237 2>/dev/null
i=0
while [ "$i" -lt 8 ]; do
	[ -b "/dev/loop$i" ] || mknod "/dev/loop$i" b 7 "$i" 2>/dev/null
	i=$((i + 1))
done
unpack_injected
mod loop
mod ext4
mod isofs
mod iso9660
mod squashfs
coldplug

case "$HOOK" in
debian)
	# Debian's installer skips its own media search when something is already
	# mounted on /cdrom that has /.disk/info.
	mkdir -p /cdrom
	if command -v losetup >/dev/null 2>&1; then
		attach_iso || fail "could not find the ISO on the stick"
		mount -t iso9660 -o ro "$LOOPDEV" /cdrom 2>/dev/null ||
			mount -o ro "$LOOPDEV" /cdrom ||
			fail "could not open the ISO as a disc"
	else
		# The installer's busybox has no losetup; mount -o loop does it itself.
		find_and_mount_data || fail "could not find the ISO on the stick"
		mount -t iso9660 -o ro,loop "$DATA$ISO" /cdrom ||
			fail "could not open the ISO as a disc"
	fi
	say "the ISO is now the install disc (/cdrom)"
	;;
alpine | nixos | generic)
	# These installers find their boot media by scanning block devices (Alpine's
	# nlplug-findfs, NixOS by file system label) and skip anything already mounted.
	# So only attach the ISO as a disc and let them mount it as for a USB stick.
	attach_iso || fail "could not find the ISO on the stick"
	say "the ISO is now the disc $LOOPDEV"
	;;
proxmox)
	# Proxmox's installer uses /proxmox.iso when it exists (made for network boot).
	find_and_mount_data || fail "could not find the ISO on the stick"
	ln -sf "$DATA$ISO" /proxmox.iso
	say "the ISO is now /proxmox.iso"
	;;
*)
	fail "unknown hook '$HOOK'"
	;;
esac

cleanup_and_run
