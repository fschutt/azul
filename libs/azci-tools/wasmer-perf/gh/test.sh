#!/usr/bin/env bash
# test.sh: the stand-in gh.sh against an in-memory GitHub (mock_github.py), with the calls of rust.yml, demos.yml and post-release.yml and
# scripts/ci/release_upload.py. One RESULT line per check. Run at the repository root.
#   bash libs/azci-tools/wasmer-perf/gh/test.sh
# GH_RUNNER="wasmer run ..." is not used here: the checks run on this machine's bash, curl, jq and python3.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$PWD"
T="${GH_TEST_DIR:-${TMPDIR:-/tmp}/gh-shim-test.$$}"
mkdir -p "$T/bin" "$T/dist" "$T/up" "$T/dl" "$T/stale"
PORT="${GH_TEST_PORT:-$((20000 + RANDOM % 20000))}"
# fetch: the token of this test, no server knows it
export GH_TOKEN="test-token-not-secret" GITHUB_API_URL="http://127.0.0.1:$PORT" GITHUB_REPOSITORY="o/r"
unset GITHUB_TOKEN GH_REPO
printf '#!/usr/bin/env bash\nexec bash "%s/gh.sh" "$@"\n' "$HERE" > "$T/bin/gh"
chmod +x "$T/bin/gh"
export PATH="$T/bin:$PATH"
python3 -B "$HERE/mock_github.py" "$PORT" "$GH_TOKEN" "$T/requests.log" &
MOCK=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do curl -s -m 5 -o /dev/null "http://127.0.0.1:$PORT/" && break; sleep 0.3; done
FAILS=0
check() { # check <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "RESULT | gh | $1 | ok"; else echo "RESULT | gh | $1 | FAIL | expected [$2] got [$3]"; FAILS=$((FAILS + 1)); fi
}
code() { "$@" >/dev/null 2>&1; echo $?; }

# api: the calls of demos.yml and post-release.yml
check "api paginate with jq (post-release.yml)" "success" "$(gh api "repos/o/r/actions/runs/7/jobs?per_page=2" --paginate --jq '.jobs[] | select(.name == "Deploy to GitHub Pages") | .conclusion' | head -1)"
check "api paginate, objects (demos.yml)" "4" "$(gh api --paginate "repos/o/r/actions/runs/7/jobs?per_page=2" --jq '.jobs[] | {name, status, conclusion}' | wc -l | tr -d ' ')"
check "api total_count (demos.yml)" "4" "$(gh api "repos/o/r/actions/runs/7/jobs?per_page=2" --jq '.total_count')"
check "api without jq prints the body" "4" "$(gh api "repos/o/r/actions/runs/7/jobs?per_page=2" | jq -r '.total_count')"
check "api, token refused" "1" "$(GH_TOKEN=wrong code gh api repos/o/r/actions/runs/7/jobs)"
check "api, 404 stops" "1" "$(code gh api repos/o/r/nothing)"

