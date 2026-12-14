use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::{
    artifact::SETTINGS,
    location::{Folder, Location},
};

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";
/// The twelve features of x86-64-v3, as Linux names them.
const V3: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt avx avx2 bmi1 bmi2 fma abm";

/// The bytes of a module of the tests, and what Python's hashlib says of them.
const MODULE: &[u8] = b"\x00asm a module of the test";
const MODULE_SHA256: &str = "9C8C9DE46C2AB11A6E8D731224D9C3C12A0F8D4B409A431CB1E65309243F9823";
const MODULE_SHA384: &str = "sha384:b8774487e5ed8c0f6de86a562bfd10b6e20375795bca2d24401f16fd54b44ec521e749981d2bf0dc0624a48638d8e712";
const ARTIFACT: &[u8] = b"what the engine compiled of it";

fn patch_set() -> String {
    format!("sha384:{}", "cd".repeat(48))
}

fn flags(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_string).collect()
}

/// Everything a start of Wasmer needs, in a folder of its own: the data folder of AzCI with the file of the tool, a cache
/// folder of Wasmer, and a store that is a folder with the artifacts of `rows` (each `(target, cpu, compiler)`).
struct Fixture {
    folder: PathBuf,
    store: Store,
    cache: PathBuf,
    used: Used,
    shelf: PathBuf,
    artifact_digest: String,
}

impl Fixture {
    fn new(name: &str, rows: &[(&str, &str, &str)]) -> Fixture {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("azci-compiled-{name}-{}", std::process::id()));
        let store = Store { root: folder.join("home") };
        let used = Used { name: "program".to_string(), digest: MODULE_SHA384.to_string(), package: false };
        let blob = tool_use::blob(&store, &used);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, MODULE).unwrap();
        let shelf = folder.join("store");
        fs::create_dir_all(shelf.join("blobs")).unwrap();
        let source = folder.join("artifact.src");
        fs::write(&source, ARTIFACT).unwrap();
        let artifact_digest = replicate::sha384_of(&source).unwrap();
        fs::write(shelf.join("blobs").join(artifact_digest.replace(':', "-")), ARTIFACT).unwrap();
        let rows: Vec<_> = rows
            .iter()
            .map(|(target, cpu, compiler)| {
                json!({
                    "module": MODULE_SHA384, "engine": WASMER_VERSION, "patch_set": patch_set(), "compiler": compiler,
                    "settings": SETTINGS, "target": target, "cpu": cpu, "digest": artifact_digest,
                    "size": ARTIFACT.len(), "chunks": 1
                })
            })
            .collect();
        let index = json!({"format": 1, "tools": [], "tables": {"artifacts": {"schema": null, "rows": rows}}});
        fs::write(shelf.join("index.json"), index.to_string()).unwrap();
        Fixture { cache: folder.join("wasmer-cache"), folder, store, used, shelf, artifact_digest }
    }

    fn setup(&self, own: bool) -> Setup {
        let location = || Location::Folder(Folder::Disk(self.shelf.clone()));
        Setup {
            own: own.then(location),
            cache: self.folder.join("cache/tools.db"),
            master: (!own).then(location),
            scratch: self.folder.join("scratch"),
        }
    }

    fn put(&self, setup: &Setup, machine: &Machine) -> (Result<(), String>, Vec<String>) {
        let mut said = Vec::new();
        let set = patch_set();
        let on = Place { store: &self.store, setup, machine, cache: &self.cache, patch_set: &set };
        let done = put_in(&on, &self.used, &mut |line| said.push(line));
        (done, said)
    }

    fn file(&self) -> PathBuf {
        self.cache.join("compiled").join("cranelift-opts-rkyv-v25").join(format!("{MODULE_SHA256}.bin"))
    }
}

