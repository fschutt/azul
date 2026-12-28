#!/usr/bin/env bash
# release.sh: a release of a program of the install hosts, in two steps, so that the release key is asked for once and last.
#
#   release.sh prepare OUT_DIR PROGRAM VERSION SERIAL COMMIT NEXT PLATFORM[@LEVEL]=FILE...
#       Makes OUT_DIR (it must not exist): PROGRAM/manifest (format 2, with its issued line), the program files, the text of the record of each
#       program for Linux and macOS (FILE.release, what `azci node add` checks), and rows.json. Signs nothing, needs no key and no network.
#       An azci for a Mac gets the flag `restrict` in its ad hoc signature (mac_restrict.py), and it is read back from the file of the release: with it
#       no other program of the user reads the environment of azci. A file that is signed with a certificate has to have the flag already.
#   release.sh finish OUT_DIR RELEASE_SIGN
#       For the holder of the release key: RELEASE_SIGN FILE SIG signs the manifest and each record. Then every signature is checked with
#       azlin-verify and the release key (release_check.py), and the folder of the upload is made (OUT_DIR/upload). It uploads nothing and prints the commands.
#
# The issued time is the one of `prepare`. The install scripts refuse a manifest that is over 400 days old, or that has a lower serial than the one
# that is installed.
set -euo pipefail
export LC_ALL=C
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"

die() {
  printf 'release.sh: %s\n' "$*" >&2
  exit 2
}

sha384_of() {
  if command -v sha384sum > /dev/null 2>&1; then sha384sum "$1" | cut -d' ' -f1; else shasum -a 384 "$1" | cut -d' ' -f1; fi
}

# Every azci for a Mac in the release has the flag: read from the file that people get, before it is signed for and again before the upload.
restricted() { # OUT PROGRAM
  local file
  [ "$2" = azci ] || return 0
  for file in "$1/azci/azci-"*-macos; do
    [ ! -f "$file" ] || python3 -I "$HERE/mac_restrict.py" check "$file" || die "$file does not hide its environment: the flag restrict is missing"
  done
}

