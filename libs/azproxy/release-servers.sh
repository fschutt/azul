#!/usr/bin/env bash
# release-servers.sh SHA SERIAL OUT_DIR HOST engine-x86_64-linux=FILE engine-aarch64-linux=FILE package-php=FILE package-php-browser=FILE
#
# Makes a release of the server programs (azproxy, azrun and azlin-root) as far as it goes without the release key. Run it on the computer
# that holds the key. It
#   1. checks that AZPROXY_RELEASE_PUBLIC_KEY holds the public release key (5,248 hex digits): a build of AzWorkspace or of the
#      azproxy command line without it can check no release and update nothing, so there is no release without it;
#   2. runs build-servers.sh of this folder on HOST (ssh; a build host, never a server with live sites: the
#      build fills some gigabytes) for the commit SHA, which must be pushed;
#   3. brings the six programs and the notice with their licences to OUT_DIR and compares each with the SHA-256 that the build wrote. It stops when
#      azlin-root has new bytes and an old version: a server with that version would keep the program it has;
#   4. runs ../azci-tools/install/release.sh prepare: OUT_DIR/release with the manifest (serial SERIAL, not signed), the programs, and
#      rows.json, the rows for the store. It stops when a file is missing for one of the two processors;
#   5. stops, and prints the commands that sign, upload and check it.
#
# package-php-browser is PHP for the browsers of visitors: `azproxy package` and `deploy` fetch it for a site with "runs": "browser".
# The engine and the PHP package are what AzWorkspace puts on a server with "Run apps on this server". None of them is built here: each FILE must
# be the one whose SHA-256 ../azci-tools/install/SERVER-FILES.md gives for this very name, with its origin and its licence.
#
# SERIAL is higher with every release (a date and a number: 2026122101). The version is the one of the crate azlin-azproxy.
# AZLIN_MANIFEST_NEEDS_CLIENT is the least client level that can update a server to this release (default: the level of the
# commit, see CLIENT_LEVEL in src/server_program.rs). AZLIN_MANIFEST_WORKSPACE names the AzWorkspace that goes with it.
set -euo pipefail
export LC_ALL=C

die() { printf 'release-servers.sh: %s\n' "$*" >&2; exit 2; }
[ $# -eq 8 ] || die "usage: release-servers.sh SHA SERIAL OUT_DIR HOST engine-x86_64-linux=FILE engine-aarch64-linux=FILE package-php=FILE package-php-browser=FILE"
SHA="$1" SERIAL="$2" HOST="$4"
key="$(printf '%s' "${AZPROXY_RELEASE_PUBLIC_KEY:-}" | tr -d '[:space:]')"
case "$key" in *[!0-9a-fA-F]*) die "AZPROXY_RELEASE_PUBLIC_KEY is not hex" ;; esac
[ "${#key}" = 5248 ] || die "AZPROXY_RELEASE_PUBLIC_KEY must hold the public release key (5248 hex digits, got ${#key}): programs built without it can check no release"
[ "${#SHA}" = 40 ] || die "SHA is the full id of a pushed commit"
case "$SERIAL" in '' | *[!0-9]*) die "SERIAL is a number, higher with every release" ;; esac
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# said before the build, which takes an hour: an app runs on an ARM server only when the release has the engine for it
for part in engine-x86_64-linux engine-aarch64-linux package-php package-php-browser; do
  case " ${*:5}" in *" $part="*) ;; *) die "$part=FILE is missing" ;; esac
done
for extra in "${@:5}"; do
  case "$extra" in engine-x86_64-linux=* | engine-aarch64-linux=* | package-php=* | package-php-browser=*) ;; *) die "'$extra' is none of engine-x86_64-linux=FILE, engine-aarch64-linux=FILE, package-php=FILE, package-php-browser=FILE" ;; esac
  [ -f "${extra#*=}" ] || die "${extra#*=} is not there"
  grep -qxF "${extra%%=*} $(shasum -a 256 "${extra#*=}" | cut -d' ' -f1)" "$HERE/../azci-tools/install/SERVER-FILES.md" || die "${extra#*=} is not the ${extra%%=*} of SERVER-FILES.md: write down where it comes from first"
done
[ ! -e "$3" ] || die "$3 exists: give a new folder"
mkdir -p "$3/build"
OUT="$(cd "$3" && pwd)"

echo "[1/3] building $SHA on $HOST"
REMOTE="azproxy-release-$SHA-$SERIAL"
ssh "$HOST" "mkdir -p jobs/$REMOTE"
scp -q "$HERE/build-servers.sh" "$HOST:jobs/$REMOTE/build-servers.sh"
# the build runs on when this connection ends; run the command again to go on waiting
ssh "$HOST" "cd jobs/$REMOTE && { [ -e started ] || { touch started; setsid -f nohup bash -c 'bash build-servers.sh $SHA out; echo \"exit \$?\" > ended' > log 2>&1 < /dev/null; }; }; while [ ! -e ended ]; do sleep 15; done; tail -n 8 log; grep -qx 'exit 0' ended" || die "the build failed: ssh $HOST cat jobs/$REMOTE/log"

echo "[2/3] collecting"
scp -q "$HOST:jobs/$REMOTE/out/*" "$OUT/build/"
grep -qx "commit $SHA" "$OUT/build/built.txt" || die "the build is of another commit"
entries=()
while read -r _ name sha size; do
  [ "$(shasum -a 256 "$OUT/build/$name" | cut -d' ' -f1)" = "$sha" ] && [ "$(wc -c < "$OUT/build/$name" | tr -d ' ')" = "$size" ] || die "$name arrived damaged"
  entries+=("${name#azproxy-}=$OUT/build/$name")
done < <(grep '^file ' "$OUT/build/built.txt")
[ "${#entries[@]}" = 7 ] || die "the build has ${#entries[@]} files, not the six programs and their licences"
for extra in "${@:5}"; do entries+=("$extra"); done
version="$(sed -n 's/^version //p' "$OUT/build/built.txt")"
level="$(sed -n 's/^client-level //p' "$OUT/build/built.txt")"
root_version="$(sed -n 's/^root-version //p' "$OUT/build/built.txt")"
python3 -B -I "$HERE/../azci-tools/install/release_rows.py" risen azlin-root "$root_version" \
  "x86_64-linux=$OUT/build/azproxy-root-x86_64-linux" "aarch64-linux=$OUT/build/azproxy-root-aarch64-linux" > "$OUT/released-programs.txt" || die "nothing was prepared"

echo "[3/3] the manifest and the rows"
AZLIN_MANIFEST_NEEDS_CLIENT="${AZLIN_MANIFEST_NEEDS_CLIENT:-$level}" bash "$HERE/../azci-tools/install/release.sh" prepare "$OUT/release" azproxy "$version" "$SERIAL" "$SHA" "azproxy --help" "${entries[@]}"
cat << NEXT

Nothing is signed or published yet. Before you sign: run build-servers.sh with the same commit on a second host that shares nothing with
$HOST, and compare the "file" lines of its built.txt with $OUT/build/built.txt. Then, with the release key:
  bash $HERE/../azci-tools/install/release.sh finish $OUT/release RELEASE_SIGN
which prints the lines of the upload. After the upload commit the lines of $OUT/released-programs.txt, added to
$HERE/../azci-tools/install/released-programs.txt, and then:
  bash $HERE/../azci-tools/install/release.sh fetched $OUT/release azproxy
A name that the download Worker does not know yet needs a deploy of it first (libs/azci-tools/worker/deploy.sh).
NEXT
