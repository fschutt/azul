#!/usr/bin/env python3
"""wasmer-local-patches.py <wasmer source dir> <name> ...

Local, measuring-only changes to Wasmer v7.6.0 (with the patches of tools.json already applied). Nothing here is kept or sent anywhere.
  cranelift  config.rs reads AZCI_CRANELIFT_SET="key=value,key=value" and sets those Cranelift flags after Wasmer's own.
  spawn      timing lines for every spawn of a process (file AZCI_SPAWN_TRACE, one line per event, wall clock in microseconds), and two switches:
             AZCI_EXEC_CACHE=1     the binary factory remembers the sha256 of an executable by path, size and mtime, and a repeated spawn asks the
                                   module cache with that hash instead of reading and hashing the file again.
             AZCI_SINGLE_FLIGHT=1  the fallback cache lets one task at a time load a module from its folder; the next ones look in the memory cache again.
  detect     (plain 7.6.0 too) timing lines on stderr, "AZCI ...", for Features::detect_from_wasm: when it starts and ends, each of its two validate_all calls and
             its parse pass, and the validate_all of the compiler crate. Absolute wall clock in microseconds.
  guest      (plain 7.6.0 too) one line "AZCI guest begin= end= us=" around the call of the start function of a module (the program itself, to its exit).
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
    print("config.rs: AZCI_CRANELIFT_SET added")


HELPER = '''
pub(crate) mod azci_trace {
    use std::io::Write;

    pub fn wall_us() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros())
            .unwrap_or(0)
    }

    pub fn line(s: String) {
        if let Some(p) = std::env::var_os("AZCI_SPAWN_TRACE") {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = f.write_all((s + "\\n").as_bytes());
            }
        }
    }

    pub fn flag(name: &str) -> bool {
        std::env::var_os(name).map(|v| v == "1").unwrap_or(false)
    }

    pub fn flight() -> &'static futures::lock::Mutex<()> {
        static M: std::sync::OnceLock<futures::lock::Mutex<()>> = std::sync::OnceLock::new();
        M.get_or_init(|| futures::lock::Mutex::new(()))
    }
}
'''


def spawn(src):
    w = src / "lib/wasix/src"
    mod = w / "bin_factory/mod.rs"
    edit(mod, [
        # the memory of known executables, shared by all clones of the factory like `local`
        ("    pub(crate) local: Arc<RwLock<HashMap<String, Option<CommandBinaryPackage>>>>,\n}\n",
         "    pub(crate) local: Arc<RwLock<HashMap<String, Option<CommandBinaryPackage>>>>,\n"
         "    wasm_hashes: Arc<RwLock<HashMap<String, ((u64, u64), wasmer_types::ModuleHash)>>>,\n}\n"),
        ("            local: Arc::new(RwLock::new(HashMap::new())),\n",
         "            local: Arc::new(RwLock::new(HashMap::new())),\n            wasm_hashes: Arc::new(RwLock::new(HashMap::new())),\n"),
        ("    runtime::module_cache::HashedModuleData,\n};\n", "    runtime::module_cache::{HashedModuleData, ModuleCache},\n};\n"),
        # begin of a spawn, and the time after the lookup of the file
        ("            let mut name = name;\n            let mut invoked_as = invoked_as;\n",
         "            let mut name = name;\n            let mut invoked_as = invoked_as;\n            let az_begin = azci_trace::wall_us();\n"),
        ("                name = resolved_name;\n\n                match executable {\n",
         "                name = resolved_name;\n                let az_found = azci_trace::wall_us();\n\n                match executable {\n"),
        ("""                    Executable::Wasm(bytes) => {
                        let data = HashedModuleData::new(bytes.clone());
                        commit_script_args(&env, rewritten_args);
                        return spawn_exec_wasm(data, name.as_str(), env, &self.runtime).await;
                    }
