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
* **Secure Boot.** A stick made with Secure Boot support (the default) boots with Secure
  Boot **off** or **on**. `marsa libvirt` switches it off in the VM; add `--secure-boot`
  to turn it on and rehearse the real first-boot key approval (see
  [SECURE-BOOT.md](SECURE-BOOT.md)). A stick made with `--secure-boot off` shows
  `Access Denied` on a Secure Boot firmware. If you create the VM by hand in
  virt-manager, choose Firmware `UEFI x86_64: …/OVMF_CODE.fd` (without `secboot`) for
  off, or the `secboot` entry for on.
* **Which connection?** virt-manager shows VMs of one *connection* (QEMU/KVM "system", or
  "User session"). `virsh define` must use the same one, or the VM will not appear:
  `virsh -c qemu:///session define marsa-test.xml` for the user session (no `sudo`), or
  `sudo virsh -c qemu:///system define marsa-test.xml` for the system one. The system
  connection's qemu user usually cannot read your home folder, so put the image in
  `/var/lib/libvirt/images/`.
* Re-defining: `virsh undefine --nvram marsa-test` (same connection, `sudo` only for the system one) removes an old definition first.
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
