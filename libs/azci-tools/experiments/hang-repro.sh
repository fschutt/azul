#!/usr/bin/env bash
# hang-repro.sh: two test binaries of azul-srcgate never finish under wasmer
# (memory_keyring_gate, speech_engine_gate). Both walk the whole repository. This finds the
# test, then the call. For a Linux x86_64 runner:
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/hang-repro.sh'
set -uo pipefail
REPO="$PWD"
T="$REPO/azci-out/hang"
mkdir -p "$T/wasmer" "$T/tmp" "$T/probe/src"
export GITHUB_TOKEN="${GH_TOKEN:-}"
curl -fsSL --retry 5 --retry-all-errors -o "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
cargo install cargo-wasix --version 0.1.34 --locked >/dev/null 2>&1
cargo wasix download-toolchain "v2026-09-18.1+rust-1.97" >/dev/null 2>&1
unset GITHUB_TOKEN GH_TOKEN
sudo mkdir -p /work && sudo chown "$(id -u)" /work

cat >"$T/probe/Cargo.toml" <<'EOF'
[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[dependencies]
[workspace]
EOF
cat >"$T/probe/src/main.rs" <<'EOF'
// probe <dir>: walk it as the gates do. Each call is printed BEFORE it is made, so the last
// line of a run that hangs names the call that never returned.
use std::{fs, path::Path, time::Instant};

fn walk(dir: &Path, depth: usize, t: Instant, n: &mut u64) {
    let ms = |t: Instant| t.elapsed().as_millis();
    println!("{} read_dir {}", ms(t), dir.display());
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return println!("  error: {e}"),
    };
    for entry in entries.flatten() {
        *n += 1;
        if *n > 200_000 {
            println!("{} more than 200000 entries: the walk does not end, at {}", ms(t), entry.path().display());
            std::process::exit(3);
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        println!("{} stat {}", ms(t), path.display());
        if path.is_dir() {
            if depth > 0 && ![".git", "target", "third_party", "node_modules"].contains(&name.as_str()) {
                walk(&path, depth - 1, t, n);
            }
        } else if fs::metadata(&path).map_or(false, |m| m.len() < 16 << 20) {
            println!("{} read {}", ms(t), path.display());
            let _ = fs::read_to_string(&path);
        }
    }
}

fn main() {
    let root = std::env::args().nth(1).expect("probe <dir>");
    let (t, mut n) = (Instant::now(), 0);
    walk(Path::new(&root), 64, t, &mut n);
    println!("DONE {n} entries in {} ms", t.elapsed().as_millis());
}
EOF
(cd "$T/probe" && cargo build --release -q && cargo wasix build --release >/dev/null 2>&1)
NATIVE="$T/probe/target/release/probe"
WASM="$(find "$T/probe/target" -name 'probe.wasm' | grep wasm32 | head -n 1)"
echo "probe: $NATIVE / $WASM"

# probe_in <label> <host dir> <seconds>
probe_in() {
  timeout "$3" wasmer run "$WASM" --volume "$2:/data" -- /data >"$T/$1.log" 2>&1
  local code=$?
  echo "== $1: wasmer exit $code (124 = hung), $(wc -l <"$T/$1.log") lines"
  tail -n 6 "$T/$1.log" | cut -c1-250
}

echo "=================== the two test binaries, one test at a time"
crate=/work/libs/srcgate
mkdir -p /work/libs && cp -r libs/srcgate /work/libs/
printf '\n[workspace]\n\n[profile.release]\nstrip = true\ndebug-assertions = true\noverflow-checks = true\n' >>"$crate/Cargo.toml"
(cd "$crate" && cargo wasix test --release --no-run --test memory_keyring_gate --test speech_engine_gate >/dev/null 2>&1)
for gate in memory_keyring_gate speech_engine_gate; do
  module="$(find "$crate/target" -name "$gate*.wasm" ! -name '*.rustc.wasm' ! -name '*.wasi.wasm' | head -n 1)"
  for name in $(wasmer run "$module" -- --list 2>/dev/null | sed -n 's/: test$//p'); do
    start=$SECONDS
    timeout 60 wasmer run "$module" --volume "$REPO:/work" --volume "$T/tmp:/tmp" -- --exact "$name" --test-threads=1 >"$T/one.log" 2>&1
    echo "$gate $name: exit $? after $((SECONDS - start))s"
  done
done

echo "=================== the walk over the repository"
start=$SECONDS
"$NATIVE" "$REPO" >"$T/native.log" 2>&1
echo "native: exit $? after $((SECONDS - start))s, $(tail -n 1 "$T/native.log")"
probe_in repository "$REPO" 150

echo "=================== small cases"
S="$T/cases"
mkdir -p "$S/plain/sub" "$S/many" "$S/self-link" "$S/up-link/sub" "$S/two-links" "$S/dangling" "$S/outside" "$S/outside-rel"
echo hi >"$S/plain/sub/file"
for i in $(seq 1 3000); do : >"$S/many/file-with-a-longer-name-$i"; done
ln -s . "$S/self-link/self"
ln -s .. "$S/up-link/sub/up"
ln -s b "$S/two-links/a" && ln -s a "$S/two-links/b"
ln -s nowhere "$S/dangling/link"
ln -s /usr/share/doc "$S/outside/link"
ln -s ../../../.. "$S/outside-rel/link"
for c in plain many self-link up-link two-links dangling outside outside-rel; do
  probe_in "$c" "$S/$c" 40
done
