# shellcheck shell=bash
# Read by gate_mac.sh and gate_linux.sh, from the folder of the repository.
# clippy_own FOLDER ARGS...: runs `cargo clippy ARGS` and shows what it says about the files of FOLDER, which is red. The engine's crates are
# the business of the CI's clippy job. A folder that is not there (the crate was moved) is red too: no line could name it.
clippy_own() {
  local folder="$1" out code
  shift
  if [ ! -d "$folder/src" ]; then echo "$folder has no crate: was it moved?"; return 1; fi
  out="$(mktemp)"
  cargo clippy "$@" > "$out" 2>&1
  code=$?
  if grep -q -F -e "--> $folder/" "$out"; then
    grep -F -B3 -A10 -e "--> $folder/" "$out" | head -300
    return 1
  fi
  if [ "$code" -ne 0 ]; then tail -40 "$out"; fi
  return "$code"
}
