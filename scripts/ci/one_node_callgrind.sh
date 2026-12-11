#!/usr/bin/env bash
# Where do the instructions of ONE rebuild of a page of 2,702 nodes go (E78)? callgrind over the headless host's test of one changed
# node (dll/src/desktop/shell2/headless/tests/the_cost_of_one_changed_node_by_what_it_changed.rs), collecting only inside
# `regenerate_layout`: the rest of the test (building the page, settling it) runs uncounted.
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/one_node_callgrind.sh' --codegen --artifacts 'out/*.txt'
# One report per change (AZ_E78_CHANGE: text, class, row, bars): the functions by inclusive and by own instructions.
set +e
mkdir -p out
echo "=== runner: $(uname -a), cores $(nproc)"
[ "${GITHUB_ACTIONS:-}" = "true" ] && sudo apt-get install -y -qq valgrind libv4l-dev fonts-dejavu-core fonts-liberation > /dev/null 2>&1
command -v valgrind || { echo "NO valgrind"; exit 1; }
# the test binary, built (not run) with symbols (release, no debuginfo: function names are enough)
exe="$(cargo test --release -p azul-dll --lib --no-run --message-format=json 2>out/build.log \
    | python3 -c 'import sys,json
for line in sys.stdin:
    try: m=json.loads(line)
    except ValueError: continue
    if m.get("reason")=="compiler-artifact" and m.get("executable") and m["target"]["name"]=="azul": print(m["executable"])' | tail -1)"
echo "test binary: $exe"
[ -n "$exe" ] || { tail -30 out/build.log; exit 1; }
for change in text class row bars; do
    echo "=== change: $change"
    AZ_E78_CHANGE=$change valgrind --tool=callgrind --toggle-collect='*regenerate_layout*' --callgrind-out-file="out/callgrind-$change.out" \
        "$exe" one_changed_node_of_a_page_of_2702_nodes_for_a_profiler --include-ignored --exact --test-threads=1 > "out/callgrind-$change.run.txt" 2>&1
    echo "run exit $?"
    tail -3 "out/callgrind-$change.run.txt" | cut -c1-200
    callgrind_annotate --inclusive=yes "out/callgrind-$change.out" 2>/dev/null | head -60 | cut -c1-220 > "out/callgrind-$change.inclusive.txt"
    callgrind_annotate "out/callgrind-$change.out" 2>/dev/null | head -60 | cut -c1-220 > "out/callgrind-$change.self.txt"
    echo "--- inclusive"; head -34 "out/callgrind-$change.inclusive.txt"
    echo "--- own"; head -34 "out/callgrind-$change.self.txt"
done
echo "=== done"
