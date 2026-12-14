#!/usr/bin/env bash
# run-case.sh [--role patched|stock|candidate] [--record] [--work DIR] <engine> <case id>
# Runs one case of regress/cases against one engine and prints one VERDICT line. See run_case.py for the roles and the verdicts.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PY="${PYTHON:-python3}"
"$PY" -c 'import sys
try:
    import tomllib
except ModuleNotFoundError:
    import tomli' 2>/dev/null || { echo "run-case.sh: needs Python 3.11 or newer (tomllib) or the package tomli; set PYTHON"; exit 2; }
exec "$PY" -I "$HERE/run_case.py" "$@"
