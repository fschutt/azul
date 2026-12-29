#!/usr/bin/env bash
# deploy.sh: brings one of our Cloudflare Workers online, checks it, and goes back when the check fails.
#
#   scripts/workers/deploy.sh NAME               deploy
#   scripts/workers/deploy.sh NAME --dry-run     show what a deploy would do; needs no login, changes nothing
#   scripts/workers/deploy.sh NAME --local       run the check against the Worker on this computer (workerd); no login
#   scripts/workers/deploy.sh NAME --check       run the check against the live Worker
#   scripts/workers/deploy.sh NAME --rollback    go back to the last version that passed the check
#
#   NAME: notify | meet | signer | downloads | token
#
#   --to VERSION          with --rollback: this version
#   --ask                 ask for every secret, also for the ones the script can make (a database that is not at Turso)
#   --settings            with meet: ask again for the address for reports of abuse
#   --rotate              make new database tokens, also when the Worker has some
#   --full-access-token   a database token without limits, when Turso refuses the limited one
#   --drop BINDING        the new version may lose this binding of the live one (may be given more than once)
#   --allow-dirty         deploy files that are not committed
#   --apps DIR            the checkout of azul-apps, for meet and token (default: $AZUL_APPS, or azul-apps beside this checkout)
#   --forget              with notify: ask for an e-mail address and delete it from the list
#
# Before the first deploy, once:  turso auth login   and a token for Cloudflare
#   (dashboard: My Profile, API Tokens, Create Token), which may do this with the account and the zone azlin.io:
#   Account / Workers Scripts / Edit, Account / Workers R2 Storage / Edit (downloads), Zone / Workers Routes / Edit, Zone / Zone / Read.
#
# Name the file that holds it for this one command:  CF_API_TOKEN_FILE=FILE scripts/workers/deploy.sh signer
# (CLOUDFLARE_API_TOKEN works too.) Do not `export` it. The tests, the build, turso and gh do not get it: deploy.sh takes it out of the environment
# first, and only cloudflare.py, which is one file of this repository without any package, is given it.
#
# A deploy: runs the tests of the Worker; finds the account that holds azlin.io; checks that the address is free or ours; builds, and
# compares the bindings with the live version; makes the database, its tables and its token; asks for what is missing, without
# showing it; deploys; waits; runs the check; notes the version as good, or goes back to the one before.
#
# No secret is printed, written to a file or put into an argument. Generated keys are kept in the keychain of this Mac.
set -euo pipefail
command -v node >/dev/null 2>&1 || { echo "error: Node.js is not installed (version 22.13 or newer)" >&2; exit 2; }
exec node --disable-warning=ExperimentalWarning "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/deploy.mjs" "$@"
