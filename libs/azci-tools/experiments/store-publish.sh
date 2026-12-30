#!/usr/bin/env bash
# store-publish.sh moved to libs/azci-tools/store/. .github/workflows/tools-store.yml still starts it at this path, so this file passes the call on.
# It goes when the workflow names the new path.
exec bash libs/azci-tools/store/store-publish.sh "$@"
