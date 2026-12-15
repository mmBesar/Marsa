# Architecture

## Disk layout

| # | What | Notes |
|---|------|-------|
| 1 | Data (`MARSA`) | ext4 by default (every distro initrd reads it); exfat/ntfs optional. Put ISOs anywhere. |
| 2 | ESP (FAT32, `MARSAEFI`, 64 MiB) | `EFI/BOOT/BOOTX64.EFI`, `EFI/BOOT/BOOTAA64.EFI`, `marsa/…` |
| 3 | BIOS boot (1 MiB, GPT only) | holds GRUB's core image for legacy BIOS |

With MBR the core image sits in the gap before partition 1. One stick therefore
boots **UEFI x86_64, UEFI ARM64 and legacy BIOS**.

## Boot flow

1. Firmware starts GRUB (`BOOTX64.EFI` / `BOOTAA64.EFI`, or the BIOS core image).
2. GRUB reads `marsa/grub/grub.cfg` from the ESP, finds the data partition by label,
   scans it for `*.iso`, and builds the menu.
3. On selection the ISO is loop-mounted, **profiles** (TOML, see PROFILES.md) identify the
   distro, and kernel + initrd are loaded from inside the ISO with the parameters the
   distro needs to find its own ISO again. An ISO's own `loopback.cfg` is preferred.

All profile detection logic is generated into GRUB script from the same TOML the Rust
code uses, so `marsa inspect` shows what the boot menu will do.

## Crates

* `marsa-core`: ISO 9660 reader, profiles, settings, themes, GRUB script generation,
  MBR/GPT writer, BIOS boot-code patching (pure Rust, no `grub-install`), installer.
* `marsa`: CLI.

## Limits (v0.1)

* Secure Boot: see `docs/SECURE-BOOT.md` (per-stick key, signed shim, owner-trust GRUB).
* Loopback boot only. Debian installer/netinst needs initrd injection (planned).
* Windows ISOs not supported yet (planned: wimboot).
