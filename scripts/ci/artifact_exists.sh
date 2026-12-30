#!/usr/bin/env bash
# artifact_exists.sh <artifact name>: does this run hold an artifact of that name? Writes `have=true` or `have=false` to $GITHUB_OUTPUT
# (and says it as a notice), exit 0 either way. The boot tests of demos.yml start the phone files a run built: a run whose phone jobs
# built none uploaded no artifact, and `download-artifact` of a missing name fails the job. The status table already says why no file
# was built; the boot test reads this and skips instead of failing a second time for the same cause.
# Needs GH_TOKEN (the job's github.token, `actions: read`) and GITHUB_REPOSITORY / GITHUB_RUN_ID of the run. When the list cannot be read
# (no token, an API error) it says `have=true`: the download then fails as it always did, a failure is never hidden.
set -u
export LC_ALL=C   # `[0-9]` below is the ten digits only; in en_US.UTF-8 bash takes the digits of other writings too
name="${1:?usage: artifact_exists.sh <artifact name>}"
out="${GITHUB_OUTPUT:-/dev/stdout}"
count="$(gh api "repos/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}/artifacts?name=${name}&per_page=1" --jq '.total_count' 2>/dev/null)"
case "$count" in
  0)
    echo "have=false" >> "$out"
    echo "::notice::no artifact ${name} in this run: the builds of this platform made no file, so there is nothing to start (the status table says why)"
    ;;
  ''|*[!0-9]*)
    echo "have=true" >> "$out"
    echo "::warning::could not read the artifact list of this run; going on to the download"
    ;;
  *)
    echo "have=true" >> "$out"
    ;;
esac
exit 0
