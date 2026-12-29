#!/usr/bin/env bash
# pick_manylinux_image.sh with a `docker` of this test in front of the real one: which image does the wheel get?
#   bash scripts/ci/pick_manylinux_image_test.sh
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -r -- "${work:?}"' EXIT
mkdir "$work/bin"
cat > "$work/bin/docker" <<'D'
#!/usr/bin/env bash
# QUAY, COPY: does the registry answer? ID: the image that our copy holds
case "$*" in
    "login "*) cat > /dev/null ;;
    "pull --quiet quay.io/"*) [ "$QUAY" = up ] ;;
    "pull --quiet ghcr.io/"*) [ "$COPY" = up ] ;;
    "manifest inspect "*) exit 0 ;;
    *".Id"*) echo "$ID" ;;
    *".RepoDigests"*) echo "ghcr.io/someone/manylinux2014_x86_64@sha256:0c" ;;
    *) echo "docker $*: not known to this test" >&2; exit 9 ;;
esac
D
printf '#!/bin/sh\n' > "$work/bin/sleep"
chmod +x "$work/bin/docker" "$work/bin/sleep"

# the state of the two registries, the image of the copy, the tag, the exit code, and what the build gets
check() {
    local what="$1" quay="$2" copy="$3" id="$4" tag="$5" code="$6" expected="$7" got=0 env
    env="$work/env"; : > "$env"
    PATH="$work/bin:$PATH" QUAY="$quay" COPY="$copy" ID="$id" GITHUB_ENV="$env" GITHUB_REPOSITORY_OWNER=Someone GITHUB_ACTOR=a GH_TOKEN=t \
        bash "$here/pick_manylinux_image.sh" "$tag" > "$work/out" 2>&1 || got=$?
    if [ "$got" != "$code" ] || [ "$(cat "$env")" != "$expected" ]; then
        echo "WRONG: $what: exit $got, $(cat "$env")"; cat "$work/out"; exit 1
    fi
    echo "ok: $what"
}
image=sha256:45b7a5c831fc4837f656f06282e0b5644688a95f83f051aaa7899958ea2c7a93
manifest=sha256:41269ff9c2edb74de6fe65eb8c9db2b5e03370ce7f3da313aa7e3134c9371892
copy="CIBW_MANYLINUX_X86_64_IMAGE=ghcr.io/someone/manylinux2014_x86_64@sha256:0c"
check "quay.io answers: its image by the sum" up down - 2024.10.07-1 0 "CIBW_MANYLINUX_X86_64_IMAGE=quay.io/pypa/manylinux2014_x86_64@$manifest"
check "quay.io is down: our copy, which holds the same image" down up "$image" 2024.10.07-1 0 "$copy"
check "the same in the newer store of Docker" down up "$manifest" 2024.10.07-1 0 "$copy"
check "our copy holds another image: refused" down up sha256:bad 2024.10.07-1 1 ""
check "both are down" down down - 2024.10.07-1 1 ""
check "a tag without a known sum: refused" up up "$image" latest 1 ""
echo "pick_manylinux_image_test: all passed"
