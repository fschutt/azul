#!/usr/bin/env bash
# A Cargo.lock that pins getrandom 0.2.17: plain cargo with the rustc of the WASIX toolchain keeps it (--locked). (cargo wasix would replace crates.io
# with the registry of WASIX, which lacks that version.)
. "$AZCI_CASE/../../lib/wasix.sh"
wx_project "$AZCI_WORK/l" l 'getrandom = "=0.2.17"' 'fn main() { let mut b = [0u8; 8]; getrandom::getrandom(&mut b).unwrap(); println!("locked build ran, {} bytes", b.len()); }'
(cd "$AZCI_WORK/l" && cargo generate-lockfile >/dev/null 2>&1; grep -A1 'name = "getrandom"' Cargo.lock | tr '\n' ' '; echo)
wx_plain "$AZCI_WORK/l" '--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags' --locked >"$AZCI_WORK/plain.log" 2>&1
code=$?
echo "plain cargo --locked: exit $code"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/plain.log" | cut -c1-200; exit 1; }
wx_run "$AZCI_WORK/l" l
