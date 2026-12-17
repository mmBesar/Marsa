#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Make a stick from an ISO with the given marsa binary, boot it in QEMU (UEFI x86_64,
# Secure Boot off) and print what the serial console shows.
# Usage: e2e-uefi.sh <marsa-bin> <assets-dir> <iso> <seconds> [extra marsa image args]
set -euo pipefail
MARSA=$1 ASSETS=$2 ISO=$3 SECS=$4; shift 4
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
NAME=$(basename "$ISO")
MARSA_ASSETS_DIR=$ASSETS "$MARSA" image "$W/s.img" --size 1G --secure-boot off --iso "$ISO" \
  --serial --timeout 1 --default-iso "/isos/$NAME" --extra-params "${EXTRA_PARAMS:-console=ttyS0}" "$@" >/dev/null 2>&1
cp /usr/share/OVMF/OVMF_VARS_4M.fd "$W/vars.fd"
timeout "$SECS" qemu-system-x86_64 -machine q35 -m 2048 -display none -serial "file:$W/serial.log" -no-reboot \
  -drive if=none,id=u,format=raw,file="$W/s.img" -device qemu-xhci -device usb-storage,drive=u,bootindex=1 \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file="$W/vars.fd" || true
tr -d '\r' <"$W/serial.log" | sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g; s/\x1b[()][0-9AB]//g' >"${OUT_LOG:-/dev/stdout}"