# release: rust.yml and demos.yml
check "release view of a missing tag fails" "1" "$(code gh release view v1 --repo o/r)"
check "release create (rust.yml flags)" "ok" "$(gh release create v1 --repo o/r --title "Azul v1" --notes "Notes with spaces" --latest=false >/dev/null 2>&1 && echo ok)"
check "release view after create" "0" "$(code gh release view v1 --repo o/r)"
check "release create twice fails" "1" "$(code gh release create v1 --repo o/r --title x --notes y)"
check "release create stored title, notes and latest" "Azul v1|Notes with spaces|false" "$(gh api repos/o/r/releases/tags/v1 --jq '[.name, .body, .make_latest] | join("|")')"
printf 'alpha\n' > "$T/dist/a-one.bin"; printf 'beta beta\n' > "$T/dist/a-two.bin"; head -c 300000 /dev/urandom > "$T/dist/b-big.dat"
check "release upload three files" "3" "$(gh release upload v1 "$T/dist/a-one.bin" "$T/dist/a-two.bin" "$T/dist/b-big.dat" --repo o/r >/dev/null 2>&1; gh api repos/o/r/releases/tags/v1 --jq '.assets | length')"
check "release upload again without --clobber fails" "1" "$(code gh release upload v1 "$T/dist/a-one.bin" --repo o/r)"
printf 'alpha changed\n' > "$T/dist/a-one.bin"
check "release upload --clobber replaces" "3" "$(gh release upload v1 "$T/dist/a-one.bin" --repo o/r --clobber >/dev/null 2>&1; gh api repos/o/r/releases/tags/v1 --jq '.assets | length')"
check "release upload missing file fails" "1" "$(code gh release upload v1 "$T/dist/none.bin" --repo o/r)"
check "release download --pattern (post-release.yml flags)" "alpha changed" "$(gh release download v1 --repo o/r --pattern 'a-one.bin' --dir "$T/dl" --clobber 2>/dev/null; cat "$T/dl/a-one.bin")"
check "release download glob" "2" "$(gh release download v1 --repo o/r --pattern 'a-*.bin' --dir "$T/dl" --clobber 2>/dev/null; ls "$T/dl" | grep -c '^a-')"
check "release download binary file is exact" "same" "$(gh release download v1 --repo o/r --pattern 'b-big.dat' --dir "$T/dl" --clobber 2>/dev/null; cmp -s "$T/dist/b-big.dat" "$T/dl/b-big.dat" && echo same || echo differs)"
check "release download without --clobber on an existing file fails" "1" "$(code gh release download v1 --repo o/r --pattern 'a-one.bin' --dir "$T/dl")"
check "release download without a match fails" "1" "$(code gh release download v1 --repo o/r --pattern 'nothing*' --dir "$T/dl" --clobber)"
check "unknown call stops with 2" "2" "$(code gh pr list)"

# the real script of demos.yml on top of the stand-in
printf 'one\n' > "$T/up/AzWidgets-android-arm64.apk"; printf 'two\n' > "$T/up/azul-linux-x86_64.tar.gz"; printf '{}' > "$T/up/release-assets.json"
( cd "$ROOT" && python3 -B scripts/ci/release_upload.py --repo o/r --tag v1 --dir "$T/up" --skip release-assets.json --staging "$T/stage" > "$T/ru1.log" 2>&1 ); echo "$?" > "$T/ru1.code"
check "release_upload.py first run exit" "0" "$(cat "$T/ru1.code")"
check "release_upload.py first run says" "2 new" "$(grep -o '[0-9]* new' "$T/ru1.log" | head -1)"
( cd "$ROOT" && python3 -B scripts/ci/release_upload.py --repo o/r --tag v1 --dir "$T/up" --skip release-assets.json --staging "$T/stage" > "$T/ru2.log" 2>&1 ); echo "$?" > "$T/ru2.code"
check "release_upload.py second run exit" "0" "$(cat "$T/ru2.code")"
check "release_upload.py second run leaves both unchanged" "2 unchanged" "$(grep -o '[0-9]* unchanged' "$T/ru2.log" | head -1)"
printf 'two changed\n' > "$T/up/azul-linux-x86_64.tar.gz"
( cd "$ROOT" && python3 -B scripts/ci/release_upload.py --repo o/r --tag v1 --dir "$T/up" --skip release-assets.json --staging "$T/stage" > "$T/ru3.log" 2>&1 ); echo "$?" > "$T/ru3.code"
check "release_upload.py replaces a changed file" "1 replaced" "$(grep -o '[0-9]* replaced' "$T/ru3.log" | head -1)"
check "release_upload.py leaves no .upload asset" "0" "$(gh api repos/o/r/releases/tags/v1 --jq '[.assets[] | select(.name | endswith(".upload"))] | length')"
check "release_upload.py content on the release" "two changed" "$(gh release download v1 --repo o/r --pattern 'azul-linux-x86_64.tar.gz' --dir "$T/dl" --clobber 2>/dev/null; cat "$T/dl/azul-linux-x86_64.tar.gz")"
echo "RESULT | gh | requests served | $(wc -l < "$T/requests.log" | tr -d ' ') | statuses $(awk '{print $NF}' "$T/requests.log" | sort | uniq -c | tr -s ' ' | tr '\n' ',' )"
kill "$MOCK" 2>/dev/null
echo "RESULT | gh | summary | $FAILS failed"
exit $((FAILS > 0))
