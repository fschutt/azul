#!/bin/bash
# Puts the release key back into the keychain of this Mac from two parts.
# Guide: KEY_CUSTODY.md. Options: --help
exec /usr/bin/python3 -I -B "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/release_key_custody.py" restore "$@"