""", """                    Executable::Wasm(bytes) => {
                        let az_pid = env.pid().raw();
                        let az_size = bytes.as_slice().len();
                        let az_sig = env
                            .fs_root()
                            .metadata(Path::new(name.as_str()))
                            .ok()
                            .map(|m| (m.len(), m.modified()));
                        let data = HashedModuleData::new(bytes.clone());
                        let az_hashed = azci_trace::wall_us();
                        if let Some(sig) = az_sig {
                            self.wasm_hashes
                                .write()
                                .unwrap()
                                .insert(name.clone(), (sig, *data.hash()));
                        }
                        commit_script_args(&env, rewritten_args);
                        let module = spawn_load_module(name.as_str(), data, &self.runtime).await?;
                        let az_loaded = azci_trace::wall_us();
                        let res = spawn_exec_module(module, env, &self.runtime);
                        azci_trace::line(format!(
                            "SPAWN pid={az_pid} kind=wasm size={az_size} name={name} begin={az_begin} found={az_found} hashed={az_hashed} loaded={az_loaded} execd={}",
                            azci_trace::wall_us()
                        ));
                        return res;
                    }
                    Executable::KnownWasm(hash) => {
                        let az_pid = env.pid().raw();
                        let az_hashed = azci_trace::wall_us();
                        let engine = self.runtime.engine();
                        match self.runtime.module_cache().load(hash, &engine).await {
                            Ok(module) => {
                                commit_script_args(&env, rewritten_args);
                                let az_loaded = azci_trace::wall_us();
                                let res = spawn_exec_module(module, env, &self.runtime);
                                azci_trace::line(format!(
                                    "SPAWN pid={az_pid} kind=known size=0 name={name} begin={az_begin} found={az_found} hashed={az_hashed} loaded={az_loaded} execd={}",
                                    azci_trace::wall_us()
                                ));
                                return res;
                            }
                            Err(_) => {
                                self.wasm_hashes.write().unwrap().remove(name.as_str());
                                continue;
                            }
                        }
                    }
"""),
        # the lookup by path, size and mtime
        ("        if let Some(binary) = self.local.read().unwrap().get(path).cloned().flatten() {\n            return Ok(Some(Executable::BinaryPackage(binary)));\n        }\n",
         """        if let Some(binary) = self.local.read().unwrap().get(path).cloned().flatten() {
            return Ok(Some(Executable::BinaryPackage(binary)));
        }
        if azci_trace::flag("AZCI_EXEC_CACHE") {
            if let Ok(md) = env.fs_root().metadata(Path::new(path)) {
                let known = self.wasm_hashes.read().unwrap().get(path).cloned();
                if let Some((sig, hash)) = known {
                    if sig == (md.len(), md.modified()) {
                        return Ok(Some(Executable::KnownWasm(hash)));
                    }
                }
            }
        }
"""),
        ("        match load_executable_from_wasi_fs(env, Path::new(path), self.runtime()).await {\n",
         """        let az_t = std::time::Instant::now();
        let az_res = load_executable_from_wasi_fs(env, Path::new(path), self.runtime()).await;
        azci_trace::line(format!("LOADEXE path={path} us={} ok={}", az_t.elapsed().as_micros(), az_res.is_ok()));
        match az_res {
"""),
        ("                Executable::Wasm(_) | Executable::Script(_) => None,\n",
         "                Executable::Wasm(_) | Executable::KnownWasm(_) | Executable::Script(_) => None,\n"),
        ("pub enum Executable {\n    Wasm(OwnedBuffer),\n", "pub enum Executable {\n    Wasm(OwnedBuffer),\n    KnownWasm(wasmer_types::ModuleHash),\n"),
        ("""    let mut f = fs
        .new_open_options()
        .read(true)
        .open(path)
        .context("Unable to open the file")?;

    // Fast path if the file is fully available in memory. This prevents a
    // redundant copy and keeps executable classification in one place.
    if let Some(buf) = f.as_owned_buffer() {
        load_executable_from_buffer(buf, rt).await
    } else {
        let mut data = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut data).await.context("Read failed")?;
        load_executable_from_buffer(OwnedBuffer::from_bytes(data), rt).await
    }
""", """    let az_open = std::time::Instant::now();
    let mut f = fs
        .new_open_options()
        .read(true)
        .open(path)
        .context("Unable to open the file")?;
    let az_open_us = az_open.elapsed().as_micros();

    // Fast path if the file is fully available in memory. This prevents a
    // redundant copy and keeps executable classification in one place.
    let az_read = std::time::Instant::now();
    if let Some(buf) = f.as_owned_buffer() {
        azci_trace::line(format!("READ path={} size={} owned=1 open_us={az_open_us} read_us={}", path.display(), buf.as_slice().len(), az_read.elapsed().as_micros()));
        load_executable_from_buffer(buf, rt).await
    } else {
        let mut data = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut data).await.context("Read failed")?;
        azci_trace::line(format!("READ path={} size={} owned=0 open_us={az_open_us} read_us={}", path.display(), data.len(), az_read.elapsed().as_micros()));
        load_executable_from_buffer(OwnedBuffer::from_bytes(data), rt).await
    }
