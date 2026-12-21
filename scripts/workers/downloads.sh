#!/usr/bin/env bash
# downloads.sh: the signed list of the files that azlin.io/dl offers, and the files themselves.
#
#   1.  scripts/workers/downloads.sh make DIR                  writes DIR/list.json, and where each file comes from
#                                                              (DIR/origins.json), from doc/workers/downloads/sources.json
#   2.  sign it with the release key: the signature goes into DIR/list.json.sig
#   3.  scripts/workers/downloads.sh upload DIR --verify PROGRAM --public-key FILE
#                                                              checks the signature, takes each file from its release, compares its
#                                                              SHA-256 with the list, puts it into the bucket, and the list last
#       scripts/workers/downloads.sh check --verify PROGRAM --public-key FILE
#                                                              fetches the live list and every file of it, and compares
#
#   PROGRAM is azlin_verify (libs/crypto/examples), FILE holds the public half of the release key in hex.
#   upload --all         puts every file again, also those the live list has already
#   upload --dry-run     checks the signature and says what it would put; needs no login, changes nothing
#
# make and upload read the releases with `gh`. upload needs the login of deploy.sh. No address of the website changes.
set -euo pipefail
command -v node >/dev/null 2>&1 || { echo "error: Node.js is not installed (version 22.13 or newer)" >&2; exit 2; }
exec node --disable-warning=ExperimentalWarning "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/downloads.mjs" "$@"
