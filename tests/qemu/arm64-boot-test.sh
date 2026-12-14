#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Boot a Marsa stick on an emulated ARM64 machine (run on an ARM64 host).
# Needs: qemu-system-arm, qemu-efi-aarch64, xorriso, busybox-static, cpio,
# and a kernel unpacked to /tmp/kroot (see ci.yml).
# Usage: arm64-boot-test.sh <marsa-aarch64-binary>
set -euo pipefail
MARSA=$1
HERE=$(cd "$(dirname "$0")" && pwd)
K=$(ls /tmp/kroot/boot/vmlinuz-* | head -1)
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
"$HERE/make-test-assets.sh" "$K" "$W/isos"
"$MARSA" image "$W/s.img" --size 512M --iso "$W/isos/ubuntu-test.iso" \
  --serial --timeout 1 --default-iso /isos/ubuntu-test.iso --extra-params "console=ttyAMA0 console=ttyS0"
cp /usr/share/AAVMF/AAVMF_VARS.fd "$W/vars.fd"
ACCEL=tcg; [ -w /dev/kvm ] && ACCEL=kvm
timeout 600 qemu-system-aarch64 -M virt -accel "$ACCEL" -cpu max -m 2G -nic none -display none -serial "file:$W/serial.log" -no-reboot \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.fd -drive if=pflash,format=raw,file="$W/vars.fd" \
  -drive if=none,id=u,format=raw,file="$W/s.img" -device qemu-xhci -device usb-storage,drive=u,bootindex=1 || true
if grep -aq MARSA-TEST-OK "$W/serial.log"; then
  echo "PASS arm64 boot"; grep -a MARSA-CMDLINE "$W/serial.log" | tr -d '\r'
else
  echo "FAIL arm64 boot"; tail -c 3000 "$W/serial.log" | cat -v; exit 1
fi