"""),
    ])
    with mod.open("a") as f:
        f.write(HELPER)

    # exec.rs: three points of the life of the child
    edit(w / "bin_factory/exec.rs", [
        ("pub fn run_exec(props: TaskWasmRunProperties) {\n    let ctx = props.ctx;\n    let mut store = props.store;\n",
         "pub fn run_exec(props: TaskWasmRunProperties) {\n    let ctx = props.ctx;\n    let mut store = props.store;\n"
         "    crate::bin_factory::azci_trace::line(format!(\"RUN pid={} t={}\", ctx.data(&store).pid().raw(), crate::bin_factory::azci_trace::wall_us()));\n"),
        ("    // If there is a start function\n    debug!(\"wasi[{}]::called main()\", ctx.data(&store).pid());\n",
         "    crate::bin_factory::azci_trace::line(format!(\"BOOT pid={} t={}\", ctx.data(&store).pid().raw(), crate::bin_factory::azci_trace::wall_us()));\n"
         "    // If there is a start function\n    debug!(\"wasi[{}]::called main()\", ctx.data(&store).pid());\n"),
        ("    handle.thread.set_status_running();\n    let runtime = env.runtime.clone();\n",
         "    handle.thread.set_status_running();\n    crate::bin_factory::azci_trace::line(format!(\"MAIN pid={} t={}\", pid.raw(), crate::bin_factory::azci_trace::wall_us()));\n    let runtime = env.runtime.clone();\n"),
    ])

    # proc_spawn3: entry, after the fork of the environment, before the binary factory
    edit(w / "syscalls/wasix/proc_spawn3.rs", [
        ("    let memory = unsafe { ctx.data().memory_view(&ctx) };\n\n    // A script is handed to its interpreter under the path the caller spelled.\n",
         "    let az_t0 = crate::bin_factory::azci_trace::wall_us();\n    let memory = unsafe { ctx.data().memory_view(&ctx) };\n\n    // A script is handed to its interpreter under the path the caller spelled.\n"),
        ("    {\n        let mut inner = ctx.data().process.lock();\n        inner.children.push(child_env.process.clone());\n    }\n",
         "    let az_t1 = crate::bin_factory::azci_trace::wall_us();\n    {\n        let mut inner = ctx.data().process.lock();\n        inner.children.push(child_env.process.clone());\n    }\n"),
        ("            // Spawn a new process with this current execution environment\n            block_on(bin_factory.spawn(name.clone(), invoked_as.clone(), env)).map(|_| ())\n",
         "            // Spawn a new process with this current execution environment\n"
         "            crate::bin_factory::azci_trace::line(format!(\"PS3 pid={} name={} t0={az_t0} t1={az_t1} t2={}\", env.pid().raw(), name, crate::bin_factory::azci_trace::wall_us()));\n"
         "            block_on(bin_factory.spawn(name.clone(), invoked_as.clone(), env)).map(|_| ())\n"),
    ])

    # the fallback cache: when does a load go to the folder, how long, and which loads overlap
    edit(w / "runtime/module_cache/fallback.rs", [(
        """        let primary_error = match self.primary.load(key, engine).await {
            Ok(m) => return Ok(m),
            Err(e) => e,
        };

        if let Ok(m) = self.fallback.load(key, engine).await {
""", """        let az_t0 = crate::bin_factory::azci_trace::wall_us();
        let primary_error = match self.primary.load(key, engine).await {
            Ok(m) => {
                crate::bin_factory::azci_trace::line(format!("CACHE key={} primary=hit t0={az_t0} t1={}", &key.to_string()[..8], crate::bin_factory::azci_trace::wall_us()));
                return Ok(m);
            }
            Err(e) => e,
        };

        let az_guard = if crate::bin_factory::azci_trace::flag("AZCI_SINGLE_FLIGHT") {
            Some(crate::bin_factory::azci_trace::flight().lock().await)
        } else {
            None
        };
        if az_guard.is_some() {
            if let Ok(m) = self.primary.load(key, engine).await {
                crate::bin_factory::azci_trace::line(format!("CACHE key={} primary=hit-after-wait t0={az_t0} t1={}", &key.to_string()[..8], crate::bin_factory::azci_trace::wall_us()));
                return Ok(m);
            }
        }
        let az_t1 = crate::bin_factory::azci_trace::wall_us();
        let az_fb = self.fallback.load(key, engine).await;
        crate::bin_factory::azci_trace::line(format!("CACHE key={} primary=miss fallback={} t0={az_t0} t1={az_t1} t2={}", &key.to_string()[..8], az_fb.is_ok(), crate::bin_factory::azci_trace::wall_us()));
        if let Ok(m) = az_fb {
""")])
    print("spawn tracing and the two switches added")


def detect(src):
    edit(src / "lib/types/src/features.rs", [
        ("        let mut features = Self::default();\n\n        // Simple test for exceptions - try to validate with exceptions disabled\n",
         "        let az_detect = azci_now_us();\n        eprintln!(\"AZCI detect begin t={az_detect}\");\n"
         "        let mut features = Self::default();\n\n        // Simple test for exceptions - try to validate with exceptions disabled\n"),
        ("        if let Err(e) = validator.validate_all(wasm_bytes) {\n            let err_msg = e.to_string();\n            if err_msg.contains(\"exception\") {\n",
         "        if let Err(e) = azci_timed(\"validate_all-1\", || validator.validate_all(wasm_bytes)) {\n            let err_msg = e.to_string();\n            if err_msg.contains(\"exception\") {\n"),
        ("        match validator.validate_all(wasm_bytes) {\n            Err(e) => {\n",
         "        match azci_timed(\"validate_all-2\", || validator.validate_all(wasm_bytes)) {\n            Err(e) => {\n"),
        ("        // A simple pass to detect certain common patterns\n        for payload in Parser::new(0).parse_all(wasm_bytes) {\n",
         "        // A simple pass to detect certain common patterns\n        let az_parse = azci_now_us();\n        for payload in Parser::new(0).parse_all(wasm_bytes) {\n"),
        ("        Ok(features)\n    }\n\n    /// Extend this feature set with another set.",
         "        eprintln!(\"AZCI parse_all us={}\", azci_now_us() - az_parse);\n"
         "        eprintln!(\"AZCI detect end t={} us={}\", azci_now_us(), azci_now_us() - az_detect);\n"
         "        Ok(features)\n    }\n\n    /// Extend this feature set with another set."),
    ])
    with (src / "lib/types/src/features.rs").open("a") as f:
        f.write("""
#[allow(dead_code)]
fn azci_now_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0)
}

