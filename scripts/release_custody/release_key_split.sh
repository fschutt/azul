#!/bin/bash
# Makes the offline copy of the release key: three parts, any two restore it. Run it yourself in the app Terminal.
# Guide: KEY_CUSTODY.md. Options: --help
exec /usr/bin/python3 -I -B "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/release_key_custody.py" split "$@"
