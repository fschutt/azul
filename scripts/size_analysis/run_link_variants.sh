#!/usr/bin/env bash
# Builds libazul once with the linker wrapper, then links it again with different linker flags and prints the sizes.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_link_variants.sh' --codegen --artifacts $'size-out/*.txt'
# Environment: OUT (default size-out), PROFILE (default prod-release), FEATURES (default dist).
set -uo pipefail
OUT="${OUT:-size-out}"
FEATURES="${FEATURES:-dist}"
PROFILE="${PROFILE:-prod-release}"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true

chmod +x scripts/size_analysis/linkwrap.sh
export CARGO_PROFILE_PROD_RELEASE_STRIP=none
export LINK_STASH="$PWD/link-stash"
start=$(date +%s)
cargo rustc --profile "$PROFILE" -p azul-dll --features "$FEATURES" --lib -- -C "linker=$PWD/scripts/size_analysis/linkwrap.sh" 2>&1 | tail -n 15
status=${PIPESTATUS[0]}
echo "build exit $status after $(( $(date +%s) - start )) s"
[ "$status" -eq 0 ] || exit "$status"
[ -f "$LINK_STASH/args.txt" ] || { echo "the linker wrapper did not run"; exit 1; }
head -n 12 "$LINK_STASH/args.txt" | cut -c1-200
grep -c '^arg: ' "$LINK_STASH/args.txt"
cc -Wl,--version 2>&1 | head -n 2
ls "$LINK_STASH/objects" | head -n 5
du -sh "$LINK_STASH"

V="$OUT/variants"
mkdir -p "$V"
RL="python3 scripts/size_analysis/relink.py $LINK_STASH"
try() { # name flags...
  local name="$1"; shift
  echo "--- $name"
  $RL "$V/$name.so" -Wl,-s "$@" 2>&1 | tail -n 3
}
ls -l "target/$PROFILE/libazul.so"
strip -o "$V/rustc_stripped.so" "target/$PROFILE/libazul.so"
ls -l "$V/rustc_stripped.so"
try base
try icf_safe -Wl,--icf=safe
try icf_all -Wl,--icf=all
try hash_gnu -Wl,--hash-style=gnu
try O2 -Wl,-O2
try combo_safe -Wl,--icf=safe -Wl,--hash-style=gnu -Wl,-O2
try combo_all -Wl,--icf=all -Wl,--hash-style=gnu -Wl,-O2
try relr_probe -Wl,-z,pack-relative-relocs
try nosep -Wl,-z,noseparate-code
try bsymbolic -Wl,-Bsymbolic
try bsymbolic_functions -Wl,-Bsymbolic-functions
try map -Wl,-Map="$PWD/$V/link.map"
try icf_all_print -Wl,--icf=all -Wl,--print-icf-sections
try icf_safe_print -Wl,--icf=safe -Wl,--print-icf-sections
xz -T0 -6 -f "$V/link.map" 2>/dev/null
for f in "$V"/icf_*_print.so.log; do xz -T0 -6 -f "$f" 2>/dev/null; done
echo "=== SIZES ==="
ls -l "$V"/*.so | awk '{print $5, $9}'
for f in "$V"/*.so; do
  echo "== $f"
  python3 -c "
import re, subprocess, sys
want = {'.text', '.rodata', '.eh_frame', '.data.rel.ro', '.rela.dyn', '.relr.dyn', '.dynsym', '.dynstr', '.hash', '.gnu.hash', '.eh_frame_hdr'}
out = subprocess.run(['readelf', '-SW', sys.argv[1]], capture_output=True, text=True).stdout
print(' '.join(f'{m.group(1)}={int(m.group(2), 16):,}' for m in re.finditer(r'\]\s+(\S+)\s+\S+\s+[0-9a-f]+\s+[0-9a-f]+\s+([0-9a-f]+)', out) if m.group(1) in want))
" "$f"
done

ls -l "$V"
# keep the size table, not the libraries (80 MB each)
for f in "$V"/*.so; do : > "$f.size"; wc -c < "$f" > "$f.size"; done
mkdir -p "$V/keep"
mv "$V"/*.size "$V"/*.xz "$V/keep/" 2>/dev/null || true
find "$V" -maxdepth 1 -name '*.so' -delete

# the static library: what the packages ship next to the .so
ls -l "target/$PROFILE/libazul.a"
bash scripts/strip_staticlib.sh "target/$PROFILE/libazul.a" 2>&1 | tail -n 3
strip --strip-debug --strip-unneeded "target/$PROFILE/libazul.a" || true
ls -l "target/$PROFILE/libazul.a"
echo "=== END ==="
