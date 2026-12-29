#!/usr/bin/env bash
# gh.sh: the calls of the GitHub CLI that our workflows make, on bash, curl and jq. gh itself does not build for WASI.
#   gh api [-X METHOD] [-f key=value]... [-F key=value]... [--paginate] [--jq FILTER] PATH
#   gh release view TAG [--repo OWNER/NAME]
#   gh release create TAG [--title T] [--notes N] [--latest=false] [--prerelease] [--target REF] [--repo OWNER/NAME]
#   gh release upload TAG FILE... [--clobber] [--repo OWNER/NAME]
#   gh release download TAG --pattern GLOB [--dir DIR] [--clobber] [--repo OWNER/NAME]
# The address is $GITHUB_API_URL (default https://api.github.com). The token is $GH_TOKEN or $GITHUB_TOKEN. The repository is --repo,
# $GH_REPO or $GITHUB_REPOSITORY. Any other call stops with exit 2 and a message. Only bash 3.2 features are used.
set -uo pipefail
API="${GITHUB_API_URL:-https://api.github.com}"
TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-}}"
REPO="${GH_REPO:-${GITHUB_REPOSITORY:-}}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/gh-shim.XXXXXX")" # the job's temp folder is thrown away with the job: nothing is deleted here

die() { echo "gh: $*" >&2; exit 1; }
usage() { echo "gh: this stand-in handles api and release view, create, upload, download only: $*" >&2; exit 2; }

# call METHOD URL [curl args...]: the body goes to $WORK/body, the headers to $WORK/head, the status is in $STATUS.
call() {
  local method="$1" url="$2"; shift 2
  local auth=()
  [ -n "$TOKEN" ] && auth=(-H "Authorization: Bearer $TOKEN")
  STATUS="$(curl -sS --connect-timeout 30 --speed-limit 1000 --speed-time 60 -X "$method" -D "$WORK/head" -o "$WORK/body" -w '%{http_code}' \
    -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2022-11-28' -A azci-gh \
    ${auth[@]+"${auth[@]}"} "$@" "$url")" || die "the request to $url failed"
}
# fail_on_error: a status of 400 or more stops with the message of the API, as gh does.
fail_on_error() {
  case "$STATUS" in
    [45]??) die "$(jq -r '.message // empty' "$WORK/body" 2>/dev/null | head -n 1) (HTTP $STATUS)" ;;
  esac
}
need_repo() { [ -n "$REPO" ] || die "no repository: use --repo OWNER/NAME"; }
# release_json TAG: the release of a tag in $WORK/release.json; stops when there is none.
release_json() {
  need_repo
  call GET "$API/repos/$REPO/releases/tags/$1"
  [ "$STATUS" = 404 ] && die "release not found"
  fail_on_error
  cp "$WORK/body" "$WORK/release.json"
}

cmd_api() {
  local method="" path="" paginate=0 filter="" data="" fields=""
  while [ $# -gt 0 ]; do
    case "$1" in
      -X|--method) method="$2"; shift ;;
      -f|--raw-field) fields="$fields
s:$2"; shift ;;
      -F|--field) fields="$fields
t:$2"; shift ;;
      -H|--header) shift ;;
      --paginate) paginate=1 ;;
      --jq|-q) filter="$2"; shift ;;
      -*) usage "api option $1" ;;
      *) path="$1" ;;
    esac
    shift
  done
  [ -n "$path" ] || usage "api without a path"
  [ -n "$fields" ] && [ -z "$method" ] && method=POST
  method="${method:-GET}"
  if [ -n "$fields" ]; then
    local body="{}" line key val
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      key="${line#?:}"; val="${key#*=}"; key="${key%%=*}"
      case "$line" in
        t:*) body="$(jq -c --arg k "$key" --arg v "$val" '.[$k] = (try ($v | fromjson) catch $v)' <<<"$body")" ;;
        *) body="$(jq -c --arg k "$key" --arg v "$val" '.[$k] = $v' <<<"$body")" ;;
      esac
    done <<<"$fields"
    data="$body"
  fi
  local url
  case "$path" in http*) url="$path" ;; /*) url="$API$path" ;; *) url="$API/$path" ;; esac
  local pages=0
  while :; do
    if [ -n "$data" ]; then call "$method" "$url" -H 'Content-Type: application/json' --data-binary "$data"; else call "$method" "$url"; fi
    fail_on_error
    if [ -n "$filter" ]; then jq -r -c "$filter" "$WORK/body"; else cat "$WORK/body"; echo; fi
    pages=$((pages + 1))
    [ "$paginate" = 1 ] || break
    url="$(tr -d '\r' < "$WORK/head" | grep -i '^link:' | tr ',' '\n' | sed -n 's/.*<\([^>]*\)>; *rel="next".*/\1/p' | head -n 1)"
    [ -n "$url" ] || break
    [ "$pages" -lt 1000 ] || die "more than 1000 pages"
  done
}

