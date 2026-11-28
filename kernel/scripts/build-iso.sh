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

ROOT=target/iso_root
rm -rf "$ROOT"
mkdir -p "$ROOT/boot/limine" "$ROOT/EFI/BOOT"
cp "$KERNEL" "$ROOT/boot/aevora-kernel"
if [ "$MODE" = "selftest" ]; then
  # Boot straight into the self-test entry.
  sed -e 's/^timeout: .*/timeout: 0/' -e '/^\/Aevora Kernel$/,/^$/d' limine.conf > "$ROOT/boot/limine/limine.conf"
  OUT=target/aevora-selftest.iso
else
  cp limine.conf "$ROOT/boot/limine/limine.conf"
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
