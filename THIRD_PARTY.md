# Third-party components and sources

Marsa's code is original work, licensed GPL-3.0-or-later. **No code was copied from
Ventoy or any other multi-boot project.** Facts used, and from where:

| What | Source | Licence | How used |
|------|--------|---------|----------|
| GRUB 2.12 boot loader (`BOOTX64.EFI`, `BOOTAA64.EFI`) | Upstream source `grub2_2.12.orig.tar.xz` (pinned by SHA-256 in `scripts/build-grub-efi.sh`), built in CI with **one small patch of ours**: `patches/grub/0001-efi-owner-trust-verifier.patch` | GPL-3.0-or-later | The patch is original work for Marsa (an "owner-trust" file verifier, so a stick's own enrolled key can start its ISOs under Secure Boot). The patched source is exactly the pinned tarball plus that file. |
| GRUB BIOS images (`boot.img`/`core.img`, `unicode.pf2`) | distro GRUB packages, via `scripts/build-boot-assets.sh` | GPL-3.0-or-later | Distributed unmodified; source is the distro's GRUB source package |
| shim and MokManager (`shimx64.efi`, `mmx64.efi`, `shimaa64.efi`, `mmaa64.efi`) | https://github.com/rhboot/shim, taken **unmodified, with Microsoft's signature**, from the distro `shim-signed` package by `scripts/fetch-shim.sh` | BSD-2-Clause | Starts first on Secure Boot machines. Not pinned to one hash on purpose: Microsoft revokes old shims, so releases must pick up the current one. Each release lists the hash in `SHA256SUMS` and `shim-info.txt`. |
| BIOS boot sector / core image field offsets | Read from GRUB 2.12 headers `include/grub/i386/pc/boot.h` and `grub-core/osdep/…`/`util/setup.c` | GPL-3.0-or-later | Facts (offsets, blocklist layout) re-implemented independently in `bios.rs` (no code copied) |
| Catppuccin colour palettes | https://github.com/catppuccin/catppuccin | MIT, © Catppuccin | Colour values in `theme.rs` |
| ISO 9660 / Rock Ridge | ECMA-119, IEEE P1282 / RRIP specifications | n/a | Own reader in `iso9660.rs` |
| MBR / GPT | UEFI specification, public documentation | n/a | Own writer in `partition.rs` |
| ext4 on-disk format | kernel.org "ext4 Data Structures and Algorithms" documentation | n/a | Own minimal formatter in `ext4.rs`, checked with `e2fsck` |
| `fatfs` crate | https://github.com/rafalh/rust-fatfs | MIT | Formats and writes the FAT32 EFI partition |
| Authenticode, PKCS #7, X.509 | Microsoft "Windows Authenticode Portable Executable Signature Format" specification, RFC 2315, RFC 5280 | n/a | Own PE signer in `secureboot.rs` (no code from sbsigntool, pesign or osslsigncode); its output is checked against `sbverify` in tests and booted under real Secure Boot firmware in CI |
| `rsa`, `x509-cert`, `der`, `spki`, `pkcs8`, `const-oid`, `rand` crates | https://github.com/RustCrypto | MIT / Apache-2.0 | RSA key generation and signing, certificate building (pure Rust) |
| `libc` crate | https://github.com/rust-lang/libc | MIT / Apache-2.0 | Kernel `ioctl` calls to re-read partition tables |
| Rust crates | see `Cargo.lock` | MIT / Apache-2.0 | serde, clap, toml, sha2, crc32fast, uuid, tempfile, thiserror, anyhow |

Marsa calls no external programs when creating a stick. Only the optional
`marsa image --iso` shortcut uses `debugfs` (e2fsprogs) to copy ISOs into a fresh image.

If a snippet from another project is ever adapted, it will be listed here and in `NOTICE`
before it is merged.
