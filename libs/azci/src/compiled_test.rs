use std::path::PathBuf;

use serde_json::json;

use super::*;

/// The folder of the engine of the job.
fn own(store: &Store) -> PathBuf {
    store.root.join("own")
}
use crate::scratch::Scratch;
use crate::{
    artifact::SETTINGS,
    atoms::tests::{package_of, two_atoms, FIRST_KEY, FIRST_SHA384, SECOND_KEY, SECOND_SHA384},
    cache_trust::Signing,
    location::{Folder, Location},
    tools_list::{keep_signed, List, ModuleLine},
};

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";
/// The features of x86-64-v3, as Linux names them.
const V3: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt cx16 lahf_lm avx avx2 bmi1 bmi2 f16c fma abm movbe xsave";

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
    folder: Scratch,
    store: Store,
    cache: PathBuf,
    used: Used,
    shelf: PathBuf,
    artifact_digest: String,
}

impl Fixture {
    /// A program of one module, and a store with its compiled module for each of `rows`.
    fn new(name: &str, rows: &[(&str, &str, &str)]) -> Fixture {
        let used = Used { name: "program".to_string(), digest: MODULE_SHA384.to_string(), package: false };
        Fixture::make(name, used, MODULE, &[(MODULE_SHA384, ARTIFACT)], rows)
    }

    /// A package with this file as the tool `pair`, and a store with the compiled module of each of `modules` (the sha384 of
    /// an atom and the bytes of what the engine compiled of it) for the baseline of the tests.
    fn package(name: &str, webc: &[u8], modules: &[(&str, &[u8])]) -> Fixture {
        let digest = replicate::sha384(|sink| sink.write_all(webc).map_err(|e| e.to_string())).unwrap();
        let used = Used { name: "pair".to_string(), digest, package: true };
        Fixture::make(name, used, webc, modules, &[(X86, "x86-64-v3", "llvm-23.1.8")])
    }

    fn make(name: &str, used: Used, tool: &[u8], modules: &[(&str, &[u8])], rows: &[(&str, &str, &str)]) -> Fixture {
        let folder = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("azci-compiled-{name}-{}", std::process::id())));
        let store = Store { root: folder.join("home") };
        let blob = tool_use::blob(&store, &used);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, tool).unwrap();
        let shelf = folder.join("store");
        fs::create_dir_all(shelf.join("blobs")).unwrap();
        let mut table = Vec::new();
        let mut artifact_digest = String::new();
        for (module, compiled) in modules {
            let source = folder.join("artifact.src");
            fs::write(&source, compiled).unwrap();
            artifact_digest = replicate::sha384_of(&source).unwrap();
            fs::write(shelf.join("blobs").join(artifact_digest.replace(':', "-")), compiled).unwrap();
            for (target, cpu, compiler) in rows {
                table.push(json!({
                    "module": module, "engine": WASMER_VERSION, "patch_set": patch_set(), "compiler": compiler,
                    "settings": SETTINGS, "target": target, "cpu": cpu, "digest": artifact_digest,
                    "size": compiled.len(), "chunks": 1
                }));
            }
        }
        let index = json!({"format": 1, "tools": [], "tables": {"artifacts": {"schema": null, "rows": table}}});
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
        self.put_judged(setup, machine, &Guard::off())
    }

    /// [`Fixture::put`], with the modules judged by a signed list.
    fn put_judged(&self, setup: &Setup, machine: &Machine, guard: &Guard) -> (Result<(), String>, Vec<String>) {
        let mut said = Vec::new();
        let set = patch_set();
        let on = Place { store: &self.store, setup, machine, cache: &self.cache, patch_set: &set, keep: false, guard };
        let done = put_in(&on, &self.used, &mut |line| said.push(line), &mut Modules::default());
        (done, said)
    }

    /// [`Fixture::put`] for an engine that never works on the stored file.
    fn put_keeping(&self, setup: &Setup, machine: &Machine) -> (Result<(), String>, Vec<String>, Modules) {
        let mut said = Vec::new();
        let mut modules = Modules::default();
        let set = patch_set();
        let on = Place { store: &self.store, setup, machine, cache: &self.cache, patch_set: &set, keep: true, guard: &Guard::off() };
        let done = put_in(&on, &self.used, &mut |line| said.push(line), &mut modules);
        (done, said, modules)
    }

    fn file(&self) -> PathBuf {
        self.file_of(MODULE_SHA256)
    }

    /// The file of the engine for the module with this sha256.
    fn file_of(&self, sha256: &str) -> PathBuf {
        self.cache.join("compiled").join("cranelift-opts-unwind644e69365d6edcac-rkyv-v27").join(format!("{sha256}.bin"))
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
    // with AZCI_HOME set, below the node folder, unless a variable of Wasmer says
    assert_eq!(with(&[("AZCI_HOME", "/a"), ("HOME", "/h")]), Some(std::path::absolute("/a").unwrap().join("node").join("wasmer-cache")));
    assert_eq!(with(&[("AZCI_HOME", "/a"), ("WASMER_DIR", "/w"), ("HOME", "/h")]), Some(PathBuf::from("/w/cache")));
    assert_eq!(with(&[("AZCI_HOME", "/a"), ("WASMER_CACHE_DIR", "/c"), ("HOME", "/h")]), Some(PathBuf::from("/c")));
}