#[allow(dead_code)]
fn azci_timed<R>(name: &str, f: impl FnOnce() -> R) -> R {
    let b = azci_now_us();
    let r = f();
    let e = azci_now_us();
    eprintln!("AZCI {name} begin={b} end={e} us={}", e - b);
    r
}
""")
    edit(src / "lib/compiler/src/compiler.rs", [(
        "        let mut validator = Validator::new_with_features(wasm_features);\n        validator\n            .validate_all(data)\n            .map_err(|e| CompileError::Validate(format!(\"{e}\")))?;\n",
        "        let mut validator = Validator::new_with_features(wasm_features);\n        let az_t = std::time::Instant::now();\n        let az_r = validator.validate_all(data);\n"
        "        eprintln!(\"AZCI compiler-validate us={}\", az_t.elapsed().as_micros());\n"
        "        az_r.map_err(|e| CompileError::Validate(format!(\"{e}\")))?;\n")])
    print("detect: timing lines added to features.rs and compiler.rs")


def guest(src):
    edit(src / "lib/wasix/src/bin_factory/exec.rs", [(
        "    let (mut store, mut call_ret) =\n        ContextSwitchingEnvironment::run_main_context(&ctx, store, start.clone(), vec![]);\n",
        "    let az_now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);\n"
        "    let az_g0 = az_now();\n"
        "    let (mut store, mut call_ret) =\n        ContextSwitchingEnvironment::run_main_context(&ctx, store, start.clone(), vec![]);\n"
        "    let az_g1 = az_now();\n    eprintln!(\"AZCI guest begin={az_g0} end={az_g1} us={}\", az_g1 - az_g0);\n")])
    print("guest: timing line added to exec.rs")


if __name__ == "__main__":
    src = Path(sys.argv[1])
    for name in sys.argv[2:]:
        {"cranelift": cranelift, "spawn": spawn, "detect": detect, "guest": guest}[name](src)