#[test]
fn wasmer_keeps_its_cache_where_the_variables_say_and_else_in_the_home_folder() {
    let with = |pairs: &[(&str, &str)]| {
        cache_dir(&|name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string()))
    };
    let both = [("WASMER_CACHE_DIR", "/c"), ("WASMER_DIR", "/w"), ("HOME", "/h")];
    assert_eq!(with(&both), Some(PathBuf::from("/c")));
    assert_eq!(with(&both[1..]), Some(PathBuf::from("/w/cache")));
    assert_eq!(with(&both[2..]), Some(PathBuf::from("/h/.wasmer/cache")));
    // a variable that is empty is not set
    assert_eq!(with(&[("WASMER_CACHE_DIR", ""), ("HOME", "/h")]), Some(PathBuf::from("/h/.wasmer/cache")));
    assert_eq!(with(&[]), None);
}

#[test]
fn the_file_of_the_engine_is_named_by_the_sha256_of_the_module_in_upper_case() {
    let file = module_file(Path::new("/c"), &MODULE_SHA256.to_ascii_lowercase());
    assert_eq!(file, PathBuf::from(format!("/c/compiled/cranelift-opts-rkyv-v25/{MODULE_SHA256}.bin")));
}

#[test]
fn a_compiled_module_of_the_store_is_put_where_the_engine_looks_and_a_file_that_is_there_stays() {
    let fixture = Fixture::new("put", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let setup = fixture.setup(true);
    let (done, said) = fixture.put(&setup, &machine);
    done.unwrap();
    assert_eq!(fs::read(fixture.file()).unwrap(), ARTIFACT);
    assert_eq!(said, [format!("program: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer")]);
    // no temporary file is left in the folder of the engine
    let names: Vec<_> = fs::read_dir(fixture.file().parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names.len(), 1, "{names:?}");
    // the sha256 of the module is kept next to its file, and the next start asks nobody
    let kept = fixture.store.root.join("tools/sha256").join(fixture.used.file_name());
    assert_eq!(fs::read_to_string(kept).unwrap().trim(), MODULE_SHA256);
    fs::write(fixture.file(), b"another file that the engine wrote").unwrap();
    let nobody = Setup { own: None, master: None, ..fixture.setup(true) };
    let (done, said) = fixture.put(&nobody, &machine);
    done.unwrap();
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(fs::read(fixture.file()).unwrap(), b"another file that the engine wrote");
}

#[test]
fn the_sha256_of_a_module_is_made_once_and_a_kept_answer_that_is_not_one_is_made_again() {
    let fixture = Fixture::new("sha256", &[]);
    assert_eq!(module_sha256(&fixture.store, &fixture.used).unwrap(), MODULE_SHA256);
    let kept = fixture.store.root.join("tools/sha256").join(fixture.used.file_name());
    // an answer that is kept is taken as it is
    let other = "ab".repeat(32);
    fs::write(&kept, format!("{other}\n")).unwrap();
    assert_eq!(module_sha256(&fixture.store, &fixture.used).unwrap(), other.to_ascii_uppercase());
    // text that is not a sha256 is made again
    fs::write(&kept, "not a digest\n").unwrap();
    assert_eq!(module_sha256(&fixture.store, &fixture.used).unwrap(), MODULE_SHA256);
    assert_eq!(fs::read_to_string(&kept).unwrap().trim(), MODULE_SHA256);
}

#[test]
fn a_machine_of_another_target_or_without_the_baseline_gets_none_and_compiles_the_module() {
    let fixture = Fixture::new("none", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let setup = fixture.setup(true);
    let arm = Machine::new(ARM, &flags("asimd")).unwrap();
    let old_x86 = Machine::new(X86, &flags("sse2 ssse3")).unwrap();
    for (name, machine, target) in [("arm", arm, ARM), ("old", old_x86, X86)] {
        let (done, said) = fixture.put(&setup, &machine);
        done.unwrap();
        assert_eq!(said, [format!("program: the store has no compiled module for {target}: it is compiled here")], "{name}");
        assert!(!fixture.file().exists(), "{name}");
    }
}

/// The flags of a SandyBridge, the model of qemu that has AVX and no AVX2, BMI or FMA. The engine refused an x86-64-v3 artifact on it (run 49296382484)
/// and put its own compile over the file of the cache. The store must never give it that artifact.
const SANDY_BRIDGE: &str = "fpu de pse tsc msr pae mce cx8 apic sep mtrr pge mca cmov pat pse36 clflush mmx fxsr sse sse2 ht syscall nx lm cpuid pni pclmulqdq \
    ssse3 cx16 sse4_1 sse4_2 popcnt aes xsave avx lahf_lm";

#[test]
fn a_cpu_with_avx_and_not_the_rest_of_x86_64_v3_gets_no_file_and_a_file_that_is_there_stays() {
    let fixture = Fixture::new("sandy", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let setup = fixture.setup(true);
    let sandy = Machine::new(X86, &flags(SANDY_BRIDGE)).unwrap();
    assert!(sandy.baselines.is_empty());
    let (done, said) = fixture.put(&setup, &sandy);
    done.unwrap();
    assert_eq!(said, [format!("program: the store has no compiled module for {X86}: it is compiled here")]);
    assert!(!fixture.file().exists());
    // a file of the engine that is already there is not touched, whatever the machine
    fs::create_dir_all(fixture.file().parent().unwrap()).unwrap();
    fs::write(fixture.file(), b"the engine's own compile").unwrap();
    let (done, said) = fixture.put(&setup, &sandy);
    done.unwrap();
    assert!(said.is_empty());
    assert_eq!(fs::read(fixture.file()).unwrap(), b"the engine's own compile");
}

#[test]
fn the_newest_llvm_of_the_store_is_the_one_put() {
    let fixture = Fixture::new("newest", &[(X86, "x86-64-v3", "llvm-23.1.8"), (X86, "x86-64-v3", "cranelift-0.9")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    fixture.put(&fixture.setup(true), &machine).0.unwrap();
    assert_eq!(fs::read(fixture.file()).unwrap(), ARTIFACT);
    // a store that has only a module of another compiler family gives none
    let other = Fixture::new("other-family", &[(X86, "x86-64-v3", "cranelift-0.9")]);
    let (done, said) = other.put(&other.setup(true), &machine);
    done.unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("has no compiled module"), "{}", said[0]);
    assert!(!other.file().exists());
}

#[test]
fn a_store_of_the_users_that_fails_is_an_error_and_the_master_that_fails_is_said() {
    for (own, name) in [(true, "own"), (false, "master")] {
        let fixture = Fixture::new(name, &[(X86, "x86-64-v3", "llvm-23.1.8")]);
        let machine = Machine::new(X86, &flags(V3)).unwrap();
        // the bytes of the artifact are not the ones the row says
        let blob = fixture.shelf.join("blobs").join(fixture.artifact_digest.replace(':', "-"));
        fs::write(blob, b"not what the engine compiled").unwrap();
        let (done, said) = fixture.put(&fixture.setup(own), &machine);
        assert!(!fixture.file().exists(), "{name}");
        if own {
            let why = done.unwrap_err();
            assert!(why.starts_with("program: the compiled module: "), "{why}");
        } else {
            done.unwrap();
            let last = said.last().unwrap();
            assert!(last.starts_with("program: no compiled module ("), "{last}");
            assert!(last.ends_with("it is compiled here"), "{last}");
        }
    }
}

#[test]
fn a_package_is_not_looked_up_and_a_wasmer_without_a_patch_set_is_said() {
    let fixture = Fixture::new("skip", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let mut said = Vec::new();
    let package = Used { package: true, ..fixture.used.clone() };
    put(&fixture.store, Path::new("/wasmer"), &package, &mut |line| said.push(line)).unwrap();
    assert!(said.is_empty(), "{said:?}");
    // a Wasmer that is not the one of the store: nobody is asked
    put(&fixture.store, Path::new("/wasmer"), &fixture.used, &mut |line| said.push(line)).unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("program: no compiled module is looked up: this Wasmer is not a build of the tool store"), "{}", said[0]);
    assert!(!fixture.file().exists());
}
