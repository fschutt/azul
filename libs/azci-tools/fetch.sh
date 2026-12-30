#!/usr/bin/env bash
# fetch.sh: downloads for the builds of the store. `. fetch.sh` gives two functions, for bash 3.2 and newer:
#
#   fetch URL SHA256 FILE            FILE holds the bytes with this SHA-256; a file that is right already stays as it is
#   fetch_part URL FIRST LAST FILE   the bytes FIRST to LAST of URL, added to the end of FILE: for a server that gives a large file in parts
#
# Both end with 0, or with 1 after a sentence that names the address and the reason. A server that sends less than 1000 bytes a second for a minute
# counts as a broken connection, and one try takes an hour at most. A broken connection gets five tries. Two answers are final at once: "there is no
# such file" (404), and a whole file with another SHA-256, because then the pin or the file at the address has changed.
# The pause before the second try is AZCI_DOWNLOAD_PAUSE seconds (2 when it is not set), and it doubles with each try.

# fetch_sha256 FILE: its SHA-256; macOS has shasum where Linux has sha256sum
fetch_sha256() {
  local line
  if command -v sha256sum > /dev/null; then line="$(sha256sum < "$1")"; else line="$(shasum -a 256 < "$1")"; fi || return 1
  printf '%s\n' "${line%% *}"
}

_fetch_tries() { # URL FILE [option of curl...]
  local url="$1" file="$2" try code status pause="${AZCI_DOWNLOAD_PAUSE:-2}"
  shift 2
  case "$pause" in "" | *[!0123456789]*) pause=2 ;; esac
  command -v curl > /dev/null || { echo "fetch: curl is missing on this computer" >&2; return 1; }
  for try in 1 2 3 4 5; do
    code=0
    status="$(curl -fsSL --proto '=https,file' --connect-timeout 30 --speed-limit 1000 --speed-time 60 --max-time 3600 -w '%{http_code}' "$@" -o "$file" "$url" < /dev/null)" || code=$?
    [ "$code" != 0 ] || return 0
    # curl ends with 22 for an answer of 400 or more; 408, 425 and 429 mean "later"
    case "$code $status" in "22 408" | "22 425" | "22 429") ;; "22 4"*) break ;; esac
    [ "$try" = 5 ] || { sleep "$pause"; pause=$((pause * 2)); }
  done
  rm -f "$file"
  echo "fetch: $url did not come (tries: $try, the last end of curl: $code, HTTP $status)" >&2
  return 1
}

fetch() {
  local url="$1" want="$2" file="$3" got
  if [ -f "$file" ]; then got="$(fetch_sha256 "$file")" || return 1; [ "$got" != "$want" ] || return 0; fi
  _fetch_tries "$url" "$file.part" || return 1
  got="$(fetch_sha256 "$file.part")" || return 1
  if [ "$got" != "$want" ]; then
    rm -f "$file.part"; echo "fetch: $url gave a file with the SHA-256 $got; the pinned one is $want" >&2; return 1
  fi
  mv "$file.part" "$file"
}

fetch_part() {
  local url="$1" first="$2" last="$3" file="$4" size
  _fetch_tries "$url" "$file.piece" -r "$first-$last" || return 1
  size="$(wc -c < "$file.piece")" || return 1
  [ "$size" -eq $((last - first + 1)) ] || { rm -f "$file.piece"; echo "fetch: $url gave $((size)) bytes for the part $first-$last" >&2; return 1; }
  cat "$file.piece" >> "$file" && rm -f "$file.piece"
}
