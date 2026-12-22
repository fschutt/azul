#!/bin/bash
# The backup of the Android signing key: one encrypted file, two parts of the release key open it. Run it yourself in the app Terminal.
#   release_key_android.sh backup FILE     writes the key of this Mac into FILE
#   release_key_android.sh restore FILE    puts the key from FILE into the keychain of this Mac
# Guide: KEY_CUSTODY.md.
case "${1:-}" in
  backup | restore) ;;
  *) echo "usage: release_key_android.sh backup FILE | restore FILE" >&2; exit 2 ;;
esac
what="$1"
shift
exec /usr/bin/python3 -I -B "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/release_key_custody.py" "$what-android" "$@"
