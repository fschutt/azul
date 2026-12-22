#!/bin/bash
# The root key of the updates: it names the release key, and nothing else is signed with it. Run it yourself in the app Terminal.
#   release_root.sh new FOLDER                                    makes root key 1 in three parts; it names the release key of this folder
#   release_root.sh name-key NUMBER FOLDER --root FILE [--key FILE]  names a release key again, or the next one, with two parts of the root
#   release_root.sh next NUMBER FOLDER --root FILE [--key-number N]  makes the root after this one, signed by both
#   release_root.sh check --root FILE                              tries the parts
# Guide: ROOT_KEY.md. FOLDER is new and takes public files only.
exec /usr/bin/python3 -I -B "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/release_root.py" "$@"
