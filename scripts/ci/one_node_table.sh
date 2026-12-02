#!/usr/bin/env bash
# What a rebuild that changed ONE node costs, by what it changed (E78): the host table, and the soft keyboard's composing step (E77).
# The tests are the headless host's (dll/src/desktop/shell2/headless/tests/): the always-run ones pin the exit each kind of change takes,
# the ignored one prints the table at the size of AzWidgets (a page of 900 rows, 2,702 nodes) in a RELEASE build.
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/one_node_table.sh' --codegen --artifacts 'out/*.txt'
# The last lines are `TABLE_EXIT=<n>`; the table lines start with `[E78 table]`.
set +e
mkdir -p out
echo "=== runner: $(uname -a), cores $(nproc)"
[ "${GITHUB_ACTIONS:-}" = "true" ] && sudo apt-get install -y -qq libv4l-dev fonts-dejavu-core fonts-liberation > /dev/null 2>&1
cargo test --release -p azul-dll --lib -- a_pass_names_the_exit every_kind_of_change a_composing_step regeneration_invariants the_table_of_what_one_changed_node_costs --include-ignored --nocapture --test-threads=1 > out/one-node-table.txt 2>&1
echo "TABLE_EXIT=$?"
grep -aE "^test |test result|E78 table|panicked|assertion|left:|right:|error(\[E[0-9]+\])?:|^ +--> " out/one-node-table.txt | cut -c1-1200 | head -160
