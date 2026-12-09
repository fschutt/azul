#!/usr/bin/env bash
# Builds azlin-deliver and azdrive as static musl binaries for both server CPUs and writes the list
# of them (server-binaries.json) that the AzWorkspace app pins.
#
#   examples/azlin-deliver/build-server-binaries.sh <out-dir> [<base-url>]
#
# Needs: the rustup targets x86_64-unknown-linux-musl and aarch64-unknown-linux-musl, musl-tools, and
# for aarch64 the cross linker gcc-aarch64-linux-gnu (a Linux runner: apt-get install musl-tools
# gcc-aarch64-linux-gnu). Both programs are plain Rust without a C dependency.
#
# <out-dir> gets `<name>-<target>` for every program and CPU, and server-binaries.json. With a
# <base-url> every entry has the address `<base-url>/<name>-<target>`; without one `url` stays empty
# and `published` is false: nothing is published by this script. The sha256 is the file's own, so
# the list belongs to exactly these files.
set -euo pipefail
out="${1:?usage: build-server-binaries.sh <out-dir> [<base-url>]}"
base="${2:-}"
targets=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
programs=(azlin-deliver azdrive)
mkdir -p "$out"

# No debug information and no symbols: the file is what a server downloads.
export CARGO_PROFILE_RELEASE_DEBUG=false
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-aarch64-linux-gnu-gcc}"

for target in "${targets[@]}"; do
  cargo build --release --target "$target" -p azlin-deliver -p azdrive-cli
  for program in "${programs[@]}"; do
    cp "target/$target/release/$program" "$out/$program-$target"
  done
done

commit="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
python3 - "$out" "$base" "$commit" <<'PY'
import hashlib, json, os, sys, re

out, base, commit = sys.argv[1], sys.argv[2], sys.argv[3]
manifest = open("examples/azlin-deliver/Cargo.toml").read()
version = re.search(r'^version = "([^"]+)"', manifest, re.M).group(1)
entries = []
for target in ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"):
    for name in ("azlin-deliver", "azdrive"):
        path = os.path.join(out, f"{name}-{target}")
        data = open(path, "rb").read()
        entries.append({
            "name": name,
            "version": version,
            "target": target,
            "url": f"{base.rstrip('/')}/{name}-{target}" if base else "",
            "sha256": hashlib.sha256(data).hexdigest(),
            "size": len(data),
        })
doc = {"version": 1, "published": bool(base), "commit": commit, "binaries": entries}
with open(os.path.join(out, "server-binaries.json"), "w") as f:
    json.dump(doc, f, indent=2)
    f.write("\n")
print(json.dumps(doc, indent=2))
PY
