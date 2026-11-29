#!/usr/bin/env bash
# Build a bootable Aevora ISO (BIOS + UEFI) with the Limine bootloader.
#   scripts/build-iso.sh            → target/aevora.iso (normal boot)
#   scripts/build-iso.sh selftest   → target/aevora-selftest.iso (runs kernel self-tests, then powers off)
set -euo pipefail
cd "$(dirname "$0")/.."
LIMINE_TAG="v9.6.7-binary"
MODE="${1:-normal}"

if [ ! -d target/limine ]; then
  git clone --quiet --branch="$LIMINE_TAG" --depth=1 https://github.com/limine-bootloader/limine.git target/limine
fi
make -s -C target/limine >/dev/null

cargo build --release --quiet
KERNEL=target/x86_64-unknown-none/release/aevora-kernel
# User programs: a separate workspace, built for ring 3 at 0x400000.
(cd user && cargo build --release --quiet)
PROGRAMS="hello spinner crash snoop dice files clock sketch edit ask"

ROOT=target/iso_root
rm -rf "$ROOT"
mkdir -p "$ROOT/boot/limine" "$ROOT/EFI/BOOT" "$ROOT/bin"
cp "$KERNEL" "$ROOT/boot/aevora-kernel"
MODULES=""
for p in $PROGRAMS; do
  cp "user/target/x86_64-unknown-none/release/$p" "$ROOT/bin/$p"
  MODULES="$MODULES    module_path: boot():/bin/$p\n"
done
# The self-test boot also carries the throwaway CA from make-test-certs.sh.
if [ "$MODE" = "selftest" ] && [ -f target/tls/ca.der ]; then
  mkdir -p "$ROOT/test"
  cp target/tls/ca.der "$ROOT/test/ca.der"
  MODULES="$MODULES    module_path: boot():/test/ca.der\n"
fi
# Every boot entry loads the programs next to the kernel.
CONF=$(awk -v mods="$MODULES" '{ print } /^    path: / { printf "%s", mods }' limine.conf)
if [ "$MODE" = "selftest" ]; then
  # Boot straight into the self-test entry.
  printf '%s\n' "$CONF" | sed -e 's/^timeout: .*/timeout: 0/' -e '/^\/Aevora Kernel$/,/^$/d' > "$ROOT/boot/limine/limine.conf"
  OUT=target/aevora-selftest.iso
else
  printf '%s\n' "$CONF" > "$ROOT/boot/limine/limine.conf"
  OUT=target/aevora.iso
fi
cp target/limine/limine-bios.sys target/limine/limine-bios-cd.bin target/limine/limine-uefi-cd.bin "$ROOT/boot/limine/"
cp target/limine/BOOTX64.EFI "$ROOT/EFI/BOOT/"

xorriso -as mkisofs -quiet -R -r -J \
  -b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table -hfsplus \
  -apm-block-size 2048 --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  "$ROOT" -o "$OUT" 2>/dev/null
./target/limine/limine bios-install "$OUT" 2>/dev/null
echo "$OUT"
