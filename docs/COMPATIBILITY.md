# Which ISOs boot

Results from real boots by the project owner (Dec 2026), Secure Boot OFF unless
noted. "Pass" means the distro's installer or live system started from the ISO
file on a Marsa stick. This list grows as more ISOs are tried; send yours.

## x86_64

| ISO | Result | Notes |
| --- | --- | --- |
| Ubuntu 26.10 Desktop | Pass | |
| Linux Mint 22.3 Cinnamon | Pass | |
| Linux Mint (second ISO) | Pass | |
| Pop!_OS 26.04 | Pass | |
| Fedora Everything netinst 45 | Pass | |
| Fedora KDE Live 45 | **Fails** (fix pending test) | its kernel is not where Fedora's older ISOs keep it; see below |
| Debian 13.7 netinst | **Fixed, needs your test** | early-boot helper (see below); verified in QEMU with the real installer kernel up to media detection |
| Debian testing netinst | **Fixed, needs your test** | same helper |
| Proxmox VE 9.2 | **Fixed, needs your test** | helper gives the installer `/proxmox.iso` |

## ARM64

| ISO | Result | Notes |
| --- | --- | --- |
| Ubuntu 26.10 Desktop | Pass | |
| Fedora Everything netinst 45 | Pass | |
| Debian stable `mini.iso` | Pass | netboot image |
| Debian testing netinst | **Fixed, needs your test** | same helper (ARM64 kernel and drivers come from the ISO) |

## Why some fail

- **Debian netinst and DVD.** The installer on these ISOs cannot find an ISO
  that is only a file on a USB stick; Debian ships a separate `hd-media`
  initrd for that. Marsa recognises these ISOs and says so on screen instead of
  failing half way. The planned fix is a small initrd helper that finds and
  mounts the ISO early.
- **Proxmox VE.** Same family of problem: its installer looks for its own ISO
  on a block device.
- **Fedora KDE Live 45.** `marsa inspect` showed the profile matched but no
  kernel was found at Fedora's usual `/images/pxeboot`. Profiles can now search
  the usual folders (`discover`), which is built and tested on look-alike ISOs
  with kernels in `/boot`. It is not yet confirmed on the real ISO: run
  `marsa inspect` on it with a build that has this change, and report the boot.
- **Void Linux live, NixOS, LMDE.** `inspect` recognises them (Void through the
  same search as above, NixOS through its own `loopback.cfg`, LMDE as Debian
  live). Not boot-tested yet.

Windows ISOs are not supported yet.


## Alpine and NixOS

- **Alpine 3.25** (`alpine`): new profile that uses the early-boot helper, which shows
  the ISO under `/media` where Alpine's start-up code looks for packages and modules.
  *Needs your test.*
- **NixOS 26.11** (`nixos`): the ISO has no `loopback.cfg`, so Marsa hands over to its
  own `/EFI/BOOT/grub.cfg`, which adds `findiso=` when told where the ISO is.
  Verified in QEMU up to starting the NixOS kernel. *Needs your test.*

## The early-boot helper

Some installers only look for their ISO on a disc or a raw disk. For those, the menu
starts the kernel with `rdinit=/marsa/hook.sh`: a short shell script (it works the
same on x86_64 and ARM64) that runs first, finds your ISO on the stick, shows it to
the installer the way it expects, and then starts the installer's own `/init`. For
Debian it also copies the loop and ext4 drivers from the ISO itself into the early
system, because the installer does not ship them. If anything fails it says so on the
console and still starts the installer. Source: `crates/marsa-core/hooks/marsa-hook.sh`.

### How the helper reaches an ISO that is only a file

Marsa's GRUB (UEFI builds) carries three small patches in `patches/grub/`:
`0002` lets a menu script read the disk blocks a file occupies, `0003` lets it add the
helper (and extra files) to the initrd and extra words to the kernel command line even
when the ISO's own menu starts the kernel, `0004` makes GRUB read ext4 files that
start with a hole, and `0005` puts the helper's parameters before a `---` separator so
they are not copied into an installed Debian's boot options, and `0006` makes the block
list come from the file system's index alone, so a multi-gigabyte ISO is not read from the
stick just to find where it is. With the block list the helper can present the ISO to the installer
as a plain disc even where the installer's initrd has no ext4 driver (NixOS). A file
stored in several pieces is joined with the device mapper. If anything in that chain is
missing, the helper falls back to mounting the stick and attaching the file. The BIOS
boot image is built from the same patched GRUB source as the UEFI one (falling
back to the distro's GRUB only if that build is not possible), so BIOS gets the
same helper, Debian's own menu and fast starts for big ISOs.

Debian netinst/DVD ISOs now open **their own menu** (Graphical install, Install, Advanced
options, rescue...), with the helper added to whichever entry you pick. The helper only
loads the drivers a storage device needs, so it adds very little to the boot time.

### The menu

ISOs are listed A to Z (case ignored, folders first by path). Set `menu.sort = "scan"`
(or `marsa image --sort scan`) to keep the order the file system returns. Each entry gets
an icon chosen from the file name (original badges, not logos), and four system entries
follow the ISOs: **Boot from internal drive** (`B`), **Reboot** (`R`), **Power off** (`P`)
and, on UEFI, **UEFI firmware settings** (`F`). "Boot from internal drive" starts the first
other boot loader it finds (Windows, Fedora, Ubuntu, Debian, openSUSE, Arch, systemd-boot
or a generic one); if there is none it hands over to the firmware, which carries on with
its next boot choice.

### What has been boot-tested

Checked in QEMU (UEFI, plus BIOS: synthetic ISOs and Debian's real installer menu through to its language screen): synthetic ISOs for the
common families, a **real** live-boot system (Ubuntu 24.04 kernel + live-boot, matched by
the `debian-live` profile), the real Debian installer initrd and udebs, the real Alpine
initramfs and the real NixOS initrd. Real-hardware reports from the maintainer's USB
stick cover Ubuntu, Linux Mint, Pop!_OS, Fedora, Debian mini and Void.
