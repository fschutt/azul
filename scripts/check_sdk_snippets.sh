#!/usr/bin/env bash
# Builds every program of the Sync SDK page in every shipped language against the generated bindings (ledger SDK-10).
#
#   scripts/check_sdk_snippets.sh <snippets> <codegen> [--lib <dir of libazul>] [--require lang,lang] [lang ...]
#
# <snippets> is the folder `azul-doc sdk-snippets <dir>` writes, <codegen> is `target/codegen`. The toolchains are the
# ones of scripts/check_widget_snippets.sh, which installs them; the checker is doc/sync_sdk/check_sdk_snippets.py.
here="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
export SNIPPET_CHECKER="$here/../doc/sync_sdk/check_sdk_snippets.py"
exec bash "$here/check_widget_snippets.sh" "$@"
