# Testing Marsa in virt-manager (no USB stick needed)

Marsa can write a **raw disk image** instead of a real stick. The image has the
same partitions and boot files as a real USB drive, so what boots here boots there.

```sh
# 1. build the boot files once (needs grub packages), or download them from a release
scripts/build-boot-assets.sh assets

# 2. make a 4 GiB test stick with two ISOs inside (ext4 data partition)
marsa image test.img --size 4G --iso ~/Downloads/ubuntu.iso --iso ~/Downloads/fedora.iso

# 3. let libvirt know about it
marsa libvirt test.img --firmware uefi > marsa-test.xml
virsh define marsa-test.xml
virt-manager        # open "marsa-test" and start it
```

* `--firmware bios` tests the legacy path, `--firmware uefi` the UEFI path.
* `--arch aarch64` prints a definition for an ARM64 VM (needs `qemu-system-aarch64`
  and AAVMF firmware, and an ARM64 `BOOTAA64.EFI` in the assets).
* The disk is attached as a **removable USB disk**, exactly like a real stick.
* Secure Boot must stay off (Marsa v0.1 does not sign its boot loader yet).
* Add ISOs later without recreating: attach the image with `losetup -P`, mount
  the `MARSA` partition and copy files in; or just rebuild with `--iso`.
* `marsa update test.img` refreshes menu, theme and boot files and keeps your ISOs.

## Plain QEMU

```sh
qemu-system-x86_64 -machine q35 -m 2G -enable-kvm \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file=vars.fd \
  -drive if=none,id=u,format=raw,file=test.img -device qemu-xhci -device usb-storage,drive=u,bootindex=1
```

For automated tests see `tests/qemu/` (serial-console boot checks used by CI).
