# Third-party components and sources

Marsa's code is original work, licensed GPL-3.0-or-later. **No code was copied from
Ventoy or any other multi-boot project.** Facts used, and from where:

| What | Source | Licence | How used |
|------|--------|---------|----------|
| GRUB 2.12 boot loader (`BOOTX64.EFI`, `BOOTAA64.EFI`, BIOS `boot.img`/`core.img`, `unicode.pf2`) | distro GRUB packages, built by `scripts/build-boot-assets.sh` with `grub-mkimage` | GPL-3.0-or-later | Distributed unmodified in release assets; source is the distro's GRUB source package |
| BIOS boot sector / core image field offsets | Read from GRUB 2.12 headers `include/grub/i386/pc/boot.h` and `grub-core/osdep/…`/`util/setup.c` | GPL-3.0-or-later | Facts (offsets, blocklist layout) re-implemented independently in `bios.rs` (no code copied) |
| Catppuccin colour palettes | https://github.com/catppuccin/catppuccin | MIT, © Catppuccin | Colour values in `theme.rs` |
| ISO 9660 / Rock Ridge | ECMA-119, IEEE P1282 / RRIP specifications | n/a | Own reader in `iso9660.rs` |
| MBR / GPT | UEFI specification, public documentation | n/a | Own writer in `partition.rs` |
| Rust crates | see `Cargo.lock` | MIT / Apache-2.0 | serde, clap, toml, sha2, crc32fast, uuid, tempfile, thiserror, anyhow |

Runtime tools called as programs (not linked): e2fsprogs, dosfstools, exfatprogs,
ntfs-3g, mtools, util-linux.

If a snippet from another project is ever adapted, it will be listed here and in `NOTICE`
before it is merged.
