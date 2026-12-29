#!/usr/bin/env bash
# Pick a registry that serves the manylinux image cibuildwheel builds wheels in,
# and export it as CIBW_MANYLINUX_X86_64_IMAGE for the following steps.
#
# cibuildwheel creates its container with `docker create --pull=always`, so it
# asks the image's registry for the manifest on every build, even when the image
# is already on disk. A quay.io outage (HTTP 502 on that request, 2026-09-15)
# therefore failed the whole release. This tries quay.io a few times, then a copy
# of the same image on ghcr.io, and refreshes that copy whenever quay.io is up so
# it exists the next time quay.io is not.
#
# A tag can be given to another image later, and the wheel that users install is
# built inside of it. So each tag stands below with the sum of its image, and an
# image with another sum is refused, also when it comes from our own copy.
#
# Usage:  pick_manylinux_image.sh <manylinux tag>
# Env:    GITHUB_ENV, GITHUB_REPOSITORY_OWNER, GITHUB_ACTOR (set by Actions)
#         GH_TOKEN  a token with packages:read to read the mirror; with
#                   packages:write it is refreshed too
set -uo pipefail

tag="${1:?usage: pick_manylinux_image.sh <manylinux tag>}"
name=manylinux2014_x86_64
# manifest: the sum by which a registry gives the image out. image: the sum of its
# settings and layers, which stays the same when Docker packs the layers anew for a push.
case "$tag" in
    2024.10.07-1)
        manifest=sha256:41269ff9c2edb74de6fe65eb8c9db2b5e03370ce7f3da313aa7e3134c9371892
        image=sha256:45b7a5c831fc4837f656f06282e0b5644688a95f83f051aaa7899958ea2c7a93 ;;
    *)
        echo "::error::no sum is known for $name:$tag. Read it with \`docker buildx imagetools inspect quay.io/pypa/$name:$tag\` and write it into $0"
        exit 1 ;;
esac
primary="quay.io/pypa/$name@$manifest"
owner=$(printf '%s' "${GITHUB_REPOSITORY_OWNER:?}" | tr '[:upper:]' '[:lower:]')
mirror="ghcr.io/$owner/$name:$tag"

use() {
    echo "CIBW_MANYLINUX_X86_64_IMAGE=$1" >> "${GITHUB_ENV:?}"
    echo "manylinux image: $1"
}

logged_in=0
if [ -n "${GH_TOKEN:-}" ] &&
    printf '%s' "$GH_TOKEN" | docker login ghcr.io -u "${GITHUB_ACTOR:?}" --password-stdin >/dev/null 2>&1; then
    logged_in=1
else
    echo "::warning::not logged in to ghcr.io; the manylinux mirror can be neither used nor refreshed"
fi

for attempt in 1 2 3; do
    if docker pull --quiet "$primary"; then
        use "$primary"
        if [ "$logged_in" = 1 ] && ! docker manifest inspect "$mirror" >/dev/null 2>&1; then
            if docker tag "$primary" "$mirror" && docker push --quiet "$mirror"; then
                echo "mirrored $primary to $mirror"
            else
                echo "::warning::could not refresh the manylinux mirror $mirror"
            fi
        fi
        exit 0
    fi
    echo "pulling $primary failed (attempt $attempt of 3)"
    sleep $((attempt * 15))
done

if [ "$logged_in" = 1 ] && docker pull --quiet "$mirror"; then
    # Docker names an image by the sum of its settings, and in the newer store by that of its manifest
    id="$(docker image inspect --format '{{.Id}}' "$mirror")"
    if [ "$id" != "$image" ] && [ "$id" != "$manifest" ]; then
        echo "::error::the mirror $mirror holds another image: $id"
        exit 1
    fi
    # by its sum, because cibuildwheel asks the registry once more
    pinned="$(docker image inspect --format '{{index .RepoDigests 0}}' "$mirror")"
    case "$pinned" in
        "${mirror%:*}"@sha256:*) ;;
        *) echo "::error::Docker names no sum for $mirror: $pinned"; exit 1 ;;
    esac
    echo "::warning::quay.io is unreachable; building the wheel in the mirror $pinned"
    use "$pinned"
    exit 0
fi

echo "::error::neither quay.io nor the ghcr.io mirror serve $name:$tag"
exit 1