cmd_release() {
  local sub="${1:-}"; [ $# -gt 0 ] && shift
  local tag="" title="" notes="" latest="" pre=false target="" clobber=0 pattern="" dir="." files=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --repo|-R) REPO="$2"; shift ;;
      --title) title="$2"; shift ;;
      --notes) notes="$2"; shift ;;
      --latest=*) latest="${1#--latest=}" ;;
      --latest) latest=true ;;
      --prerelease) pre=true ;;
      --target) target="$2"; shift ;;
      --clobber) clobber=1 ;;
      --pattern) pattern="$2"; shift ;;
      --dir) dir="$2"; shift ;;
      -*) usage "release $sub option $1" ;;
      *) if [ -z "$tag" ]; then tag="$1"; else files="$files
$1"; fi ;;
    esac
    shift
  done
  [ -n "$tag" ] || usage "release $sub without a tag"
  case "$sub" in
    view)
      release_json "$tag"
      jq -r '"title:\t\(.name)\ntag:\t\(.tag_name)\nurl:\t\(.html_url)"' "$WORK/release.json" ;;
    create)
      need_repo
      local body
      body="$(jq -n -c --arg tag "$tag" --arg name "${title:-$tag}" --arg body "$notes" --arg target "$target" --argjson pre "$pre" --arg latest "$latest" \
        '{tag_name: $tag, name: $name, body: $body, prerelease: $pre}
         + (if $target != "" then {target_commitish: $target} else {} end)
         + (if $latest != "" then {make_latest: $latest} else {} end)')"
      call POST "$API/repos/$REPO/releases" -H 'Content-Type: application/json' --data-binary "$body"
      fail_on_error
      jq -r '.html_url' "$WORK/body" ;;
    upload)
      release_json "$tag"
      local upload_url id name f
      upload_url="$(jq -r '.upload_url' "$WORK/release.json" | sed 's/{.*//')"
      id="$(jq -r '.id' "$WORK/release.json")"
      [ -n "$files" ] || usage "release upload without a file"
      while IFS= read -r f; do
        [ -n "$f" ] || continue
        [ -f "$f" ] || die "open $f: no such file"
        name="$(basename "$f")"
        call GET "$API/repos/$REPO/releases/$id/assets?per_page=100"
        fail_on_error
        local old
        old="$(jq -r --arg n "$name" '.[] | select(.name == $n) | .id' "$WORK/body" | head -n 1)"
        if [ -n "$old" ]; then
          [ "$clobber" = 1 ] || die "asset under the same name already exists: $name"
          call DELETE "$API/repos/$REPO/releases/assets/$old"
          fail_on_error
        fi
        call POST "$upload_url?name=$(jq -rn --arg n "$name" '$n | @uri')" -H 'Content-Type: application/octet-stream' --data-binary "@$f"
        fail_on_error
      done <<<"$files" ;;
    download)
      release_json "$tag"
      [ -n "$pattern" ] || usage "release download without --pattern"
      mkdir -p "$dir"
      local n=0 line aid aname
      jq -r '.assets[] | "\(.id)\t\(.name)"' "$WORK/release.json" > "$WORK/assets.tsv"
      while IFS="$(printf '\t')" read -r aid aname; do
        [ -n "$aid" ] || continue
        # shellcheck disable=SC2053
        [[ "$aname" == $pattern ]] || continue
        [ -e "$dir/$aname" ] && [ "$clobber" != 1 ] && die "$dir/$aname already exists"
        call GET "$API/repos/$REPO/releases/assets/$aid" -L -H 'Accept: application/octet-stream'
        fail_on_error
        cp "$WORK/body" "$dir/$aname"
        n=$((n + 1))
      done < "$WORK/assets.tsv"
      [ "$n" -gt 0 ] || die "no assets match the file pattern" ;;
    *) usage "release $sub" ;;
  esac
}

case "${1:-}" in
  api) shift; cmd_api "$@" ;;
  release) shift; cmd_release "$@" ;;
  --version) echo "gh stand-in (bash, curl, jq)" ;;
  *) usage "${1:-}" ;;
esac
