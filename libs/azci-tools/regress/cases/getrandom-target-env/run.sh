#!/usr/bin/env bash
# getrandom 0.3 and 0.4 choose their WASI backend by target_env (p1 or p2). wasm32-wasmer-wasi sets none: the build stops with a compile error
# unless the flags of the workaround are given.
. "$AZCI_CASE/../../lib/wasix.sh"
wx_project "$AZCI_WORK/g" g 'getrandom = "0.3"' 'fn main() { let mut b = [0u8; 8]; getrandom::fill(&mut b).unwrap(); println!("random bytes: {}", b.len()); }'
(cd "$AZCI_WORK/g" && cargo fetch >/dev/null 2>&1)
wx_plain "$AZCI_WORK/g" "" >"$AZCI_WORK/without.log" 2>&1
echo "NOTE without the flags: exit $? $(grep -a -m1 -E '^error' "$AZCI_WORK/without.log" | cut -c1-120)"
wx_plain "$AZCI_WORK/g" '--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags' >"$AZCI_WORK/with.log" 2>&1
code=$?
echo "build with the flags: exit $code"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/with.log" | cut -c1-200; exit 1; }
wx_run "$AZCI_WORK/g" g
