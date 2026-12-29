#!/usr/bin/env bash
# menu.sh: the boot menu of an image, to stdout: image/limine.conf with the version of this source tree in
# the sentence that the boot loader shows, `Azlin Storage 0.3.2 is starting`. The disk image and the ISO
# both take it from here. After an update the node writes the new version there (init/upgrade.rs).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="$(sed -n 's/^version = "\([0-9A-Za-z.+-]*\)"$/\1/p' "$HERE/../Cargo.toml" | head -n 1)"
[ -n "$VERSION" ] || { echo "menu.sh: no version in $HERE/../Cargo.toml" >&2; exit 1; }
grep -q '^interface_branding: Azlin Storage is starting$' "$HERE/limine.conf" || {
  echo "menu.sh: limine.conf has no line 'interface_branding: Azlin Storage is starting'" >&2; exit 1; }
sed "s/^interface_branding: Azlin Storage is starting\$/interface_branding: Azlin Storage $VERSION is starting/" "$HERE/limine.conf"
