# The key of an app's debug server, for the shell scripts that start one and talk to it (scripts/debug_key.py says why there is one).
#
#     . "$ROOT/scripts/debug_key.sh"
#     AZ_DEBUG=8765 ./app &                                      # AZ_DEBUG_KEY is exported: the app has the key
#     debug_curl -s -X POST "http://localhost:8765/" -d '{"op":"get_state"}'
#
# A script that was started with AZ_DEBUG_KEY uses that key; the others make one for the run.

if [ -z "${AZ_DEBUG_KEY+set}" ]; then
    AZ_DEBUG_KEY="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
fi
case "$AZ_DEBUG_KEY" in
    *[!0123456789abcdef]*) AZ_DEBUG_KEY="" ;;
esac
if [ "${#AZ_DEBUG_KEY}" -ne 32 ]; then
    echo "AZ_DEBUG_KEY is no key: it has 32 digits, 0-9 and a-f" >&2
    exit 2
fi
export AZ_DEBUG_KEY

# curl with the key, for this computer only. The key goes in through curl's input: every account can read the arguments of a program.
debug_curl() {
    local word
    for word in "$@"; do
        case "$word" in
            http://localhost:*|http://127.0.0.1:*) ;;
            http://*|https://*) echo "debug_curl: the key does not go to $word" >&2; return 2 ;;
        esac
    done
    printf 'header = "X-Azul-Key: %s"\n' "$AZ_DEBUG_KEY" | curl --max-time 60 --noproxy '*' --config - "$@"
}
