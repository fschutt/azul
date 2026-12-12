#!/usr/bin/env bash
# wasmer-local-build.sh: a Wasmer v7.6.0 built from source on the runner with the patches of tools.json, our local measuring changes
# (wasmer-local-patches.py) and the symbols kept. Source this file, then call
#   wasmer_local_build <work dir> <patch names of wasmer-local-patches.py ...>
# It sets WX to the binary ("" when the build failed). Needs $REPO (root of the checkout) and $HERE (this folder).
wasmer_local_build() {
  local ws="$1"; shift
  WX=""
  git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$ws" 2>&1 | tail -n 2
  (
    cd "$ws" || exit 1
    git submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
    python3 -I - "$REPO" "$HERE/../tools.json" <<'PYX'
import json, subprocess, sys
repo, spec = sys.argv[1:3]
for t in json.load(open(spec))["tools"]:
    if t["name"] == "wasmer":
        for p in t["patches"]:
            r = subprocess.run(["git", "apply", repo + "/" + p["file"]], capture_output=True, text=True)
            print("%s %s %s" % ("applied" if r.returncode == 0 else "FAILED", p["file"].split("/")[-1], r.stderr.strip()[:200]))
PYX
    python3 -I "$HERE/wasmer-local-patches.py" "$ws" "$@" || exit 1
    local t0=$SECONDS
    CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer > "$ws/build.log" 2>&1
    echo "wasmer build: exit $? after $((SECONDS - t0)) s"
    grep -a -m8 -E '^(error|warning: unused)' -A6 "$ws/build.log" | cut -c1-220 | head -n 40
  )
  [ -x "$ws/target/release/wasmer" ] && WX="$ws/target/release/wasmer"
}
