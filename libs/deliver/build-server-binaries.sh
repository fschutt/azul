#!/usr/bin/env bash
# Builds azdrive (the one program of the mail server: `azdrive deliver` and `azdrive sync`) and azproxy (the page proxy, without its ssh part)
# as static musl binaries for both server CPUs and writes the list
# of them (server-binaries.json) that the AzWorkspace app pins.
#
#   libs/deliver/build-server-binaries.sh <out-dir> [<base-url>]
#
# Needs: the rustup targets x86_64-unknown-linux-musl and aarch64-unknown-linux-musl, musl-tools, and
# for aarch64 the cross linker gcc-aarch64-linux-gnu (a Linux runner: apt-get install musl-tools
# gcc-aarch64-linux-gnu). Both programs are plain Rust without a C dependency.
#
# <out-dir> gets `azdrive-<target>` for every CPU, and server-binaries.json. With a
# <base-url> every entry has the address `<base-url>/<name>-<target>` and `published` is true.
# Without one `url` stays empty, `published` is false, and every entry has `local_path`, the
# name of its file in <out-dir> (the local path mode of CONTRACT.md section 9: the app reads the file
# next to the list and copies it to the server with scp, so the folder can be moved). Nothing is published by this script. The sha256 is the file's own, so the list
# belongs to exactly these files.
set -euo pipefail
out="${1:?usage: build-server-binaries.sh <out-dir> [<base-url>]}"
base="${2:-}"
targets=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
programs=(azdrive azproxy)
mkdir -p "$out"

# No debug information and no symbols: the file is what a server downloads.
export CARGO_PROFILE_RELEASE_DEBUG=false
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-aarch64-linux-gnu-gcc}"

for target in "${targets[@]}"; do
  cargo build --release --target "$target" -p azlin-drive-cli
  # the proxy of a server has no ssh part (the owner's computer has: `azproxy install --ssh`)
  cargo build --release --target "$target" -p azlin-azproxy --no-default-features
  for program in "${programs[@]}"; do
    cp "target/$target/release/$program" "$out/$program-$target"
  done
done

# The size of the program, so that a jump (a new database tool, a new crate) shows in the log of every build.
echo "binary sizes (stripped, static):"
for target in "${targets[@]}"; do
  for program in "${programs[@]}"; do
    bytes="$(wc -c < "$out/$program-$target" | tr -d ' ')"
    echo "  $program-$target: $bytes bytes ($((bytes / 1024)) KiB)"
  done
done

commit="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
python3 - "$out" "$base" "$commit" <<'PY'
import hashlib, json, os, sys, re

out, base, commit = sys.argv[1], sys.argv[2], sys.argv[3]
def crate_version(path):
    return re.search(r'^version = "([^"]+)"', open(path).read(), re.M).group(1)
versions = {"azdrive": crate_version("apps/drive-cli/Cargo.toml"), "azproxy": crate_version("libs/azproxy/Cargo.toml")}
entries = []
for target in ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"):
    for name in ("azdrive", "azproxy"):
        path = os.path.join(out, f"{name}-{target}")
        data = open(path, "rb").read()
        entry = {
            "name": name,
            "version": versions[name],
            "target": target,
            "url": f"{base.rstrip('/')}/{name}-{target}" if base else "",
            "sha256": hashlib.sha256(data).hexdigest(),
            "size": len(data),
        }
        if not base:
            entry["local_path"] = os.path.basename(path)
        entries.append(entry)
doc = {"version": 1, "published": bool(base), "commit": commit, "binaries": entries}
with open(os.path.join(out, "server-binaries.json"), "w") as f:
    json.dump(doc, f, indent=2)
    f.write("\n")
print(json.dumps(doc, indent=2))
PY
