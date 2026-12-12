#!/usr/bin/env bash
# Option::map_or_default is stable in newer Rust only; the WASIX toolchain is behind (1.97). The workaround: RUSTC_BOOTSTRAP=1 and a crate attribute.
# When the toolchain builds the program without them, the workaround can go.
. "$AZCI_CASE/../../lib/wasix.sh"
wx_project "$AZCI_WORK/m" m '' 'fn main() { let x: Option<u32> = None; println!("map_or_default {}", x.map_or_default(|v| v + 1)); }'
P='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags'
wx_plain "$AZCI_WORK/m" "$P" >"$AZCI_WORK/without.log" 2>&1
echo "NOTE without the workaround: exit $? $(grep -a -m1 -E '^error' "$AZCI_WORK/without.log" | cut -c1-120)"
WX_BOOTSTRAP=1 wx_plain "$AZCI_WORK/m" "$P -Zcrate-attr=feature(result_option_map_or_default)" >"$AZCI_WORK/with.log" 2>&1
code=$?
echo "build with the workaround: exit $code"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/with.log" | cut -c1-200; exit 1; }
wx_run "$AZCI_WORK/m" m
