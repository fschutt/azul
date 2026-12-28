//! The compiled module of a program of the tool store, put where Wasmer looks for it before a job starts, so that this
//! machine does not compile the module itself.
//!
//! The store holds the module as the engine compiled it, for a target and a CPU baseline (`artifact.rs`). Wasmer keeps a
//! compiled module in `<cache dir>/compiled/<folder of the engine>/<SHA256>.bin`, named by the sha256 of the plain bytes of
//! the module in upper case. A file that is there is loaded as it is. A file that cannot be loaded, for example because the
//! CPU lacks a feature the artifact was compiled for, is replaced by the engine with its own compile of the module (run
//! 49296382484). So a wrong file costs the artifact and not the run, and nothing in the output says so.
//!
//! A program that is one module has one such file. A package has one for each of its atoms (`atoms.rs`): Wasmer names the file
//! of an atom by the signature that the manifest gives it, and the store keys the compiled module by the sha384 of the atom.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    artifact::{Compiler, Machine, Want, COMPILER_FAMILY, SETTINGS},
    artifact_guard::{self, Kept},
    atoms,
    bundled::Bundled,
    engine::Runtime,
    job::{Engine, Store},
    mesh::settings::{self, ModuleSource},
    replicate::{self, Setup},
    runtime::{self, WASMER_VERSION},
    tool_use::{self, Used},
    tools_list::{self, Guard},
};

/// The folder below `compiled/` in which the Cranelift engine of this Wasmer looks for a module. It is fixed for a pinned
/// engine (the version of the header of its artifacts and the calls that unwind the stack, for fork, are in it) and is spelled here
/// and nowhere else.
const CACHE_SUBDIR: &str = "cranelift-opts-unwind644e69365d6edcac-rkyv-v27";

/// The end of the line about a module that the engine compiled while the job ran. The summary of a run counts these lines (`ci_cache.rs`).
pub const COMPILED: &str = "the engine compiled it";

/// Whether the engine finds a module compiled.
enum Found {
    Yes,
    /// Why neither its cache nor the store has it.
    No(String),
}

/// A module that was not there compiled before the job: its name for the log, and the file that the engine writes when it compiles it.
struct Open {
    label: String,
    file: PathBuf,
}

/// The modules of a job, to be looked at again when it has ended.
#[derive(Default)]
pub struct Modules {
    /// The files of the store that an engine of [`Runtime::keeps_stored`] was given.
    kept: Vec<Kept>,
    open: Vec<Open>,
}

impl Modules {
    /// What became of them, one line each for the log of the job: the engine compiles a module when a program of it first starts, and a tool can
    /// have a hundred programs that the job never starts.
    /// `own` is the folder of the engine of the job, where its modules went.
    pub fn after(&self, own: &Path) -> Vec<String> {
        let own = own.join(crate::engine_lock::OWN_FOLDERS[0].1).join("compiled").join(CACHE_SUBDIR);
        let is_there = |file: &Path| file.file_name().is_some_and(|name| own.join(name).exists());
        let compiled = self.open.iter().filter(|open| is_there(&open.file)).map(|open| format!("{}: {COMPILED}", open.label));
        compiled.chain(self.kept.iter().flat_map(Kept::check)).collect()
    }
}

/// The cache folder of Wasmer: `WASMER_CACHE_DIR`, else `cache` in `WASMER_DIR`, else `wasmer-cache` in the node folder when
/// `AZCI_HOME` is set, else `~/.wasmer/cache`.
pub(crate) fn cache_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| var(name).filter(|value| !value.is_empty());
    if let Some(folder) = set("WASMER_CACHE_DIR") {
        return Some(PathBuf::from(folder));
    }
    if let Some(folder) = set("WASMER_DIR") {
        return Some(PathBuf::from(folder).join("cache"));
    }
    if let Some(folder) = crate::nodehome::wasmer_cache_in(var) {
        return Some(folder);
    }
    set("HOME").map(|home| PathBuf::from(home).join(".wasmer").join("cache"))
}

