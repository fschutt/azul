#!/usr/bin/env bash
# gh-wasm.sh: does the GitHub CLI build for wasm, run, and reach the network?
# Stock Go (GOOS=wasip1) and the WASIX fork of Go (wasix-org/go: wasip1 plus WASIX sockets).
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/gh-wasm.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN # the run's own token must not reach gh: the call below uses a dummy
T="$PWD/azci-out/gh"
mkdir -p "$T/wasmer" "$T/wasmtime" "$T/net" "$T/fork" "$T/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer"
WASMER="$T/wasmer/bin/wasmer"
get "$T/wasmtime.tar.xz" https://github.com/bytecodealliance/wasmtime/releases/download/v48.0.11/wasmtime-v48.0.11-x86_64-linux.tar.xz
tar -xJf "$T/wasmtime.tar.xz" -C "$T/wasmtime" --strip-components=1

cat >"$T/net/main.go" <<'EOF'
package main

import (
	"fmt"
	"io"
	"net/http"
	"os"
)

func main() {
	r, err := http.Get("https://api.github.com/zen")
	if err != nil {
		fmt.Println("request failed:", err)
		os.Exit(1)
	}
	body, _ := io.ReadAll(r.Body)
	fmt.Println("HTTP", r.StatusCode, string(body))
}
EOF
printf 'module probe\n\ngo 1.24\n' >"$T/net/go.mod"

# The wasm guest needs CA certificates to check TLS.
# Go reads /etc/resolv.conf for its resolver: the guest has none, so it asks [::1]:53
mkdir -p "$T/etc" && printf 'nameserver 1.1.1.1\nnameserver 8.8.8.8\n' >"$T/etc/resolv.conf"
guest=(--net --volume /etc/ssl/certs:/etc/ssl/certs --volume "$T/etc/resolv.conf:/etc/resolv.conf" --volume "$T/home:/home" --env HOME=/home --env SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt)
runit() { # runit <label> <command...>
  local label="$1" out code
  shift
  out="$(timeout 180 "$@" 2>&1)"
  code=$?
  echo "RESULT | $label | exit $code | $(head -n 4 <<<"$out" | tr '\n' ' ' | cut -c1-330)"
}

echo "=================== stock Go"
go version
(cd "$T/net" && GOOS=wasip1 GOARCH=wasm go build -o "$T/net-stock.wasm" .) &&
  {
    runit "stock Go https GET, wasmer --net" "$WASMER" run "$T/net-stock.wasm" "${guest[@]}"
    runit "stock Go https GET, wasmtime" "$T/wasmtime/wasmtime" run -S inherit-network=y -S allow-ip-name-lookup=y --dir /etc/ssl/certs "$T/net-stock.wasm"
  }
git clone -q --depth 1 --branch v2.106.1 https://github.com/cli/cli "$T/cli-new"
if (cd "$T/cli-new" && GOTOOLCHAIN=auto GOOS=wasip1 GOARCH=wasm go build -o "$T/gh-stock.wasm" ./cmd/gh) >"$T/stock-build.log" 2>&1; then
  echo "RESULT | stock Go builds gh v2.106.1 | ok"
  runit "gh (stock) --version" "$WASMER" run "$T/gh-stock.wasm" "${guest[@]}" -- --version
  runit "gh (stock) api /zen" "$WASMER" run "$T/gh-stock.wasm" "${guest[@]}" --env GH_TOKEN=dummy -- api /zen
else
  echo "RESULT | stock Go builds gh v2.106.1 | FAIL"
  grep -v '^go: downloading' "$T/stock-build.log" | head -n 60 | cut -c1-220
fi

echo "=================== the WASIX fork of Go"
get "$T/gofork.tar.gz" https://github.com/wasix-org/go/releases/download/go1.25.5-6-wasix/go-1.25.5-linux-x86_64.tar.gz
echo "c728bcffd6536f38125a652ada1da814bcf46c8cae974a873ab8f402f8d95ed0  $T/gofork.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/gofork.tar.gz" -C "$T/fork"
FORKGO="$(find "$T/fork" -maxdepth 4 -type f -path '*/bin/go' | head -n 1)"
fork() { GOROOT="$(dirname "$(dirname "$FORKGO")")" GOTOOLCHAIN=local GOOS=wasip1 GOARCH=wasm "$FORKGO" "$@"; }
fork version
(cd "$T/net" && fork build -o "$T/net-fork.wasm" .) &&
  runit "WASIX Go https GET, wasmer --net" "$WASMER" run "$T/net-fork.wasm" "${guest[@]}"
git clone -q --depth 1 --branch v2.83.0 https://github.com/cli/cli "$T/cli"
if (cd "$T/cli" && fork build -o "$T/gh.wasm" ./cmd/gh) >"$T/fork-build.log" 2>&1; then
  echo "RESULT | WASIX Go builds gh v2.83.0 | ok | $(stat -c %s "$T/gh.wasm") bytes"
  runit "gh --version" "$WASMER" run "$T/gh.wasm" "${guest[@]}" -- --version
  runit "gh api /zen (dummy token: 401 means the request went out)" "$WASMER" run "$T/gh.wasm" "${guest[@]}" --env GH_TOKEN=dummy -- api /zen
else
  echo "RESULT | WASIX Go builds gh v2.83.0 | FAIL"
  grep -v '^go: downloading' "$T/fork-build.log" | head -n 60 | cut -c1-220
fi
