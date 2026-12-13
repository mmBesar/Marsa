<div align="center">

# ⚓ Marsa · مرسى

**Put many Linux ISOs on one USB stick. Pick one at boot. Done.**

A truly free (GPL-3.0-or-later) alternative to Ventoy, written in Rust, built on plain GRUB.

</div>

> **Heads-up:** Marsa is a personal project under heavy development, made with the help of AI (Claude). It works in my tests (below) but is young: please test in a VM before trusting it with a stick you care about.

## Why

* **Transparent**: no binary blobs; the boot loader is stock GRUB built from source, the menu is generated from plain TOML.
* **One stick, every machine**: the same stick boots **UEFI x86_64, UEFI ARM64 and legacy BIOS**.
* **ext4 data partition by default**: every distro's initrd can read it (exFAT/NTFS are available with `--fs`).
* **Themed menu**: Catppuccin (Latte, Frappé, Macchiato, Mocha; every accent), AMOLED, and two Marsa themes.
* **Test without a stick**: `marsa image` writes a disk image you can boot in QEMU or virt-manager.

## Quick start

```sh
cargo build --release
scripts/build-boot-assets.sh assets            # GRUB images (on an ARM64 machine, adds ARM64)

# Try it in a VM (no USB needed):
target/release/marsa image test.img --size 4G --iso ubuntu.iso --iso fedora.iso
target/release/marsa libvirt test.img | virsh define /dev/stdin     # then open virt-manager

# Real stick (ERASES the disk):
sudo target/release/marsa install /dev/sdX
```

Then copy more `.iso` files anywhere on the `MARSA` partition. Details: [docs/VIRT-MANAGER.md](docs/VIRT-MANAGER.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/PROFILES.md](docs/PROFILES.md).

| Command | What it does |
|---|---|
| `marsa image` / `install` | create a bootable image / erase and install on a disk |
| `marsa update` | refresh menu, theme and boot files; keeps your ISOs |
| `marsa inspect x.iso` | show how Marsa will boot an ISO |
| `marsa profiles` / `themes` / `config` | list distro profiles, themes, default settings |
| `marsa libvirt` | print a libvirt domain for virt-manager |

## Status

Verified in QEMU (synthetic ISOs with a real kernel, in CI): Ubuntu/casper, Fedora live, Arch (archiso), Debian live profiles, × UEFI and BIOS × MBR and GPT.

| Area | State |
|---|---|
| UEFI x86_64, BIOS | tested in QEMU |
| UEFI ARM64 | built in CI on an ARM64 runner; **not yet boot-tested** |
| Real distro ISOs | manual workflow provided; community testing welcome |
| Fedora netinst/Everything (`anaconda`) | experimental |
| Debian installer/netinst | planned (needs initrd injection) |
| Windows ISOs | planned |
| Secure Boot | **not supported yet** (unsigned GRUB; disable Secure Boot) |
| GUI | planned |

## Licence

GPL-3.0-or-later. See [THIRD_PARTY.md](THIRD_PARTY.md) and [NOTICE](NOTICE).
