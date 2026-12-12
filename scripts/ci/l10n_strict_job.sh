#!/usr/bin/env bash
# l10n_strict_job.sh: ONE runner job for the unit tests of every app that says words through the kit (E123, strict mode): a `t()` with no words
# panics in a build with debug assertions, so a test that says a word without keeping the app's words fails with an `[l10n]` line.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/l10n_strict_job.sh' --codegen --artifacts $'l10n-out/**'
# L10N_APPS names the packages (space separated; none named = all). One line `APP <package> exit <code> failed <n>` for each; the last lines are
# one `STEP <package> <exit>` each. The failing tests of every package are listed under `FAILED <package>:` with their first panic line.
set -uo pipefail
OUT="$PWD/l10n-out"
LINK="$PWD/l10n-link"
mkdir -p "$OUT" "$LINK"

# the library is built once: l10n_start_job.sh has made it already (L10N_LIB_READY=1)
if [ "${L10N_LIB_READY:-}" != 1 ]; then
  echo "=== STEP lib"
  cargo build -p azul-dll --features build-dll,test-hooks 2>&1 | tail -5
  code="${PIPESTATUS[0]}"
  cp target/debug/libazul.so "$LINK/" || exit 1
  echo "=== STEP lib: exit $code"
  [ "$code" = 0 ] || exit 1
fi
export AZ_LINK_PATH="$LINK"
export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

apps="${L10N_APPS:-azul-appkit AzTasks AzShow AzSheets AzPhoto AzMeet AzContacts AzPaint AzSetup AzTerm AzVideoCut AzMonitor AzDashboard AzInstallManager AzMusic AzPdf AzNotes AzNews AzPasswordManager AzReader AzClock AzPlayer AzCalculator AzERP AzMaps AzCode AzWriter AzCalendar AzMail AzReview AzDrive}"
names=()
codes=()
for pkg in $apps; do
  echo "=== app $pkg"
  # the kit's words are tested with the feature the apps turn on (`azul`): its localization tests need the library
  extra=""
  [ "$pkg" = azlin-appkit ] && extra="--features azul"
  cargo test -p "$(python3 scripts/demo_apps.py cargo-package "$pkg")" --lib --no-fail-fast $extra > "$OUT/$pkg.txt" 2>&1
  code=$?
  failed="$(grep -a -c '^test .* FAILED$' "$OUT/$pkg.txt")"
  echo "APP $pkg exit $code failed $failed"
  grep -a 'test result:\|could not compile\|^error\[' "$OUT/$pkg.txt" | cut -c1-200 | head -5
  if [ "$failed" != 0 ]; then
    # each failing test with its panic line (the `[l10n]` line names the key)
    grep -a '^test .* FAILED$' "$OUT/$pkg.txt" | sed 's/^test \(.*\) \.\.\. FAILED$/\1/' | while read -r t; do
      line="$(grep -a -A3 "^---- $t stdout ----" "$OUT/$pkg.txt" | grep -a 'panicked\|\[l10n\]' | head -2 | tr '\n' ' ' | cut -c1-260)"
      echo "FAILED $pkg: $t :: $line"
    done | head -150
  fi
  names+=("$pkg")
  codes+=("$code")
done

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
