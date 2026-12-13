#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Boot a Marsa image in QEMU (UEFI or BIOS) and check the serial log.
# Usage: boot-test.sh <marsa-bin> <assets-dir|-> (- = use the assets built into the binary)
#   args:  <marsa-bin> <assets> <iso> <uefi|bios> <mbr|gpt> [expected-cmdline-substring]
set -euo pipefail
MARSA=$1 ASSETS=$2 ISO=$3 MODE=$4 TABLE=$5 EXPECT=${6:-}
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
NAME=$(basename "$ISO")
AS=(); [ "$ASSETS" = "-" ] || AS=(--assets "$ASSETS")
"$MARSA" image "$W/s.img" --size 512M "${AS[@]}" --table "$TABLE" --iso "$ISO" \
  --serial --timeout 1 --default-iso "/isos/$NAME" --extra-params "console=ttyS0" >/dev/null 2>&1
ARGS=(-machine q35 -m 1024 -display none -serial "file:$W/serial.log" -no-reboot
      -drive if=none,id=u,format=raw,file="$W/s.img" -device qemu-xhci -device usb-storage,drive=u,bootindex=1)
if [ "$MODE" = uefi ]; then
  cp /usr/share/OVMF/OVMF_VARS_4M.fd "$W/vars.fd"
  ARGS+=(-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file="$W/vars.fd")
fi
timeout 120 qemu-system-x86_64 "${ARGS[@]}" || true
if grep -q MARSA-TEST-OK "$W/serial.log" && { [ -z "$EXPECT" ] || grep -a "MARSA-CMDLINE" "$W/serial.log" | grep -qF -- "$EXPECT"; }; then
  echo "PASS $NAME $MODE $TABLE"; grep -a MARSA-CMDLINE "$W/serial.log" | tr -d '\r'
else
  echo "FAIL $NAME $MODE $TABLE"; tail -c 1500 "$W/serial.log" | cat -v; exit 1
fi
