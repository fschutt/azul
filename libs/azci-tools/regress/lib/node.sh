# Source this in a case that runs the node package (wasmer/edgejs). $AZCI_TOOL_NODE is its .webc file.
# node_setup: the project folder /proj and the home /cache of the guest, below the work folder of the case.
# node_run <seconds> <command of the package> <arguments>...: node, pnpm or edge-npm-internal, with the N-API and the network.
node_setup() {
  mkdir -p "$AZCI_WORK/proj" "$AZCI_WORK/cache"
  printf '{ "name": "azci-probe", "version": "1.0.0", "private": true }\n' >"$AZCI_WORK/proj/package.json"
}
node_run() {
  local limit="$1" entry="$2"
  shift 2
  timeout -s KILL "$limit" "$AZCI_WASMER" run --experimental-napi --net "$AZCI_TOOL_NODE" --entrypoint "$entry" \
    --volume "$AZCI_WORK/proj:/proj" --volume "$AZCI_WORK/cache:/cache" --env HOME=/cache --cwd /proj -- "$@"
}
