#!/usr/bin/env bash
# menu.sh: the boot menu of an image, to stdout: image/limine.conf with the image's version in the sentence
# that the boot loader shows, `Azlin Storage v1.2.0 is starting`. The version is AZLIN_IMAGE_VERSION, which
# azctl build sets, or the one of this source tree. The disk image and the ISO both take it from here. After
# an update the node writes the new version there (init/upgrade.rs).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="${AZLIN_IMAGE_VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' "$HERE/../Cargo.toml" | head -n 1)}"
case "$VERSION" in
  ''|*[!0-9A-Za-z.+-]*) echo "menu.sh: the version is letters, digits, dots, + and -, not '$VERSION'" >&2; exit 1 ;;
esac
grep -q '^interface_branding: Azlin Storage is starting$' "$HERE/limine.conf" || {
  echo "menu.sh: limine.conf has no line 'interface_branding: Azlin Storage is starting'" >&2; exit 1; }
sed "s/^interface_branding: Azlin Storage is starting\$/interface_branding: Azlin Storage $VERSION is starting/" "$HERE/limine.conf"
