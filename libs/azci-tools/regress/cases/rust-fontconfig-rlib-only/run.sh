#!/usr/bin/env bash
# The crate rust-fontconfig 5.x builds an rlib and a cdylib; WASIX cannot link the cdylib (rust-lld: cannot open scrt1.o). The workaround
# sets crate-type = ["rlib"] in its Cargo.toml.
. "$AZCI_CASE/../../lib/wasix.sh"
wx_project "$AZCI_WORK/f" f 'rust-fontconfig = "5"' 'fn main() { let _ = rust_fontconfig::FcFontCache::default; println!("fontconfig built"); }'
(cd "$AZCI_WORK/f" && cargo fetch 2>&1 | tail -n 2)
P='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags'
wx_plain "$AZCI_WORK/f" "$P" >"$AZCI_WORK/without.log" 2>&1
echo "NOTE without the edit: exit $? $(grep -a -m1 -E 'scrt1|^error' "$AZCI_WORK/without.log" | cut -c1-120)"
for f in "$CARGO_HOME"/registry/src/*/rust-fontconfig-5.*/Cargo.toml; do
  python3 -I - "$f" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
open(p, "w").write(re.sub(r'crate-type\s*=\s*\[[^\]]*\]', 'crate-type = ["rlib"]', s))
print("edited", p.split("/registry/")[1])
PY
done
wx_plain "$AZCI_WORK/f" "$P" >"$AZCI_WORK/with.log" 2>&1
code=$?
echo "build with the edit: exit $code"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/with.log" | cut -c1-200; exit 1; }
wx_run "$AZCI_WORK/f" f
