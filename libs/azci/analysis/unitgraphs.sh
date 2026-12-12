#!/usr/bin/env bash
# The unit graphs of every cargo command of rust.yml at the commit of a measured run, on a runner:
#   bash libs/azci/analysis/unitgraphs.sh <sha of the measured run>
# AzCI is built from this checkout; the cargo commands are read from the workflows of <sha> and asked for their
# unit graph in a checkout of <sha> (with its generated bindings, so that azul-dll has the weight of its sources).
# Nothing is compiled but AzCI and azul-doc. Files: target/unitgraphs/{cargo-uses.json,unit-graphs.json.gz,log}.
set -u
SHA=$1
HERE=$PWD
B=$HERE/target/e2e-dll/azci
OUT=$HERE/target/unitgraphs
mkdir -p "$OUT"
cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | grep -E "^error" -A8 | head -40
echo STEP built
cp libs/azci/analysis/unit_graphs.py "$OUT/unit_graphs.py"
git fetch -q --depth=1 origin "$SHA" && git worktree add -q --detach "$HERE/../measured" "$SHA" || { echo "no checkout of $SHA"; exit 1; }
cd "$HERE/../measured" || exit 1
echo STEP checkout
"$B" inventory .github/workflows/rust.yml --called --cargo > "$OUT/cargo-uses.json" 2> "$OUT/inventory.err"
python3 -I -c "import json,sys; d=json.load(open(sys.argv[1])); print(len(d), 'distinct cargo commands,', sum(len(u['jobs']) for u in d), 'job executions')" "$OUT/cargo-uses.json"
echo STEP inventory
(time cargo run -q -r -p azul-doc codegen all) 2>&1 | tail -5
echo STEP codegen
start=$(date +%s)
python3 -I "$OUT/unit_graphs.py" "$OUT/cargo-uses.json" "$OUT/unit-graphs.json.gz" "$PWD" 2>&1 | tail -250 | tee "$OUT/log"
echo "unit graphs in $(( $(date +%s) - start )) s"
ls -l "$OUT"
cd "$HERE" || exit 1
echo STEP graphs
