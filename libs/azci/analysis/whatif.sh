#!/usr/bin/env bash
# What-if numbers from the cost model of real runs, on a runner. For each run in analysis/replay/<id>/:
#   github   the account variant (limits and other jobs of the account), and with a queue
#   own N    the Linux jobs on N machines of your own (8 cores, 1 Gbit/s, speed 1.0), macOS and Windows on GitHub
# each with the levers: a = one checkout, toolchain and fetch per node (--model share-setup),
# c = inputs sent while a job waits (--model prefetch), b = the savings of the compile cache
# (--savings analysis/overlap/<id>/savings-strict.toml, made by overlap.py: identical units only, the
# producer's step ended before the consumer's started; a line "+cache" is left out for a run without one).
#   bash libs/azci/analysis/whatif.sh [run id ...]
# One WHATIF line for each network and lever set.
set -u
B=target/e2e-dll/azci
M=libs/azci/testdata/tools.json.sample
R=libs/azci/analysis/replay
T=target/whatif
mkdir -p "$T"
if [ $# -gt 0 ]; then ids="$*"; else ids="48315972528 47498680679"; fi
for id in $ids; do
  sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
  dir=target/replay/$id
  mkdir -p "$dir"
  if ! { [ -f "$dir/.github/workflows/rust.yml" ] || { git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; }; }; then
    echo "WHATIF $id none the commit $sha could not be fetched"
    continue
  fi
  nets="github:$R/$id/account.toml github-queued:$R/$id/queued.toml"
  for n in 1 2 4 8; do
    python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/$id-own$n.toml"
    nets="$nets own$n:$T/$id-own$n.toml"
  done
  for net in $nets; do
    name=${net%%:*}; file=${net#*:}
    for model in none share-setup prefetch share-setup,prefetch; do
      flags=""
      [ "$model" != none ] && flags="--model $model"
      line=$($B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" \
        --network "fake:$file" --assume-runnable --summary $flags 2>&1 | tail -1)
      echo "WHATIF $id $name $model $line"
      sav="libs/azci/analysis/overlap/$id/savings-strict.toml"
      if [ -f "$sav" ]; then
        line=$($B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" \
          --network "fake:$file" --assume-runnable --summary $flags --savings "$sav" 2>&1 | tail -1)
        echo "WHATIF $id $name $model+cache $line"
      fi
    done
  done
done
