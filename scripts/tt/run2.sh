#!/usr/bin/env bash
# Measurement only (ci-wip/test-timing): the binding generator and the integration tests of azul-dll.
# Run it with: scripts/remote.sh run ci-wip/test-timing ubuntu-22.04 'bash scripts/tt/run2.sh' --artifacts $'tt-out/*'
set -u
mkdir -p tt-out
T0=$(date +%s)
mark() { echo "TT-MARK $(( $(date +%s) - T0 )) s: $*" | tee -a tt-out/marks.txt; }
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_PROFILE_DEV_DEBUG=line-tables-only
export CARGO_PROFILE_TEST_DEBUG=line-tables-only
keep_timing() { cp "$CARGO_TARGET_DIR/cargo-timings/cargo-timing.html" "tt-out/timing-$1.html" 2>/dev/null || echo "no timing file for $1"; }

# 1. the generator, as remote.yml runs it
mark "release azul-doc build start"
cargo build -r -p azul-doc --timings 2>&1 | tail -2; keep_timing doc-release
mark "release azul-doc built"
./target/release/azul-doc codegen all > tt-out/codegen-all.log 2>&1; tail -2 tt-out/codegen-all.log
mark "codegen all done"
find target/codegen -type f | wc -l | tee tt-out/codegen-files.txt
du -sh target/codegen | tee -a tt-out/codegen-files.txt
./target/release/azul-doc codegen --only rust --out "$PWD/target/codegen-rust" > tt-out/codegen-rust.log 2>&1; tail -1 tt-out/codegen-rust.log
mark "codegen --only rust done"
du -sh target/codegen-rust | tee -a tt-out/codegen-files.txt
ls target/codegen | head -30 > tt-out/codegen-ls.txt

# 2. integration tests of azul-dll as they are
mark "dll A build start"
cargo test -p azul-dll --no-run --timings 2>&1 | tee tt-out/dll-a-build.log | tail -2
mark "dll A build done"; keep_timing dll-a
grep -E "^\s+Executable unittests" tt-out/dll-a-build.log | head -2 > tt-out/dll-lib-exe.txt
mark "dll A integration run start"
cargo test -p azul-dll --test '*' --no-fail-fast 2>&1 | tee tt-out/dll-a-run.log | grep -E "^test result|FAILED|failed" | tail -3
mark "dll A integration run done"

# 3. the same tests with the plain files folded into one binary
python3 scripts/tt/fold.py dll 2>&1 | tee tt-out/dll-fold.log
mark "dll B build start"
cargo test -p azul-dll --no-run --timings 2>&1 | tee tt-out/dll-b-build.log | tail -2
mark "dll B build done"; keep_timing dll-b
mark "dll B integration run start"
cargo test -p azul-dll --test '*' --no-fail-fast 2>&1 | tee tt-out/dll-b-run.log | grep -E "^test result|FAILED|failed" | tail -3
mark "dll B integration run done"
git checkout -- dll && git clean -fdq dll

# 4. the lib tests of azul-dll, one line per test with its time
exe=$(sed -E 's/.*\((.*)\)$/\1/' tt-out/dll-lib-exe.txt | head -1)
echo "lib test binary: $exe"
mark "dll lib report-time start"
( cd dll && RUSTC_BOOTSTRAP=1 "../$exe" -Zunstable-options --report-time > ../tt-out/dll-lib-times.log 2>&1 ); tail -3 tt-out/dll-lib-times.log
mark "dll lib report-time done"

# 5. the generator on a cheap profile: build, run, compare the output with the release run
mark "tool azul-doc build start"
cargo build --profile tool -p azul-doc --timings 2>&1 | tail -2; keep_timing doc-tool
mark "tool azul-doc built"
timeout 600 ./target/tool/azul-doc codegen all --out "$PWD/target/codegen-tool" > tt-out/codegen-tool.log 2>&1; echo "exit $?"; tail -1 tt-out/codegen-tool.log
mark "tool codegen all done"
diff -rq target/codegen target/codegen-tool | head -5 | tee tt-out/codegen-diff.txt
echo "diff lines: $(diff -rq target/codegen target/codegen-tool | wc -l)" | tee -a tt-out/codegen-diff.txt
mark "all done"
