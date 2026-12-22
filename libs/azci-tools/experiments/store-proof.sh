#!/usr/bin/env bash
# store-proof.sh: the proof of the store commits, on a runner, on the exact commit that is checked out.
#   scripts/remote.sh run <commit> ubuntu-24.04 'WORKER_SHA=<commit of ci-wip/tools-worker> bash libs/azci-tools/experiments/store-proof.sh'
# It prints the sha it checked out, runs check.py, the selftest of the regress suite, `bash -n` of every shell script of libs/azci-tools, upload-test.py (upload.py against a local SQLite
# store: migrate of a store from before, upload, recompress, dry run), ingest-publisher-test.py (a package of a third party through ingest.sh with a fake engine), ingest-go-test.py (a program written in Go through ingest.sh with a fake Go), ingest-download-test.py (a failed download is tried again), store-publish-test.py (the checks of store-publish.sh without a network), store-status-test.py (the words of the status of a dry run), and then the Node test of the Worker of WORKER_SHA (fetched into a second
# worktree) against a fake Turso over the store that upload-test.py made. Nothing is uploaded; no Turso, no Cloudflare.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 1
fail=0
echo "checked out: $(git rev-parse HEAD)"
python3 --version; node --version; zstd --version | head -n 1
echo "=================== check.py"
python3 libs/azci-tools/check.py || fail=1
echo "=================== regress selftest (verdict words, --config order of the cargo helper, the FAILS-ON-BOTH relabel, every case loads)"
python3 -I libs/azci-tools/regress/selftest.py "${RUNNER_TEMP:-$PWD/.store-proof}/store-proof/selftest" || fail=1
echo "=================== bash -n"
for f in $(git ls-files 'libs/azci-tools/*.sh'); do bash -n "$f" || { echo "bash -n FAILED: $f"; fail=1; }; done
echo "bash -n: $(git ls-files 'libs/azci-tools/*.sh' | wc -l) scripts"
D="${RUNNER_TEMP:-$PWD/.store-proof}/store-proof"
mkdir -p "$D"
echo "=================== upload-test.py"
python3 libs/azci-tools/upload-test.py "$D" || fail=1
echo "=================== ingest-times-test.py (every file and folder of a package gets the time that npm gives)"
python3 -I libs/azci-tools/ingest-times-test.py "$D/ingest-times-test" || fail=1
echo "=================== ingest-commit-test.py (the commit in the provenance of our own tools is the one of the checkout)"
python3 -I libs/azci-tools/ingest-commit-test.py || fail=1
echo "=================== ingest-publisher-test.py (a package of a third party: the publisher block in the provenance, the smoke test without network, upload.py takes or refuses it)"
python3 -I libs/azci-tools/ingest-publisher-test.py "$D/ingest-publisher-test" || fail=1
echo "=================== ingest-go-test.py (a program written in Go: the pinned Go, its patched standard library, the fixed environment, the provenance)"
python3 -I libs/azci-tools/ingest-go-test.py "$D/ingest-go-test" || fail=1
echo "=================== ingest-download-test.py (a failed download is tried again and says why, other bytes than the pinned ones are not tried again)"
python3 -I libs/azci-tools/ingest-download-test.py "$D/ingest-download-test" || fail=1
echo "=================== store-publish-test.py (run ids are digits, a run must be a success, the exact go, the secrets only in the step write)"
python3 -I libs/azci-tools/experiments/store-publish-test.py "$D/store-publish-test" || fail=1
echo "=================== engine-glibc.py --selftest (the newest glibc of an ELF file, read from its version table)"
python3 -I libs/azci-tools/experiments/engine-glibc.py --selftest || fail=1
echo "=================== store-status-test.py (a dry run against the record of the store: new, replaced, unchanged, failed, kept)"
python3 -I libs/azci-tools/experiments/store-status-test.py "$D/store-status-test" || fail=1
if [ -n "${WORKER_SHA:-}" ]; then
  echo "=================== the Worker"
  # a shallow fetch only on a runner: in a clone with history it would make the repository shallow
  git fetch -q ${GITHUB_ACTIONS:+--depth 1} origin "$WORKER_SHA" && git worktree add -q --detach "$D/worker-tree" FETCH_HEAD || fail=1
  echo "worker checked out: $(git -C "$D/worker-tree" rev-parse HEAD)"
  W="$D/worker-tree/libs/azci-tools/worker"
  python3 "$W/fake-turso.py" "$D/store.sqlite" > "$D/url.txt" 2> "$D/fake.err" &
  pid=$!
  for _ in $(seq 1 40); do [ -s "$D/url.txt" ] && break; sleep 0.5; done
  (cd "$W" && TOOL_STORE_URL="$(head -n 1 "$D/url.txt")" TOOL_STORE_TOKEN=x node test.mjs) || fail=1
  kill "$pid" 2>/dev/null
  git -C "$D/worker-tree" ls-files libs/azci-tools/worker .github/workflows/tools-worker.yml
fi
echo "RESULT | store proof | $([ $fail -eq 0 ] && echo pass || echo FAIL) | commit $(git rev-parse --short=10 HEAD)${WORKER_SHA:+ | worker $WORKER_SHA}"
