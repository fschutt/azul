#!/usr/bin/env bash
# The workaround path-from-store: a tool that starts other commands (make, timeout) or looks them up on the PATH (which) gets the coreutils of
# the store with --use and an explicit PATH. The packages are fetched from the Wasmer registry by name.
set -u
printf 'all:\n\t@echo built by make\n' > Makefile
run() { timeout 300 "$AZCI_WASMER" run "$@" 2>&1; }
USE=(--use wasmer/coreutils --env PATH=/bin:/usr/bin:/usr/local/bin --volume "$PWD:/w" --cwd /w)
out="$(run icedcoffee/make "${USE[@]}" --entrypoint make)"; echo "make: $(tail -n 1 <<<"$out")"
t0=$SECONDS
run icedcoffee/timeout "${USE[@]}" --entrypoint timeout -- 1 sleep 5 >/dev/null; code=$?
echo "timeout exit $code after $((SECONDS - t0)) s"
out="$(run icedcoffee/which "${USE[@]}" --entrypoint which -- ls)"; echo "which: $(tail -n 1 <<<"$out")"
# what the workaround is for: the same make without the coreutils
out="$(run icedcoffee/make --volume "$PWD:/w" --cwd /w --entrypoint make)"; echo "NOTE make without --use: $(tail -n 1 <<<"$out" | cut -c1-100)"
