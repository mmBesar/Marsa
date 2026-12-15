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
| Debian 13.7 netinst | **Not yet** | recognised, refused on purpose (see below) |
| Debian testing netinst | **Not yet** | same |
| Proxmox VE 9.2 | **Fails** | its installer needs an initrd helper too |

## ARM64

| ISO | Result | Notes |
| --- | --- | --- |
| Ubuntu 26.10 Desktop | Pass | |
| Fedora Everything netinst 45 | Pass | |
| Debian stable `mini.iso` | Pass | netboot image |
| Debian testing netinst | **Not yet** | same as the x86_64 netinst |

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