#[test]
fn the_file_of_the_engine_is_named_by_the_sha256_of_the_module_in_upper_case() {
    let file = module_file(Path::new("/c"), &MODULE_SHA256.to_ascii_lowercase());
    assert_eq!(file, PathBuf::from(format!("/c/compiled/cranelift-opts-unwind644e69365d6edcac-rkyv-v27/{MODULE_SHA256}.bin")));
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
    assert_eq!(said, ["program: the cache of Wasmer has it"]);
    assert_eq!(fs::read(fixture.file()).unwrap(), b"another file that the engine wrote");
}

#[cfg(unix)]
#[test]
fn an_engine_that_keeps_the_stored_file_gets_a_link_and_the_stored_file_stays_in_the_store() {
    let fixture = Fixture::new("keep", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let (done, said, Modules { kept, .. }) = fixture.put_keeping(&fixture.setup(true), &machine);
    done.unwrap();
    assert_eq!(said, [format!("program: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer")]);
    let stored = fixture.store.root.join("artifacts/blobs").join(fixture.artifact_digest.replace(':', "-"));
    assert_eq!(fs::read(&stored).unwrap(), ARTIFACT, "the stored file is still in the store");
    assert_eq!(fs::read(fixture.file()).unwrap(), ARTIFACT);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].check().is_empty());
    // the engine replaces its file with a compile of its own: the stored file is as it was and the replacement is said
    fs::write(fixture.file().with_extension("part"), b"the compile of the engine").unwrap();
    fs::rename(fixture.file().with_extension("part"), fixture.file()).unwrap();
    assert_eq!(fs::read(&stored).unwrap(), ARTIFACT);
    assert_eq!(kept[0].check().len(), 1);
    // a second start does not put it again: the file of the engine is there
    let (done, said, modules) = fixture.put_keeping(&fixture.setup(true), &machine);
    done.unwrap();
    assert_eq!(said, ["program: the cache of Wasmer has it"]);
    assert!(modules.kept.is_empty() && modules.after(&own(&fixture.store)).is_empty());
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
        assert_eq!(said, [format!("program: the store has no compiled module for {target}: the engine compiles it when it first starts")], "{name}");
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
    assert_eq!(sandy.baselines, ["x86-64-v2"], "it runs v2, and the store of this test has a row of v3 only");
    let (done, said) = fixture.put(&setup, &sandy);
    done.unwrap();
    assert_eq!(said, [format!("program: the store has no compiled module for {X86}: the engine compiles it when it first starts")]);
    assert!(!fixture.file().exists());
    // a file of the engine that is already there is not touched, whatever the machine
    fs::create_dir_all(fixture.file().parent().unwrap()).unwrap();
    fs::write(fixture.file(), b"the engine's own compile").unwrap();
    let (done, said) = fixture.put(&setup, &sandy);
    done.unwrap();
    assert_eq!(said, ["program: the cache of Wasmer has it"]);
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
            assert!(last.ends_with("the engine compiles it when it first starts"), "{last}");
        }
    }
}

