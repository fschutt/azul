# Test servers on this machine, for CI runners. `source` it, then:
#   start_fake_libsql <folder> <port>   fake_libsql.py; tokens rw-token, ro-token
#   start_vault <folder> <port>         a real `vault server -dev`; token root-token
#   start_sqld <folder> <port>          a real libsql server in docker; sets SQLD_RW, SQLD_RO
# The caller stops them: kill $(jobs -p)

servers_here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VAULT_VERSION=1.18.3
. "$(dirname "${BASH_SOURCE[0]}")/../../azci-tools/fetch.sh"

wait_for() {
    for _ in $(seq 1 90); do
        if curl -s -m 5 -o /dev/null "$1"; then return 0; fi
        sleep 1
    done
    echo "no answer from $1" >&2
    return 1
}

start_fake_libsql() {
    python3 "$servers_here/fake_libsql.py" "$2" "$1/fake-$2.db" "$1/fake-$2.requests" > "$1/fake-$2.log" 2>&1 &
    wait_for "http://127.0.0.1:$2/health"
}

start_vault() {
    if [ ! -x "$1/vault" ]; then
        case "$(uname -s)-$(uname -m)" in
            Linux-x86_64) build=linux_amd64 sum=405ec904a45c2261e2c091640fb805bf5904fd2fe8a991ebc58d2eb64f9a269e ;;
            Linux-aarch64) build=linux_arm64 sum=816df690b9240cf50828331012081b4221da4eecf30e1ce4d85053113138aab7 ;;
            Darwin-arm64) build=darwin_arm64 sum=88c22964804781934da7192174c9fdd00e9973b57f1b0f27c255cf7dbe333bad ;;
            Darwin-x86_64) build=darwin_amd64 sum=2459ba9cb8123e9b177e7e5d0b7c893779593d141d5bca7d24e21ad9edccfb65 ;;
            *) echo "no vault for this system" >&2; return 1 ;;
        esac
        fetch "https://releases.hashicorp.com/vault/$VAULT_VERSION/vault_${VAULT_VERSION}_$build.zip" "$sum" "$1/vault.zip" || return 1
        unzip -q -o "$1/vault.zip" vault -d "$1"
    fi
    "$1/vault" server -dev -dev-root-token-id=root-token -dev-listen-address="127.0.0.1:$2" \
        > "$1/vault-$2.log" 2>&1 &
    wait_for "http://127.0.0.1:$2/v1/sys/health"
}

base64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }

# a database token as the server checks it: a JWT signed with its Ed25519 key
sqld_token() {
    head=$(printf '{"alg":"EdDSA","typ":"JWT"}' | base64url)
    body=$(printf '%s' "$2" | base64url)
    printf '%s.%s' "$head" "$body" > "$1/message"
    signature=$(openssl pkeyutl -sign -inkey "$1/sqld.pem" -rawin -in "$1/message" | base64url)
    echo "$head.$body.$signature"
}

start_sqld() {
    openssl genpkey -algorithm ed25519 -out "$1/sqld.pem"
    public=$(openssl pkey -in "$1/sqld.pem" -pubout -outform DER | tail -c 32 | base64url)
    SQLD_RW=$(sqld_token "$1" '{"a":"rw"}')
    SQLD_RO=$(sqld_token "$1" '{"a":"ro"}')
    docker run -d -p "127.0.0.1:$2:8080" -e SQLD_AUTH_JWT_KEY="$public" \
        ghcr.io/tursodatabase/libsql-server:v0.24.32@sha256:dedf5273da945d90f3b85fe367ed8f821349117ac2c488bf43c4a6bf9f2123e0 > "$1/sqld.id"
    wait_for "http://127.0.0.1:$2/health"
}
