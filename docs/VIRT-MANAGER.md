# Testing Marsa in virt-manager (no USB stick needed)

Marsa can write a **raw disk image** instead of a real stick. The image has the
same partitions and boot files as a real USB drive, so what boots here boots there.

```sh
# 1. make a 4 GiB test stick (no other tools needed)
marsa image test.img --size 4G

# 2. put ISOs on it: mount the image's data partition like a real stick
sudo losetup -fP --show test.img          # prints e.g. /dev/loop0
sudo mount /dev/loop0p1 /mnt && sudo cp ~/Downloads/*.iso /mnt/ && sudo umount /mnt
sudo losetup -d /dev/loop0
#    (or, if e2fsprogs is installed:  marsa image test.img --size 4G --iso a.iso --iso b.iso)

# 3. let libvirt know about it
marsa libvirt test.img --firmware uefi > marsa-test.xml
virsh define marsa-test.xml
virt-manager        # open "marsa-test" and start it
```

* `--firmware bios` tests the legacy path, `--firmware uefi` the UEFI path.
* `--arch aarch64` prints a definition for an ARM64 VM (needs `qemu-system-aarch64`
  and AAVMF firmware, and an ARM64 `BOOTAA64.EFI` in the assets).
* The disk is attached as a **removable USB disk**, exactly like a real stick.
* **Secure Boot must be off.** Marsa v0.1 does not sign its boot loader, so a Secure Boot
  firmware shows `Access Denied` and the stick never starts. `marsa libvirt` already
  switches it off. If you create the VM by hand in virt-manager, choose Firmware
  `UEFI x86_64: …/OVMF_CODE.fd` (the one **without** `secboot`), or in the XML:
  `<firmware><feature enabled="no" name="secure-boot"/></firmware>`.
* **virt-manager normally uses the *system* connection.** Define the VM there:
  `sudo virsh define marsa-test.xml` (plain `virsh` talks to a separate per-user
  connection and will not show up in virt-manager). The qemu user usually cannot read
  your home folder, so put the image in `/var/lib/libvirt/images/`.
* Re-defining: `sudo virsh undefine --nvram marsa-test` removes an old definition first.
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
