#!/usr/bin/env python3
"""local-patches.py <wasmer source dir> <name> ...

Local, measuring-only changes to Wasmer v7.6.0 (the patches of tools.json already applied). Nothing here is sent anywhere.
  cranelift  config.rs of the Cranelift compiler reads AZCI_CRANELIFT_SET="key=value,key=value" and sets those flags after Wasmer's own.
  perfidx    the perfmap writer names a function that has no name "wasm-function[<index>] of <count>", so a profile of a module without a name section shows indexes.
  llvm       the LLVM compiler reads AZCI_LLVM_OPT (none, less, default, aggressive; Wasmer's own is aggressive), AZCI_LLVM_CPU (the CPU name; Wasmer's own is
             "generic") and AZCI_LLVM_FEATURES (extra features, "+lse,+dotprod"; added to the ones Wasmer passes).
Every anchor must occur exactly once, or the script stops."""
import sys
from pathlib import Path


def edit(path, pairs):
    s = path.read_text()
    for old, new in pairs:
        n = s.count(old)
        if n != 1:
            sys.exit("anchor found %d times in %s: %r" % (n, path, old[:90]))
        s = s.replace(old, new)
    path.write_text(s)


def cranelift(src):
    edit(src / "lib/compiler-cranelift/src/config.rs", [(
        "        settings::Flags::new(flags)\n",
        """        if let Ok(extra) = std::env::var("AZCI_CRANELIFT_SET") {
            for kv in extra.split(',').filter(|s| !s.is_empty()) {
                let (k, v) = kv.split_once('=').expect("AZCI_CRANELIFT_SET is key=value,key=value");
                flags.set(k, v).unwrap_or_else(|e| panic!("AZCI_CRANELIFT_SET {k}={v}: {e}"));
            }
        }
        settings::Flags::new(flags)
""")])
    print("cranelift: AZCI_CRANELIFT_SET added")


def llvm(src):
    edit(src / "lib/compiler-llvm/src/config.rs", [
        ("            opt_level: LLVMOptLevel::Aggressive,\n",
         """            opt_level: match std::env::var("AZCI_LLVM_OPT").as_deref() {
                Ok("none") => LLVMOptLevel::None,
                Ok("less") => LLVMOptLevel::Less,
                Ok("default") => LLVMOptLevel::Default,
                _ => LLVMOptLevel::Aggressive,
            },
"""),
        ("        let target_triple = self.target_triple(target);\n        let llvm_target = InkwellTarget::from_triple(&target_triple).unwrap();\n",
         """        let llvm_cpu_features = match std::env::var("AZCI_LLVM_FEATURES") {
            Ok(extra) if !extra.is_empty() => format!("{llvm_cpu_features},{extra}"),
            _ => llvm_cpu_features,
        };
        let azci_cpu = std::env::var("AZCI_LLVM_CPU").ok();
        let target_triple = self.target_triple(target);
        let llvm_target = InkwellTarget::from_triple(&target_triple).unwrap();
"""),
        ('                _ => "generic",\n', '                _ => azci_cpu.as_deref().unwrap_or("generic"),\n'),
    ])
    print("llvm: AZCI_LLVM_OPT, AZCI_LLVM_CPU, AZCI_LLVM_FEATURES added")


def perfidx(src):
    edit(src / "lib/compiler/src/engine/inner.rs", [(
        """                if let Some(func_name) = module_info.function_names.get(&func_index) {
                    let sanitized_name = func_name.replace(['\\n', '\\r'], "_");
""",
        """                {
                    let sanitized_name = match module_info.function_names.get(&func_index) {
                        Some(func_name) => func_name.replace(['\\n', '\\r'], "_"),
                        None => format!(
                            "wasm-function[{}] of {}",
                            func_index.as_u32(),
                            module_info.functions.len()
                        ),
                    };
""")])
    print("perfidx: functions without a name get wasm-function[index] of count in the perfmap")


PATCHES = {"cranelift": cranelift, "llvm": llvm, "perfidx": perfidx}

if __name__ == "__main__":
    src = Path(sys.argv[1])
    for name in sys.argv[2:]:
        if name not in PATCHES:
            sys.exit("unknown local patch " + name)
        PATCHES[name](src)