prepare() {
  [ $# -ge 7 ] || die "usage: release.sh prepare OUT_DIR PROGRAM VERSION SERIAL COMMIT NEXT PLATFORM[@LEVEL]=FILE..."
  local out="$1" program="$2" version="$3" serial="$4" commit="$5" next="$6"
  shift 6
  [ ! -e "$out" ] || die "$out exists: a release is never written over another one"
  printf '%s' "$commit" | grep -Eq '^[0-9a-f]{40}$' || die "the commit is 40 hex digits, not '$commit'"
  mkdir -p "$out"
  local one platform files=()
  for one in "$@"; do
    platform="${one%%=*}"
    case "$program-$platform" in
      azci-*-macos)
        # a copy: the file of the build stays what it is
        cp "${one#*=}" "$out/$platform.signed"
        python3 -I "$HERE/mac_restrict.py" check "$out/$platform.signed" > /dev/null 2>&1 || python3 -I "$HERE/mac_restrict.py" sign "$out/$platform.signed" || die "the azci for $platform does not get the flag restrict"
        files+=("$platform=$out/$platform.signed") ;;
      *) files+=("$one") ;;
    esac
  done
  bash "$HERE/make-manifest.sh" "$out" "$program" "$version" "$serial" "$next" - "${files[@]}"
  for one in "$out"/*.signed; do
    [ ! -f "$one" ] || rm -- "$one"
  done
  restricted "$out" "$program"
  python3 -I - "$out" "$program" "$version" "$serial" "$commit" << 'PY'
import hashlib, json, pathlib, sys
out, program, version, serial, commit = pathlib.Path(sys.argv[1]), *sys.argv[2:]
TARGETS = {"x86_64-linux": "x86_64-unknown-linux-musl", "aarch64-linux": "aarch64-unknown-linux-musl", "x86_64-macos": "x86_64-apple-darwin",
           "aarch64-macos": "aarch64-apple-darwin", "x86_64-windows": "x86_64-pc-windows-gnu"}  # worker/install-names.mjs
folder = out / program
rows, records = [], []
for line in (folder / "manifest").read_text().splitlines():
    words = line.split(" ")
    if words[0] != "file":
        continue
    platform, name, sha256, size, *level = words[1:]
    data = (folder / name).read_bytes()
    assert hashlib.sha256(data).hexdigest() == sha256 and len(data) == int(size), name
    if platform in TARGETS:
        target = TARGETS[platform] + ("-" + level[0] if level else "")
        rows.append({"name": program, "version": serial, "target": target, "file": name, "path": str((folder / name).resolve()),
                     "smoke": f"{program} {version}, serial {serial}, built from {commit}"})
    if program == "azci" and platform.split("-")[1] in ("linux", "macos"):
        arch, system = platform.split("-")
        record = folder / (name + ".release")
        record.write_text(f"azlin-azci-program 1\nos {system}\narch {arch}\nbytes {len(data)}\nsha384 {hashlib.sha384(data).hexdigest()}\n")
        records.append(record.name)
for kind in ("manifest", "manifest.sig"):
    rows.append({"name": f"{program}-install", "version": serial, "target": kind, "file": f"{program}-{kind}-{serial}", "path": str((folder / kind).resolve()),
                 "smoke": f"the {kind} of {program} {version}, serial {serial}"})
(out / "rows.json").write_text(json.dumps({"repo": "https://github.com/fschutt/azul", "commit": commit, "ref": "master", "rows": rows}, indent=1) + "\n")
(out / "to-sign.txt").write_text("".join(f"{program}/{name}\n" for name in ["manifest", *records]))
print(f"{len(rows)} rows, {1 + len(records)} files to sign")
PY
  # what is signed later is what was made here
  (cd "$out" && while read -r file; do printf '%s  %s\n' "$(sha384_of "$file")" "$file"; done < to-sign.txt > to-sign.sha384)
  cat "$out/$program/manifest"
  printf 'next, by the holder of the release key: bash %s/release.sh finish %s RELEASE_SIGN\n' "$HERE" "$out"
}

finish() {
  [ $# -eq 2 ] || die "usage: release.sh finish OUT_DIR RELEASE_SIGN"
  local out="$1" sign="$2" file want
  [ -f "$out/to-sign.sha384" ] || die "$out holds no prepared release"
  [ -x "$sign" ] || die "$sign is not a program"
  [ ! -e "$out/upload" ] || die "$out/upload exists"
  [ ! -d "$out/azci" ] || restricted "$out" azci
  while read -r want file; do
    [ "$(sha384_of "$out/$file")" = "$want" ] || die "$file changed after it was prepared: nothing was signed"
  done < "$out/to-sign.sha384"
  while read -r want file; do
    [ -e "$out/$file.sig" ] || "$sign" "$out/$file" "$out/$file.sig"
    python3 "$REPO/libs/azci-tools/release_check.py" ${RELEASE_KEY_FILE:+--key "$RELEASE_KEY_FILE"} file "$out/$file" "$out/$file.sig"
  done < "$out/to-sign.sha384"
  python3 "$HERE/store-rows.py" "$out/upload" "$out/rows.json"
  cat << TXT
signed and checked. The upload, with AZCI_TURSO_URL and AZCI_TURSO_TOKEN in the environment only:
  python3 $REPO/libs/azci-tools/upload.py --dry-run --list $out/upload-list.json $out/upload
  python3 $REPO/libs/azci-tools/upload.py --list $out/upload-list.json $out/upload
TXT
}

case "${1:-}" in
  prepare | finish) step="$1"; shift; "$step" "$@" ;;
  *) die "usage: release.sh prepare ... | release.sh finish ..." ;;
esac
