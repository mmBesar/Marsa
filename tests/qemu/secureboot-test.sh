#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Secure Boot end to end, in QEMU with Secure Boot firmware (Microsoft keys, as on real PCs):
#   1. a stick whose key is enrolled (MOK) boots an ISO whose kernel is NOT signed;
#   2. the same stick on a machine that has not enrolled the key does NOT boot;
#   3. a stick made with --secure-boot off is refused by Secure Boot firmware.
# Needs: qemu-system-x86, ovmf, virt-firmware (pip install virt-firmware), sbsigntool (optional).
# Usage: secureboot-test.sh <marsa-bin> <iso>
set -euo pipefail
MARSA=$1 ISO=$2
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
export MARSA_KEY_DIR="$W/keys"
NAME=$(basename "$ISO")
CODE=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd
MSVARS=/usr/share/OVMF/OVMF_VARS_4M.ms.fd

mkimg() { # outfile extra-args...
  local out=$1; shift
  "$MARSA" image "$out" --size 512M --iso "$ISO" --serial --timeout 1 \
    --default-iso "/isos/$NAME" --extra-params console=ttyS0 "$@" >/dev/null 2>&1
}
run() { # image vars log [seconds]
  timeout "${4:-90}" qemu-system-x86_64 -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on \
    -m 1536 -display none -serial "file:$3" -no-reboot \
    -drive if=pflash,format=raw,readonly=on,file=$CODE -drive if=pflash,format=raw,file="$2" \
    -drive if=none,id=u,format=raw,file="$1" -device qemu-xhci -device usb-storage,drive=u,bootindex=1 || true
}

mkimg "$W/sb.img"
KEY=$(ls "$MARSA_KEY_DIR"); [ "$(echo "$KEY" | wc -l)" = 1 ] || { echo "FAIL: expected exactly one key"; exit 1; }
CERT="$MARSA_KEY_DIR/$KEY/cert.pem"
[ "$(stat -c %a "$MARSA_KEY_DIR/$KEY/key.pem")" = 600 ] || { echo "FAIL: private key is not mode 600"; exit 1; }

# 1. key enrolled
virt-fw-vars --input $MSVARS --output "$W/enrolled.fd" --add-mok 11111111-2222-3333-4444-555555555555 "$CERT" >/dev/null 2>&1
run "$W/sb.img" "$W/enrolled.fd" "$W/1.log"
grep -q MARSA-TEST-OK "$W/1.log" || { echo "FAIL 1: enrolled key did not boot"; tail -c 1200 "$W/1.log" | cat -v; exit 1; }
echo "PASS 1: key enrolled -> unsigned-kernel ISO boots under Secure Boot"

# 2. not enrolled
cp $MSVARS "$W/plain.fd"
run "$W/sb.img" "$W/plain.fd" "$W/2.log" 30
if grep -q MARSA-TEST-OK "$W/2.log"; then echo "FAIL 2: booted without the key being enrolled"; exit 1; fi
echo "PASS 2: key not enrolled -> does not boot"

# 3. a plain (Secure Boot off) stick is refused
mkimg "$W/plain.img" --secure-boot off
run "$W/plain.img" "$W/enrolled.fd" "$W/3.log" 30
if grep -q MARSA-TEST-OK "$W/3.log"; then echo "FAIL 3: unsigned stick booted under Secure Boot"; exit 1; fi
grep -qa "Access Denied" "$W/3.log" || echo "note: no 'Access Denied' text seen (firmware wording differs)"
echo "PASS 3: --secure-boot off stick is refused by Secure Boot firmware"

# 4. update keeps the key and signs again; stick still boots
"$MARSA" update "$W/sb.img" >/dev/null 2>&1
run "$W/sb.img" "$W/enrolled.fd" "$W/4.log"
grep -q MARSA-TEST-OK "$W/4.log" || { echo "FAIL 4: stick did not boot after update"; exit 1; }
echo "PASS 4: update re-signs with the same key; still boots"