/// The file of the engine for the module with this sha256 (64 hex digits).
fn module_file(cache: &Path, sha256: &str) -> PathBuf {
    cache.join("compiled").join(CACHE_SUBDIR).join(format!("{}.bin", sha256.to_ascii_uppercase()))
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// The sha256 of the plain bytes of the module of a tool, upper case. The program that makes it runs once for a file: the
/// answer is kept next to the file under its sha384, which names the bytes.
pub fn module_sha256(store: &Store, used: &Used) -> Result<String, String> {
    let kept = store.root.join("tools").join("sha256").join(used.file_name());
    if let Some(found) = fs::read_to_string(&kept).ok().map(|text| text.trim().to_string()).filter(|text| is_sha256(text)) {
        return Ok(found.to_ascii_uppercase());
    }
    let found = runtime::sha256(&tool_use::blob(store, used))?.to_ascii_uppercase();
    if !is_sha256(&found) {
        return Err(format!("the sha256 of the module of {} is not 64 hex digits", used.name));
    }
    let failed = |e: std::io::Error| format!("{}: {e}", kept.display());
    fs::create_dir_all(kept.parent().ok_or("no folder")?).map_err(failed)?;
    crate::fsio::write_whole(&kept, format!("{found}\n"))?;
    Ok(found)
}

/// Moves the plain bytes of an artifact to the place of the engine, through a temporary file of the same folder and a
/// rename, as the engine does it. A file that is there stays. True when the file was put.
fn place(artifact: &Path, to: &Path) -> Result<bool, String> {
    if to.exists() {
        return Ok(false);
    }
    let failed = |e: std::io::Error| format!("{}: {e}", to.display());
    fs::create_dir_all(to.parent().ok_or("no folder")?).map_err(failed)?;
    let part = to.with_extension(format!("bin.{}.part", std::process::id()));
    if fs::rename(artifact, &part).is_err() {
        // another file system: copy, and let the first copy go
        fs::copy(artifact, &part).map_err(failed)?;
        let _ = fs::remove_file(artifact);
    }
    fs::rename(&part, to).map_err(failed)?;
    Ok(true)
}

/// What a start of Wasmer for `used` needs of the store, the machine and the folders. Apart from [`put`] so that a test can
/// name a machine, a patch set and a cache folder.
struct Place<'a> {
    store: &'a Store,
    setup: &'a Setup,
    machine: &'a Machine,
    cache: &'a Path,
    patch_set: &'a str,
    /// The engine never works on the stored file: it gets a link to it, and the stored file is checked afterwards
    /// (`artifact_guard`). The binary engine takes the file itself.
    keep: bool,
    /// The signed list that a module of the store has to be named by.
    guard: &'a Guard,
}

/// One module: the file of the engine is named by `sha256` and the store keys the compiled module by `digest` (`sha384:`).
/// `label` stands before what is said of it. The caller says why there is none.
fn put_module(on: &Place, label: &str, sha256: &str, digest: &str, say: &mut dyn FnMut(String), modules: &mut Modules) -> Result<Found, String> {
    let to = module_file(on.cache, sha256);
    if to.exists() {
        say(format!("{label}: the cache of Wasmer has it"));
        return Ok(Found::Yes);
    }
    let found = bring_module(on, label, &to, digest, say, &mut modules.kept)?;
    if let Found::No(_) = &found {
        modules.open.push(Open { label: label.to_string(), file: to });
    }
    Ok(found)
}

/// Asks the store for the module that the cache of the engine lacks, and puts it `to` where the engine looks.
fn bring_module(on: &Place, label: &str, to: &Path, digest: &str, say: &mut dyn FnMut(String), kept: &mut Vec<Kept>) -> Result<Found, String> {
    if let Some(why) = on.guard.modules_off() {
        return Ok(Found::No(format!("no compiled module ({why})")));
    }
    if on.guard.names_no_module_of(digest) {
        return Ok(Found::No("the signed list names no compiled module".to_string()));
    }
    let want = Want {
        module: digest,
        engine: WASMER_VERSION,
        patch_set: on.patch_set,
        compiler: Compiler::Newest(COMPILER_FAMILY),
        settings: SETTINGS,
    };
    let folder = on.store.root.join("artifacts");
    let brought = replicate::bring_artifact_with(on.setup, &Bundled, &want, on.machine, &folder, on.guard, &mut |line| say(line));
    match brought {
        Ok(Some(found)) => {
            let put = if on.keep {
                artifact_guard::place_kept(&found.file, to, label)?.map(|one| kept.push(one)).is_some()
            } else {
                place(&found.file, to)?
            };
            if put {
                say(format!("{label}: the compiled module for {} ({}) is in the cache of Wasmer", on.machine.target, found.cpu));
            }
            Ok(Found::Yes)
        }
        Ok(None) => Ok(Found::No(format!("the store has no compiled module for {}", on.machine.target))),
        // a store of the user's own that fails is an error, the master that cannot be reached is said and the module compiled
        Err(why) if on.setup.own.is_some() => Err(format!("{label}: the compiled module: {why}")),
        Err(why) => Ok(Found::No(format!("no compiled module ({why})"))),
    }
}

