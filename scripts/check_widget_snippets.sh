#!/usr/bin/env bash
# Builds every widget snippet of every shipped language against the generated bindings (ledger E119).
#
#   scripts/check_widget_snippets.sh <snippets> <codegen> [--lib <dir of libazul>] [lang ...]
#
# <snippets> is the folder `AZ_WIDGET_SNIPPETS_DIR` of the docgen test writes, <codegen> is
# `target/codegen`. The toolchains the runner image lacks are installed first (apt, scala-cli); a
# language whose tool is still missing is reported as skipped by doc/widget_snippets/check_snippets.py.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
if [ "$(uname -s)" = "Linux" ] && command -v apt-get >/dev/null 2>&1; then
  sudo apt-get update -qq || true
  sudo apt-get install -y -qq fp-compiler luajit lua5.4 ocaml-nox ocaml-dune libctypes-ocaml-dev \
    libffi-dev gfortran >/dev/null 2>&1 || echo "apt: some toolchains could not be installed"
fi
if ! command -v scala-cli >/dev/null 2>&1; then
  mkdir -p "$HOME/.local/bin"
  (curl -sSLf https://github.com/VirtusLab/scala-cli/releases/latest/download/scala-cli-x86_64-pc-linux.gz \
     | gunzip > "$HOME/.local/bin/scala-cli" && chmod +x "$HOME/.local/bin/scala-cli") \
    || echo "scala-cli could not be installed"
  export PATH="$HOME/.local/bin:$PATH"
fi
# The D binding needs a recent front end (the apt ldc is 2.098 and rejects `delete` as a name):
# dmd 2.113, the compiler the CI matrix uses.
if ! command -v dmd >/dev/null 2>&1 && [ "$(uname -s)" = "Linux" ]; then
  dmd_deb="$(mktemp -d)/dmd.deb"
  if curl -sSLf -o "$dmd_deb" https://downloads.dlang.org/releases/2.x/2.113.0/dmd_2.113.0-0_amd64.deb \
     && sudo apt-get install -y -qq "$dmd_deb" >/dev/null 2>&1; then
    echo "dmd installed"
  else
    echo "dmd could not be installed"
  fi
fi
# scripts/check_sdk_snippets.sh sets SNIPPET_CHECKER: the same toolchains, another checker.
exec python3 "${SNIPPET_CHECKER:-$here/../doc/widget_snippets/check_snippets.py}" "$@"
