<div align="center">

# ⚓ Marsa · مرسى

**Put many Linux ISOs on one USB stick. Pick one at boot. Done.**

A truly free (GPL-3.0-or-later) alternative to Ventoy, written in Rust, built on plain GRUB.

</div>

> **Heads-up:** Marsa is a personal project under heavy development, made with the help of AI (Claude). It works in my tests (below) but is young: please test in a VM before trusting it with a stick you care about.

## Why

* **Transparent**: no binary blobs; the boot loader is stock GRUB built from source, the menu is generated from plain TOML.
* **One stick, every machine**: the same stick boots **UEFI x86_64, UEFI ARM64 and legacy BIOS**.
* **ext4 data partition**: every distro's initrd can read it. (A Windows-readable exFAT option is planned.)
* **No dependencies**: formatting (ext4, FAT32) and boot-code writing are built in.
* **Themed menu**: Catppuccin (Latte, Frappé, Macchiato, Mocha; every accent), AMOLED, and two Marsa themes.
* **Test without a stick**: `marsa image` writes a disk image you can boot in QEMU or virt-manager.

## Quick start

Download `marsa-linux-x86_64` (or `marsa-linux-aarch64`) from the Releases page. It is **one self-contained program**: boot loaders for x86_64, ARM64 and BIOS are built in, and it needs no other tools.

```sh
chmod +x marsa-linux-x86_64
sudo ./marsa-linux-x86_64          # pick your USB drive, confirm, done
```

Then replug the stick, copy `.iso` files onto the `MARSA` partition (any folder), boot from the stick and pick one.

**Secure Boot:** the wizard asks whether the stick should work with Secure Boot on. If yes, Marsa makes a key just for that stick; on a computer with Secure Boot on you approve the key once, at the first boot (a blue screen; the steps are printed at the end and saved on the stick). With Secure Boot off you need nothing. Details and the honest limits: [docs/SECURE-BOOT.md](docs/SECURE-BOOT.md).

No stick handy? Make a disk image and boot it in virt-manager or QEMU:

```sh
./marsa-linux-x86_64 image test.img --size 4G
./marsa-linux-x86_64 libvirt test.img | virsh define /dev/stdin     # then open virt-manager
```

Which ISOs boot: [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md). Details: [docs/VIRT-MANAGER.md](docs/VIRT-MANAGER.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/PROFILES.md](docs/PROFILES.md).

| Command | What it does |
|---|---|
| `marsa image` / `install` | create a bootable image / erase and install on a disk |
| `marsa update` | refresh menu, theme and boot files; keeps your ISOs (finds the stick itself) |
| `marsa inspect x.iso` | show how Marsa will boot an ISO |
| `marsa profiles` / `themes` / `config` | list distro profiles, themes, default settings |
| `marsa libvirt` | print a libvirt domain for virt-manager (`--secure-boot` to test the key approval) |
| `marsa keys` | list the Secure Boot signing keys kept on this computer |

## Status

Verified in QEMU (synthetic ISOs with a real kernel, in CI): Ubuntu/casper, Fedora live, Arch (archiso), Debian live profiles, × UEFI and BIOS × MBR and GPT.

| Area | State |
|---|---|
| UEFI x86_64, BIOS | tested in QEMU |
| UEFI ARM64 | built and boot-tested in CI on an ARM64 runner (first runs; treat as unverified until it is green) |
| Real distro ISOs | manual workflow provided; community testing welcome |
| Fedora netinst/Everything (`anaconda`) | experimental |
| Debian/Ubuntu `mini.iso` (netboot installer) | experimental: boots straight from the file, needs network |
| Debian netinst / DVD installer | planned (needs initrd injection); use Debian *live* ISOs for now |
| Windows ISOs | planned |
| Secure Boot | **works on x86_64 UEFI** with a key made for each stick (Microsoft-signed shim, you approve the key once per computer): see [docs/SECURE-BOOT.md](docs/SECURE-BOOT.md). ARM64 builds the same way but is not boot-tested. |
| GUI | planned |

## Licence

GPL-3.0-or-later. See [THIRD_PARTY.md](THIRD_PARTY.md) and [NOTICE](NOTICE).
