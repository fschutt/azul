#!/usr/bin/env bash
# ssh_phone_proof.sh: can a pure-Rust SSH client do what the Workspace needs on a phone?
#
#   scripts/ci/ssh_phone_proof.sh host   [backend]   build on this machine, run against an OpenSSH 10 server in a container
#   scripts/ci/ssh_phone_proof.sh android [backend]  cross-build for aarch64 and x86_64 Android (NDK of the runner), print the sizes
#   scripts/ci/ssh_phone_proof.sh ios    [backend]   cross-build for the iOS simulator (macOS runner), print the size
#
# backend: ring | awslc | none (default ring). The proof crate is scripts/ci/ssh_phone_proof; it offers only the key
# exchanges it is told to (a list from the command line), checks the host key by fingerprint before it signs in.
set -euo pipefail
mode="${1:-host}"; backend="${2:-ring}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
manifest="$here/ssh_phone_proof/Cargo.toml"
features=""
case "$backend" in ring) features="--features ring";; awslc) features="--features awslc";; none) features="";; esac

report() { echo "== $*"; }

case "$mode" in
host)
  work="$(mktemp -d)"
  report "backend=$backend"
  cargo build --release --manifest-path "$manifest" $features 2>&1 | tail -5
  bin="$here/ssh_phone_proof/target/release/ssh_phone_proof"
  ls -l "$bin" | awk '{print "SIZE_BYTES=" $5}'
  ssh-keygen -q -t ed25519 -N '' -f "$work/key"
  debian=debian:trixie-20261123@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2
  # OpenSSH 10 (Debian 13): the first server offers what it offers, the second only the classical exchange
  docker run -d --name proof-pq -p 127.0.0.1:2201:22 "$debian" sleep infinity >/dev/null
  docker run -d --name proof-classic -p 127.0.0.1:2202:22 "$debian" sleep infinity >/dev/null
  for name in proof-pq proof-classic; do
    docker exec "$name" sh -c 'apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server >/dev/null && mkdir -p /run/sshd /root/.ssh && ssh-keygen -A >/dev/null'
    docker cp "$work/key.pub" "$name:/root/.ssh/authorized_keys"
    docker exec "$name" sh -c 'chown -R root:root /root/.ssh && chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys' 
  done
  docker exec proof-classic sh -c "echo 'KexAlgorithms curve25519-sha256' >> /etc/ssh/sshd_config"
  docker exec proof-pq /usr/sbin/sshd -V 2>&1 | head -1 || true
  docker exec -d proof-pq /usr/sbin/sshd -D -e
  docker exec -d proof-classic /usr/sbin/sshd -D -e
  sleep 3
  fp="$(docker exec proof-pq ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')"
  fp2="$(docker exec proof-classic ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')"
  report "server kex list (pq): $(docker exec proof-pq sh -c "ssh -Q kex | tr '\n' ' '")"
  run() { # name expected_exit port fingerprint kex
    set +e
    "$bin" --host 127.0.0.1 --port "$3" --user root --key "$work/key" --fingerprint "$4" --kex "$5" >"$work/out.txt" 2>"$work/err.txt"
    code=$?
    set -e
    echo "CASE $1: exit=$code expected=$2 out=$(head -c 120 "$work/out.txt" | tr '\n' '|') err=$(head -c 160 "$work/err.txt" | tr '\n' '|')"
    [ "$code" = "$2" ] || echo "CASE $1 FAILED"
  }
  run mlkem          0  2201 "$fp"  mlkem768x25519-sha256
  run sntrup         0  2201 "$fp"  sntrup761x25519-sha512
  run sntrup-openssh 0  2201 "$fp"  sntrup761x25519-sha512@openssh.com
  run both-in-order  0  2201 "$fp"  mlkem768x25519-sha256,sntrup761x25519-sha512
  run wrong-host-key 10 2201 "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" mlkem768x25519-sha256
  run classic-server-refused 11 2202 "$fp2" mlkem768x25519-sha256,sntrup761x25519-sha512
  run classic-server-allowed-by-rule 0 2202 "$fp2" curve25519-sha256
  report "licences and size of the dependency tree"
  cargo tree --manifest-path "$manifest" $features -e normal --prefix none 2>/dev/null | sort -u | wc -l | awk '{print "CRATES=" $1}'
  cargo tree --manifest-path "$manifest" $features -e normal --prefix none 2>/dev/null | sort -u | grep -E "russh|ssh-key|ssh-encoding|ring|aws-lc|ml-kem|sntrup|ed25519|curve25519|rc\." | head -40
  ;;
android)
  export ANDROID_HOME="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
  sdkm="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
  yes | "$sdkm" --licenses >/dev/null 2>&1 || true
  . "$here/sdk_install.sh"
  az_sdk_install "$sdkm" "ndk;27.0.12077973" || { echo "SDK INSTALL FAILED"; exit 3; }
  export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
  ndkbin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
  for target in aarch64-linux-android x86_64-linux-android; do
    az_rustup_target_add "$target" || exit 3
    lower="${target//-/_}"; upper="$(echo "$lower" | tr '[:lower:]' '[:upper:]')"
    export "CC_${lower}=$ndkbin/${target}24-clang" "CXX_${lower}=$ndkbin/${target}24-clang++" "AR_${lower}=$ndkbin/llvm-ar"
    export "CARGO_TARGET_${upper}_LINKER=$ndkbin/${target}24-clang" "CARGO_TARGET_${upper}_AR=$ndkbin/llvm-ar"
    report "backend=$backend target=$target"
    cargo build --release --manifest-path "$manifest" $features --target "$target" 2>&1 | tail -4
    ls -l "$here/ssh_phone_proof/target/$target/release/ssh_phone_proof" | awk '{print "SIZE_BYTES=" $5}'
  done
  ;;
ios)
  target="aarch64-apple-ios-sim"
  . "$here/sdk_install.sh"
  az_rustup_target_add "$target" || exit 3
  report "backend=$backend target=$target"
  cargo build --release --manifest-path "$manifest" $features --target "$target" 2>&1 | tail -4
  ls -l "$here/ssh_phone_proof/target/$target/release/ssh_phone_proof" | awk '{print "SIZE_BYTES=" $5}'
  ;;
*) echo "unknown mode $mode" >&2; exit 2;;
esac