#[test]
fn a_wasmer_without_a_patch_set_is_said_for_a_program_and_for_a_package_and_another_engine_gets_none() {
    let fixture = Fixture::new("skip", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let package = Used { package: true, ..fixture.used.clone() };
    let mut modules = Modules::default();
    for used in [&fixture.used, &package] {
        // a Wasmer that is not the one of the store: nobody is asked
        let mut said = Vec::new();
        put(&fixture.store, &crate::engine::WasmerChild::new("/wasmer"), Engine::Cranelift, used, &mut modules, &mut |line| said.push(line)).unwrap();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("program: no compiled module is looked up: this Wasmer is not a build of the tool store"), "{}", said[0]);
        // the folder is the one of Cranelift: a job on another engine gets no file
        for engine in [Engine::Singlepass, Engine::Llvm] {
            let mut said = Vec::new();
            put(&fixture.store, &crate::engine::WasmerChild::new("/wasmer"), engine, used, &mut modules, &mut |line| said.push(line)).unwrap();
            let line = format!(
                "program: no compiled module is looked up: the modules of the store are those of Cranelift, and this job runs on {}",
                engine.name()
            );
            assert_eq!(said, [line]);
        }
    }
    assert!(!fixture.file().exists());
    assert_eq!(modules.after(&own(&fixture.store)), Vec::<String>::new(), "nobody looked for a module, so none is told as compiled");
}

/// What the engine compiled of the two atoms of `testdata/two-atoms.webc`, in the bytes of the tests.
const FIRST_COMPILED: &[u8] = b"what the engine compiled of the first atom";
const SECOND_COMPILED: &[u8] = b"what the engine compiled of the second atom";

/// The package of two atoms, and a store that has the compiled module of the atoms in `with`.
fn pair(name: &str, with: &[&str]) -> Fixture {
    let webc = fs::read(two_atoms()).unwrap();
    let modules: Vec<(&str, &[u8])> = [("first", FIRST_SHA384, FIRST_COMPILED), ("second", SECOND_SHA384, SECOND_COMPILED)]
        .into_iter()
        .filter(|(atom, ..)| with.contains(atom))
        .map(|(_, digest, compiled)| (digest, compiled))
        .collect();
    Fixture::package(name, &webc, &modules)
}

fn x86() -> Machine {
    Machine::new(X86, &flags(V3)).unwrap()
}

fn placed(atom: &str) -> String {
    format!("pair:{atom}: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer")
}

fn none(atom: &str) -> String {
    format!("pair:{atom}: the store has no compiled module for {X86}: the engine compiles it when it first starts")
}

