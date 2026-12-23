# The universal engine (experimental, `universal` branch)

Goal: any bootable ISO on the stick just boots, with no per-distro profile.

Step 1 (this branch): when no profile recognises an ISO, the `universal`
fallback profile opens the ISO's own boot menu (the first of
`/boot/grub/loopback.cfg`, `/boot/grub/grub.cfg`, `/EFI/BOOT/grub.cfg`,
`/efi/boot/grub.cfg` that exists) and, before the system starts, adds the
`generic` early-boot helper. The helper shows the ISO to the system as a real
disc with its own volume label, which is how most installers and live systems
look for their media.

It only ever runs when nothing else matches, so it cannot change how any
ISO that already works boots.

Not covered yet: ISOs with only isolinux/syslinux menus, systemd-boot
entries, a bare UEFI loader, and Windows (planned, see the roadmap).
