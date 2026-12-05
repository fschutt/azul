#!/usr/bin/env bash
# Dependency review of the shipped libazul (linux): unused dependencies, features that are on, who turns them on.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_deps.sh' --codegen --artifacts $'size-out-deps/*.txt'
set -uo pipefail
OUT="${OUT:-size-out-deps}"
FEATURES="${FEATURES:-dist}"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev >/dev/null 2>&1 || true
cargo install cargo-machete --locked >/dev/null 2>&1 || cargo install cargo-machete >/dev/null 2>&1
echo "=== cargo machete, the library crates"
cargo machete --with-metadata css core layout dll webrender 2>&1 | tee "$OUT/machete_libs.txt" | tail -n 60
echo "=== cargo machete, the whole workspace"
cargo machete --with-metadata . 2>&1 > "$OUT/machete_all.txt"; tail -n 5 "$OUT/machete_all.txt"

TARGET=x86_64-unknown-linux-gnu
for c in tokio ash zip zopfli proj4rs tracing-subscriber regex regex-automata ureq image serde_json chrono time url idna rustix brotli flate2 miniz_oxide hyper reqwest rustls ring icu allsorts-azul printpdf turso_core tracing gilrs-azul libloading backtrace futures-util async-io zbus zvariant serde enumflags2 smallvec hashbrown indexmap tantivy lopdf mvt-reader geojson geo-types prost bincode; do
  echo "=== features of $c"
  cargo tree -p azul-dll --features "$FEATURES" --target "$TARGET" -e features -i "$c" --prefix none 2>&1 | head -n 40
done > "$OUT/feature_origins.txt"
wc -l "$OUT/feature_origins.txt"

echo "=== cargo udeps (RUSTC_BOOTSTRAP: the tool needs a nightly compiler)"
if cargo install cargo-udeps --locked >/dev/null 2>&1; then
  for p in azul-css azul-core azul-layout; do
    echo "--- $p"
    RUSTC_BOOTSTRAP=1 cargo udeps -p "$p" --lib 2>&1 | tail -n 25
  done | tee "$OUT/udeps_engine.txt"
  echo "--- azul-dll ($FEATURES)"
  RUSTC_BOOTSTRAP=1 cargo udeps -p azul-dll --lib --features "$FEATURES" 2>&1 | tail -n 40 | tee "$OUT/udeps_dll.txt"
else
  echo "cargo-udeps did not install"
fi
echo "=== END ==="
