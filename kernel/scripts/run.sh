#!/usr/bin/env bash
# Boot Aevora in QEMU. Serial output goes to this terminal.
#   scripts/run.sh            → window + serial console
#   scripts/run.sh headless   → serial console only
#   scripts/run.sh selftest   → run kernel self-tests; exit code 0 means all passed
# Set AEVORA_UEFI=1 to boot with UEFI firmware (OVMF) instead of BIOS.
set -euo pipefail
cd "$(dirname "$0")/.."
MODE="${1:-gui}"
# The virtio disk. The kernel formats a blank disk with AevFS on first boot.
# Normal runs keep target/disk.img (16 MiB), so files survive reboots;
# self-tests always start from a blank 4 MiB disk.
mkdir -p target
if [ "$MODE" = "selftest" ]; then
  DISK=target/selftest-disk.img
  rm -f "$DISK"
  truncate -s 4M "$DISK"
else
  DISK=target/disk.img
  [ -f "$DISK" ] || truncate -s 16M "$DISK"
fi
# Fresh certificates for the TLS test servers (10.0.2.101–103).
TLS=$(scripts/make-test-certs.sh target/tls)
HTTPS="python3 scripts/test-https.py"
# A stand-in for Aevora Cloud at 10.0.2.104, with one file already "on the web".
printf '{"files": {"/Kernel/from-the-web.txt": {"content": "Written in Aevora OS.\\n", "modified": 1000}}}' > target/mock-cloud.json
NETDEV="user,id=n0,guestfwd=tcp:10.0.2.100:80-cmd:sh scripts/test-http.sh,guestfwd=tcp:10.0.2.101:443-cmd:$HTTPS $TLS/server.pem $TLS/server.key,guestfwd=tcp:10.0.2.102:443-cmd:$HTTPS $TLS/server.pem $TLS/server.key,guestfwd=tcp:10.0.2.103:443-cmd:$HTTPS $TLS/self.pem $TLS/self.key,guestfwd=tcp:10.0.2.104:80-cmd:python3 scripts/test-cloud.py target/mock-cloud.json"
# AEVORA_HW=vmware: hardware like a VMware ESXi VM instead of virtio: a q35
# machine (AHCI SATA disk), an e1000 network card, the VMware display
# adapter, and no virtio-rng (random numbers come from RDRAND).
# AEVORA_HW=vmware-e1000e: the same with the newer E1000E card.
case "${AEVORA_HW:-virtio}" in
  vmware|vmware-e1000e)
    NIC=e1000; [ "${AEVORA_HW}" = "vmware-e1000e" ] && NIC=e1000e
    DEVICES=(-machine q35 -cpu max -vga vmware
      -drive "file=$DISK,if=none,format=raw,id=d0" -device ide-hd,drive=d0,bus=ide.0
      -netdev "$NETDEV" -device "$NIC,netdev=n0") ;;
  *)
    DEVICES=(-device virtio-rng-pci -drive "file=$DISK,if=virtio,format=raw"
      -netdev "$NETDEV" -device virtio-net-pci,netdev=n0) ;;
esac
COMMON=(-m 256M -serial stdio -no-reboot -device isa-debug-exit,iobase=0xf4,iosize=0x04 "${DEVICES[@]}"
)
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
