#!/usr/bin/env bash
# The crate open 5.x has no code for WASI and stops with compile_error. The workaround edits its source: target_os = "haiku" becomes
# any(target_os = "haiku", target_os = "wasi").
. "$AZCI_CASE/../../lib/wasix.sh"
wx_project "$AZCI_WORK/o" o 'open = "5"' 'fn main() { let f: fn(&str) -> std::io::Result<()> = |p| open::that(p); let _ = f; println!("open built"); }'
(cd "$AZCI_WORK/o" && cargo fetch >/dev/null 2>&1)
P='--cfg target_env="p1" -Aexplicit_builtin_cfgs_in_flags'
wx_plain "$AZCI_WORK/o" "$P" >"$AZCI_WORK/without.log" 2>&1
echo "NOTE without the edit: exit $? $(grep -a -m1 -E 'compile_error|^error' "$AZCI_WORK/without.log" | cut -c1-120)"
for f in "$CARGO_HOME"/registry/src/*/open-5.*/src/lib.rs; do
  python3 -I - "$f" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
open(p, "w").write(s.replace('target_os = "haiku"', 'any(target_os = "haiku", target_os = "wasi")'))
print("edited", p.split("/registry/")[1])
PY
done
wx_plain "$AZCI_WORK/o" "$P" >"$AZCI_WORK/with.log" 2>&1
code=$?
echo "NOTE build with the recorded edit only: exit $code $(grep -a -m1 -E '^error' "$AZCI_WORK/with.log" | cut -c1-120)"
if [ $code -ne 0 ]; then
  # open 5.4.5 has a spawn_detached whose body is empty on a target that is neither unix nor windows: it needs one more edit
  for f in "$CARGO_HOME"/registry/src/*/open-5.*/src/lib.rs; do
    python3 -I - "$f" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
marker = "        #[cfg(windows)]\n        {\n            use std::os::windows::process::CommandExt;"
extra = '        #[cfg(target_os = "wasi")]\n        {\n            return Err(io::Error::from(io::ErrorKind::Unsupported));\n        }\n'
# the marker also stands in status_detached_with_timeout: take the one after the signature of spawn_detached
head = "fn spawn_detached(&mut self) -> io::Result<()> {"
i = s.index(head) if head in s else -1
j = s.index(marker, i) if i >= 0 and marker in s[i:] else -1
if j >= 0:
    open(p, "w").write(s[:j] + extra + s[j:])
    print("edited spawn_detached", p.split("/registry/")[1])
PY
  done
  wx_plain "$AZCI_WORK/o" "$P" >"$AZCI_WORK/with.log" 2>&1
  code=$?
fi
echo "build with the edits: exit $code"
if [ $code -ne 0 ]; then
  f="$(ls "$CARGO_HOME"/registry/src/*/open-5.*/src/lib.rs | head -n 1)"
  echo "NOTE cfg of the target: $("$WX_RUSTC" --print cfg --target wasm32-wasmer-wasi 2>&1 | grep -E 'target_os|target_family|target_env|unix|windows' | tr '\n' ' ')"
  echo "NOTE the function after the edits:"; grep -n -A8 'target_os = "wasi"' "$f" | tail -n 40
fi
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/with.log" | cut -c1-200; exit 1; }
wx_run "$AZCI_WORK/o" o