#[test]
fn a_package_gets_the_compiled_module_of_each_atom_the_store_has_and_the_others_are_said() {
    let fixture = pair("atoms", &["first"]);
    let (done, said) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(fs::read(fixture.file_of(FIRST_KEY)).unwrap(), FIRST_COMPILED);
    assert!(!fixture.file_of(SECOND_KEY).exists());
    assert_eq!(said, [placed("first"), none("second")]);
    // the atoms are kept next to the file, and no program is asked for the sha256 of a package
    assert!(fixture.store.root.join("tools/atoms").join(fixture.used.file_name()).is_file());
    assert!(!fixture.store.root.join("tools/sha256").exists());
    // no temporary file is left in the folder of the engine
    assert_eq!(fs::read_dir(fixture.file_of(FIRST_KEY).parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn both_atoms_are_put_when_the_store_has_both() {
    let fixture = pair("both", &["first", "second"]);
    let (done, said) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(fs::read(fixture.file_of(FIRST_KEY)).unwrap(), FIRST_COMPILED);
    assert_eq!(fs::read(fixture.file_of(SECOND_KEY)).unwrap(), SECOND_COMPILED);
    assert_eq!(said, [placed("first"), placed("second")]);
}

#[test]
fn a_file_that_is_there_stays_for_an_atom_and_is_said() {
    let fixture = pair("atom-stays", &["first", "second"]);
    fs::create_dir_all(fixture.file_of(FIRST_KEY).parent().unwrap()).unwrap();
    fs::write(fixture.file_of(FIRST_KEY), b"the engine's own compile").unwrap();
    let (done, said) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(fs::read(fixture.file_of(FIRST_KEY)).unwrap(), b"the engine's own compile");
    assert_eq!(fs::read(fixture.file_of(SECOND_KEY)).unwrap(), SECOND_COMPILED);
    assert_eq!(said, ["pair:first: the cache of Wasmer has it".to_string(), placed("second")]);
    // the next start has both files and asks nobody
    let nobody = Setup { own: None, master: None, ..fixture.setup(true) };
    let (done, said) = fixture.put(&nobody, &x86());
    done.unwrap();
    assert_eq!(said, ["pair:first: the cache of Wasmer has it", "pair:second: the cache of Wasmer has it"]);
}

#[test]
fn the_atoms_of_a_package_are_read_once_and_the_lines_stay_the_same() {
    let fixture = pair("once", &[]);
    let (done, first) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(first, [format!("pair: the store has no compiled module for {X86}, for 2 of its 2 programs: the engine compiles each when it first starts")]);
    // the file of the package is not read a second time
    fs::write(tool_use::blob(&fixture.store, &fixture.used), b"not a package any more").unwrap();
    let (done, second) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(second, first);
}

#[test]
fn a_program_is_told_as_compiled_when_the_engine_compiled_it_and_one_that_the_job_did_not_start_is_not() {
    let fixture = pair("after", &[]);
    let (done, said, modules) = fixture.put_keeping(&fixture.setup(true), &x86());
    done.unwrap();
    assert!(!said.iter().any(|line| line.contains(COMPILED)), "nothing is compiled before the job: {said:?}");
    assert!(modules.after(&own(&fixture.store)).is_empty(), "the job started no program of the package");
    // the job starts the second one, and the engine writes its file
    let of_the_job = module_file(&own(&fixture.store).join("cache"), SECOND_KEY);
    for file in [of_the_job, fixture.file_of(SECOND_KEY)] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"the engine's own compile").unwrap();
    }
    assert_eq!(modules.after(&own(&fixture.store)), ["pair:second: the engine compiled it"]);
    // in the next job it is there, and nothing is compiled
    let (done, said, modules) = fixture.put_keeping(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(said, ["pair:second: the cache of Wasmer has it".to_string(), none("first")]);
    assert!(modules.after(&own(&fixture.store)).is_empty());
}

#[test]
fn a_package_that_cannot_be_read_is_said_and_the_job_goes_on() {
    let fixture = Fixture::package("unreadable", b"this is not a package", &[]);
    let (done, said) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(said, ["pair: no compiled module is looked up: the file is not a package (webc)"]);
    assert!(!fixture.store.root.join("tools/atoms").exists());
}

#[test]
fn two_atoms_of_one_module_are_put_once() {
    let module = b"\0asm the same module twice".to_vec();
    let webc = package_of(&[("a", module.clone()), ("b", module.clone())]);
    let digest = replicate::sha384(|sink| sink.write_all(&module).map_err(|e| e.to_string())).unwrap();
    let key = azul_crypto::vectors::encode_hex(&azul_crypto::compat::sha256(&module)).to_ascii_uppercase();
    let fixture = Fixture::package("twin", &webc, &[(digest.as_str(), ARTIFACT)]);
    let (done, said) = fixture.put(&fixture.setup(true), &x86());
    done.unwrap();
    assert_eq!(fs::read(fixture.file_of(&key)).unwrap(), ARTIFACT);
    assert_eq!(said, [placed("a"), "pair:b: the cache of Wasmer has it".to_string()]);
    assert_eq!(fs::read_dir(fixture.file_of(&key).parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn a_store_of_the_users_that_fails_is_an_error_for_an_atom_too() {
    let fixture = pair("atom-fails", &["first"]);
    let blob = fixture.shelf.join("blobs").join(fixture.artifact_digest.replace(':', "-"));
    fs::write(blob, b"not what the engine compiled").unwrap();
    let why = fixture.put(&fixture.setup(true), &x86()).0.unwrap_err();
    assert!(why.starts_with("pair:first: the compiled module: "), "{why}");
    assert!(!fixture.file_of(FIRST_KEY).exists());
}

fn module_line(cpu: &str, artifact: &str) -> ModuleLine {
    ModuleLine {
        module: MODULE_SHA384.to_string(),
        engine: WASMER_VERSION.to_string(),
        patch_set: patch_set(),
        compiler: "llvm-23.1.8".to_string(),
        settings: SETTINGS.to_string(),
        target: X86.to_string(),
        cpu: cpu.to_string(),
        artifact: artifact.to_string(),
    }
}

/// The master of the fixture as a master that is judged: a list of serial 7 with these lines, issued at 100, kept beside the cache.
fn judged(fixture: &Fixture, release: &Signing, lines: Vec<ModuleLine>, now_s: u64) -> (Setup, Guard) {
    let setup = fixture.setup(false);
    keep_signed(&setup.cache, release, &List { serial: 7, issued_s: 100, tools: Vec::new(), modules: lines }).unwrap();
    let guard = Guard::kept(&setup.cache, Ok(release.verify_keys()), now_s, 30);
    (setup, guard)
}

#[test]
fn a_module_that_the_signed_list_names_is_placed_from_the_master() {
    let fixture = Fixture::new("listed", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let (setup, guard) = judged(&fixture, &release, vec![module_line("x86-64-v3", &fixture.artifact_digest)], 200);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    // the artifact is copied from the master into the store of this machine, then placed
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("copied artifact "), "{said:?}");
    assert_eq!(said[1], format!("program: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer"));
    assert_eq!(fs::read(fixture.file()).unwrap(), ARTIFACT);
}

#[test]
fn a_module_that_the_list_lacks_is_compiled_here_and_the_cache_of_wasmer_stays_empty() {
    let fixture = Fixture::new("lacking", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    // the list names the module for the lower baseline only
    let (setup, guard) = judged(&fixture, &release, vec![module_line("x86-64-v2", &fixture.artifact_digest)], 200);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, [format!("program: no compiled module (the signed list (serial 7) lacks a compiled module for {X86}, cpu x86-64-v3): the engine compiles it when it first starts")]);
    println!("diagnostic: {}", said[0]);
    assert!(!fixture.file().exists(), "the cache of Wasmer holds a file");
    assert!(!setup.cache.exists(), "the row was copied into the cache of tools");
}

#[test]
fn the_master_is_not_asked_for_a_module_of_which_the_list_names_none() {
    let fixture = Fixture::new("none-named", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let of_another = ModuleLine { module: format!("sha384:{}", "cd".repeat(48)), ..module_line("x86-64-v3", &fixture.artifact_digest) };
    let (mut setup, guard) = judged(&fixture, &release, vec![of_another], 200);
    let none = ["program: the signed list names no compiled module: the engine compiles it when it first starts"];
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, none);
    // a master that does not answer would be said
    setup.master = Some(Location::Web("http://127.0.0.1:1/v1".to_string()));
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, none);
    let (_, guard) = judged(&fixture, &release, vec![module_line("x86-64-v3", &fixture.artifact_digest)], 200);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert!(said[0].starts_with("program: no compiled module ("), "{said:?}");
}

#[test]
fn a_row_with_another_digest_than_its_line_is_refused_with_the_digest_of_the_row() {
    let fixture = Fixture::new("digest", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let other = format!("sha384:{}", "ab".repeat(48));
    let (setup, guard) = judged(&fixture, &release, vec![module_line("x86-64-v3", &other)], 200);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    let short: String = fixture.artifact_digest.chars().take(15).collect();
    assert_eq!(said, [format!("program: no compiled module (the store row {short} is absent from the signed list (serial 7)): the engine compiles it when it first starts")]);
    println!("diagnostic: {}", said[0]);
    assert!(!fixture.file().exists());
}

#[test]
fn an_unverified_list_leaves_every_module_to_the_local_compile() {
    let fixture = Fixture::new("unverified", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let setup = fixture.setup(false);
    // an empty folder
    let guard = Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, ["program: no compiled module (the signed list of the tool store is absent from this machine): the engine compiles it when it first starts"]);
    // a list that another key signed
    let other = Signing::generate().unwrap();
    keep_signed(&setup.cache, &other, &List { serial: 7, issued_s: 100, tools: Vec::new(), modules: vec![module_line("x86-64-v3", &fixture.artifact_digest)] }).unwrap();
    let guard = Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert!(said[0].starts_with("program: no compiled module (the kept list is refused: "), "{said:?}");
    assert!(!fixture.file().exists());
}

#[test]
fn a_node_folder_that_holds_a_secrets_store_compiles_locally_until_a_list_verifies() {
    let fixture = Fixture::new("secrets", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let setup = fixture.setup(false);
    // the node folder is the folder of the tool database: the secrets store of the node lies beside it
    let node = setup.cache.parent().unwrap().to_path_buf();
    fs::create_dir_all(&node).unwrap();
    fs::write(node.join("secrets.sqlite.db"), b"a secrets store").unwrap();
    let guard = Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.modules_off().is_some(), "the effective setting is local until a list verified");
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    println!("diagnostic: {}", said[0]);
    assert_eq!(said, ["program: no compiled module (the signed list of the tool store is absent from this machine): the engine compiles it when it first starts"]);
    assert!(!fixture.file().exists());
    // the first list that verifies moves the machine to signed modules
    keep_signed(&setup.cache, &release, &List { serial: 7, issued_s: 100, tools: Vec::new(), modules: vec![module_line("x86-64-v3", &fixture.artifact_digest)] }).unwrap();
    let guard = Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.modules_off().is_none());
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("copied artifact "), "{said:?}");
    assert_eq!(said[1], format!("program: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer"));
    assert_eq!(fs::read(fixture.file()).unwrap(), ARTIFACT);
}

#[test]
fn a_list_issued_over_the_days_ago_gives_its_modules_up() {
    let fixture = Fixture::new("stale", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let release = Signing::generate().unwrap();
    let (setup, guard) = judged(&fixture, &release, vec![module_line("x86-64-v3", &fixture.artifact_digest)], 100 + 31 * 86_400);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, ["program: no compiled module (the signed list (serial 7) was issued 31 days ago, and a list of 30 days is used for modules): the engine compiles it when it first starts"]);
    assert!(!fixture.file().exists());
}

#[test]
fn a_store_of_the_users_own_is_believed_whatever_the_list_says() {
    let fixture = Fixture::new("own-believed", &[(X86, "x86-64-v3", "llvm-23.1.8")]);
    let machine = Machine::new(X86, &flags(V3)).unwrap();
    let setup = fixture.setup(true);
    let guard = replicate::guard_of(&setup, 30);
    let (done, said) = fixture.put_judged(&setup, &machine, &guard);
    done.unwrap();
    assert_eq!(said, [format!("program: the compiled module for {X86} (x86-64-v3) is in the cache of Wasmer")]);
}
