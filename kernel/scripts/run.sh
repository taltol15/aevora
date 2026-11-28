#!/usr/bin/env bash
# Boot Aevora in QEMU. Serial output goes to this terminal.
#   scripts/run.sh            → window + serial console
#   scripts/run.sh headless   → serial console only
#   scripts/run.sh selftest   → run kernel self-tests; exit code 0 means all passed
# Set AEVORA_UEFI=1 to boot with UEFI firmware (OVMF) instead of BIOS.
set -euo pipefail
cd "$(dirname "$0")/.."
MODE="${1:-gui}"
# A fresh 1 MiB disk with a label in sector 0, for the virtio-blk driver.
mkdir -p target
printf 'AEVORA-DISK v1\nHello from the virtio block driver.\n' > target/disk.img
truncate -s 1M target/disk.img
COMMON=(-m 256M -serial stdio -no-reboot -device isa-debug-exit,iobase=0xf4,iosize=0x04
  -device virtio-rng-pci -drive file=target/disk.img,if=virtio,format=raw)
if [ "${AEVORA_UEFI:-0}" = "1" ]; then
  OVMF=""
  for f in /usr/share/ovmf/OVMF.fd /usr/share/OVMF/OVMF.fd /usr/share/qemu/OVMF.fd; do
    if [ -f "$f" ]; then OVMF="$f"; break; fi
  done
  [ -n "$OVMF" ] || { echo "UEFI firmware not found (install the ovmf package)"; exit 1; }
  COMMON+=(-bios "$OVMF")
fi
case "$MODE" in
  selftest)
    ISO=$(scripts/build-iso.sh selftest)
    set +e
    timeout 60 qemu-system-x86_64 "${COMMON[@]}" -cdrom "$ISO" -display none
    code=$?
    set -e
    # The kernel writes 0x10 (pass) or 0x11 (fail); QEMU exits with (code << 1) | 1.
    if [ $code -eq 33 ]; then echo "SELFTEST PASSED"; exit 0; fi
    echo "SELFTEST FAILED (qemu exit $code)"; exit 1 ;;
  headless) ISO=$(scripts/build-iso.sh); exec qemu-system-x86_64 "${COMMON[@]}" -cdrom "$ISO" -display none ;;
  *)        ISO=$(scripts/build-iso.sh); exec qemu-system-x86_64 "${COMMON[@]}" -cdrom "$ISO" ;;
esac