/// The line about a program without a compiled module.
fn not_yet(label: &str, why: &str) -> String {
    format!("{label}: {why}: the engine compiles it when it first starts")
}

/// Each atom of a package, labelled `<tool>:<atom>`. A package that cannot be read is said, and the engine compiles its modules. The atoms without a
/// compiled module are one line for each reason.
fn put_package(on: &Place, used: &Used, say: &mut dyn FnMut(String), modules: &mut Modules) -> Result<(), String> {
    let package = match atoms::of(on.store, used) {
        Ok(package) => package,
        Err(why) => {
            say(format!("{}: no compiled module is looked up: {why}", used.name));
            return Ok(());
        }
    };
    let label = |atom: &str| if atom.is_empty() { used.name.clone() } else { format!("{}:{atom}", used.name) };
    for (atom, why) in &package.left_out {
        say(format!("{}: {why}", label(atom)));
    }
    let mut without: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for atom in &package.atoms {
        let label = label(&atom.name);
        match put_module(on, &label, &atom.key, &atom.digest, say, modules)? {
            Found::Yes => {}
            Found::No(why) => without.entry(why).or_default().push(label),
        }
    }
    for (why, labels) in &without {
        say(match labels.as_slice() {
            [one] => not_yet(one, why),
            many => format!("{}: {why}, for {} of its {} programs: the engine compiles each when it first starts", used.name, many.len(), package.atoms.len()),
        });
    }
    Ok(())
}

fn put_in(on: &Place, used: &Used, say: &mut dyn FnMut(String), modules: &mut Modules) -> Result<(), String> {
    if used.package {
        return put_package(on, used, say, modules);
    }
    let sha256 = module_sha256(on.store, used)?;
    match put_module(on, &used.name, &sha256, &used.digest, say, modules)? {
        Found::Yes => {}
        Found::No(why) => say(not_yet(&used.name, &why)),
    }
    Ok(())
}

/// Puts the compiled module of a program of the tool store into the cache of the Wasmer at `wasmer`, if the store has one
/// for this machine and this engine, and none is there yet. The file of the engine is looked up by the digest of the
/// module, the patch set of the engine, the compiler family, the settings, the target and the CPU baseline of this machine.
/// A program that is a package is looked up atom by atom. The folder is the one of Cranelift, so a job that runs on another
/// engine gets none. Each thing said is one line for the log of the job. `modules` gets what is looked at again when the job has ended.
pub fn put(store: &Store, runtime: &dyn Runtime, engine: Engine, used: &Used, modules: &mut Modules, say: &mut dyn FnMut(String)) -> Result<(), String> {
    if engine != Engine::Cranelift {
        say(format!(
            "{}: no compiled module is looked up: the modules of the store are those of Cranelift, and this job runs on {}",
            used.name,
            engine.name()
        ));
        return Ok(());
    }
    let Some(patch_set) = runtime.patch_set(store) else {
        say(format!(
            "{}: no compiled module is looked up: this Wasmer is not a build of the tool store with the digests of its patches",
            used.name
        ));
        return Ok(());
    };
    let Some(cache) = runtime.cache_dir().or_else(|| cache_dir(&|name| std::env::var(name).ok())) else {
        say(format!("{}: no compiled module is looked up: there is no cache folder of Wasmer (set WASMER_CACHE_DIR)", used.name));
        return Ok(());
    };
    let Some(machine) = Machine::here() else {
        say(format!("{}: no compiled module is looked up: this system has none", used.name));
        return Ok(());
    };
    let setup = Setup::from_env()?;
    let chosen = settings::load(store);
    if chosen.tools_modules == Some(ModuleSource::Local) {
        say(format!("{}: no compiled module is looked up: compiled-modules is local", used.name));
        return Ok(());
    }
    replicate::refresh_list(&setup, say);
    let guard = replicate::guard_by(&setup, tools_list::Rules::of(&chosen));
    let on = Place { store, setup: &setup, machine: &machine, cache: &cache, patch_set: &patch_set, keep: runtime.keeps_stored(), guard: &guard };
    put_in(&on, used, say, modules)
}

#[cfg(test)]
#[path = "compiled_test.rs"]
mod tests;
