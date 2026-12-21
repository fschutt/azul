#!/bin/bash
# Proves that two parts (and the third, if it is there) give the release key. Stores nothing. Once a year.
# Guide: KEY_CUSTODY.md. Options: --help
exec /usr/bin/python3 -I -B "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/release_key_custody.py" check "$@"
