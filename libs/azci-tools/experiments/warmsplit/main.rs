// warmsplit: where do the seconds of a warm `rustc --version` go? One embedder, timers around every step.
//   warmsplit <rustc|cargo> <module.wasm> <artifact> <sysroot dir or -> <calls>
// The module is compiled once (Cranelift) and written to <artifact>. Then:
//   A. the load of the artifact, several ways (checked, unchecked, plain read of the file for comparison)
//   B. calls with the module kept in memory: the host builds the environment, links, starts, exits (what a long-running host pays per call)
//   C. calls that load the module again every time (what `wasmer run` pays, without its own hashing)
// Every step prints: wall, user and system CPU time of the whole process, minor page faults.
use std::{path::Path, time::Instant};
use wasmer::{Module, Store};
use wasmer_wasix::{WasiEnv, wasmer_asyncify::AsyncifyFunction};

fn usage() -> (f64, f64, i64) {
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    (
        r.ru_utime.tv_sec as f64 * 1e3 + r.ru_utime.tv_usec as f64 / 1e3,
        r.ru_stime.tv_sec as f64 * 1e3 + r.ru_stime.tv_usec as f64 / 1e3,
        r.ru_minflt as i64,
    )
}

fn phase<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let u0 = usage();
    let t0 = Instant::now();
    let v = f();
    let w = t0.elapsed().as_secs_f64() * 1e3;
    let u1 = usage();
    println!("PHASE | {label} | wall {w:.1} ms | user {:.1} ms | sys {:.1} ms | minflt {}", u1.0 - u0.0, u1.1 - u0.1, u1.2 - u0.2);
    v
}

fn status(key: &str) -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(key)).map(|l| l.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")))
        .unwrap_or_default()
}

fn call(store: &mut Store, module: &Module, tool: &str, sysroot: &str, label: &str) -> Result<(), Box<dyn std::error::Error>> {
    let t_all = Instant::now();
    let mut b = WasiEnv::builder(tool).args(["--version"]).engine(store.engine().clone()).fs(wasmer_wasix::fs::default_fs_backing());
    if tool == "rustc" {
        b = b.env("RUSTC_SYSROOT", "/rust").map_dir("/rust", sysroot)?;
    } else {
        b = b.env("HOME", "/tmp");
    }
    // the environment, the memory, the imports, the link of the module and the initialisation: what a host pays before the first instruction
    let (instance, wasi_env) = phase(&format!("{label} | instantiate: environment, memory, imports, link, initialize"), || b.instantiate(module.clone(), store))?;
    let start = instance.exports.get_function("_start")?;
    let r = phase(&format!("{label} | _start (the program itself)"), || start.call_asyncify(store, &wasi_env.env, &[]));
    if let Err(e) = r {
        let s = format!("{e:?}");
        println!("NOTE | _start returned {}", &s[..s.len().min(120)]);
    }
    phase(&format!("{label} | on_exit"), || wasi_env.on_exit(store, None));
    println!("CALL | {label} | total {:.1} ms", t_all.elapsed().as_secs_f64() * 1e3);
    Ok(())
}

fn run(tool: &str, wasm: &str, artifact: &str, sysroot: &str, calls: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut store = Store::default();
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();
    println!("INFO | tool {tool} | module {wasm} {} bytes", std::fs::metadata(wasm)?.len());
    let bytes = phase("read the wasm file (what `wasmer run` reads, before it hashes it)", || std::fs::read(wasm))?;
    // what the CLI does before every start to choose the engine: Features::detect_from_wasm (up to two complete validations of the module)
    phase("Features::detect_from_wasm (the CLI runs this on every start)", || wasmer_types::Features::detect_from_wasm(&bytes)).ok();
    phase("Module::validate (one complete validation)", || Module::validate(&store, &bytes[..])).ok();
    if !Path::new(artifact).exists() {
        let module = phase("compile with Cranelift", || Module::new(&store, &bytes[..]))?;
        phase("serialize to the artifact file", || module.serialize_to_file(artifact))?;
    }
    drop(bytes);
    println!("INFO | artifact {} bytes", std::fs::metadata(artifact)?.len());

    println!("SECTION | A. loading the artifact");
    for i in 0..3 {
        let m = phase(&format!("A deserialize_from_file, checked #{i}"), || unsafe { Module::deserialize_from_file(&store, artifact) })?;
        println!("INFO | RSS after load {} | HWM {}", status("VmRSS"), status("VmHWM"));
        phase(&format!("A drop the module #{i}"), || drop(m));
    }
    for i in 0..3 {
        let m = phase(&format!("A deserialize_from_file_unchecked #{i}"), || unsafe { Module::deserialize_from_file_unchecked(&store, artifact) })?;
        phase(&format!("A drop the module (unchecked) #{i}"), || drop(m));
    }
    let v = phase("A std::fs::read of the artifact into memory, for comparison with mapping", || std::fs::read(artifact))?;
    phase("A Module::deserialize from those bytes (copy of the file in memory)", || unsafe { Module::deserialize(&store, &v[..]) }).map(drop)?;
    drop(v);

    println!("SECTION | B. module kept in memory, calls: {calls}");
    let module = unsafe { Module::deserialize_from_file(&store, artifact) }?;
    for i in 0..calls {
        call(&mut store, &module, tool, sysroot, &format!("B call #{i}"))?;
    }
    drop(module);

    println!("SECTION | C. module loaded again for every call: 3");
    for i in 0..3 {
        let t = Instant::now();
        let module = phase(&format!("C call #{i} | load"), || unsafe { Module::deserialize_from_file(&store, artifact) })?;
        call(&mut store, &module, tool, sysroot, &format!("C call #{i}"))?;
        phase(&format!("C call #{i} | drop module"), || drop(module));
        println!("CALL | C call #{i} with load and drop | total {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
    println!("INFO | VmHWM at the end {}", status("VmHWM"));
    Ok(())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        eprintln!("usage: warmsplit <rustc|cargo> <module.wasm> <artifact> <sysroot dir or -> <calls>");
        std::process::exit(2);
    }
    let (tool, wasm, artifact, sysroot, calls) = (a[1].clone(), a[2].clone(), a[3].clone(), a[4].clone(), a[5].parse().unwrap_or(5));
    let h = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || run(&tool, &wasm, &artifact, &sysroot, calls).map_err(|e| e.to_string()))
        .unwrap();
    if let Err(e) = h.join().unwrap() {
        println!("FAIL | {e}");
        std::process::exit(1);
    }
}
