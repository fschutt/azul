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
/// engine (the version of the header of its artifacts is in it) and is spelled here and nowhere else.
const CACHE_SUBDIR: &str = "cranelift-opts-rkyv-v25";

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
fn module_sha256(store: &Store, used: &Used) -> Result<String, String> {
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
    let part = kept.with_extension(format!("{}.part", std::process::id()));
    fs::write(&part, format!("{found}\n")).map_err(failed)?;
    fs::rename(&part, &kept).map_err(failed)?;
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
/// `label` stands before what is said of it.
fn put_module(on: &Place, label: &str, sha256: &str, digest: &str, say: &mut dyn FnMut(String), kept: &mut Vec<Kept>) -> Result<(), String> {
    let to = module_file(on.cache, sha256);
    if to.exists() {
        say(format!("{label}: the cache of Wasmer has it"));
        return Ok(());
    }
    if let Some(why) = on.guard.modules_off() {
        say(format!("{label}: no compiled module ({why}): it is compiled here"));
        return Ok(());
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
                artifact_guard::place_kept(&found.file, &to, label)?.map(|one| kept.push(one)).is_some()
            } else {
                place(&found.file, &to)?
            };
            if put {
                say(format!("{label}: the compiled module for {} ({}) is in the cache of Wasmer", on.machine.target, found.cpu));
            }
            Ok(())
        }
        Ok(None) => {
            say(format!("{label}: the store has no compiled module for {}: it is compiled here", on.machine.target));
            Ok(())
        }
        // a store of the user's own that fails is an error, the master that cannot be reached is said and the module compiled
        Err(why) if on.setup.own.is_some() => Err(format!("{label}: the compiled module: {why}")),
        Err(why) => {
            say(format!("{label}: no compiled module ({why}): it is compiled here"));
            Ok(())
        }
    }
}

/// Each atom of a package, labelled `<tool>:<atom>`. A package that cannot be read is said, and its modules are compiled here.
fn put_package(on: &Place, used: &Used, say: &mut dyn FnMut(String), kept: &mut Vec<Kept>) -> Result<(), String> {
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
    for atom in &package.atoms {
        put_module(on, &label(&atom.name), &atom.key, &atom.digest, say, kept)?;
    }
    Ok(())
}

fn put_in(on: &Place, used: &Used, say: &mut dyn FnMut(String), kept: &mut Vec<Kept>) -> Result<(), String> {
    if used.package {
        return put_package(on, used, say, kept);
    }
    let sha256 = module_sha256(on.store, used)?;
    put_module(on, &used.name, &sha256, &used.digest, say, kept)
}

/// Puts the compiled module of a program of the tool store into the cache of the Wasmer at `wasmer`, if the store has one
/// for this machine and this engine, and none is there yet. The file of the engine is looked up by the digest of the
/// module, the patch set of the engine, the compiler family, the settings, the target and the CPU baseline of this machine.
/// A program that is a package is looked up atom by atom. The folder is the one of Cranelift, so a job that runs on another
/// engine gets none. Each thing said is one line for the log of the job. The files that an engine of [`Runtime::keeps_stored`]
/// was given are returned, to be checked when the job has ended.
pub fn put(store: &Store, runtime: &dyn Runtime, engine: Engine, used: &Used, say: &mut dyn FnMut(String)) -> Result<Vec<Kept>, String> {
    if engine != Engine::Cranelift {
        say(format!(
            "{}: no compiled module is looked up: the modules of the store are those of Cranelift, and this job runs on {}",
            used.name,
            engine.name()
        ));
        return Ok(Vec::new());
    }
    let Some(patch_set) = runtime.patch_set(store) else {
        say(format!(
            "{}: no compiled module is looked up: this Wasmer is not a build of the tool store with the digests of its patches",
            used.name
        ));
        return Ok(Vec::new());
    };
    let Some(cache) = runtime.cache_dir().or_else(|| cache_dir(&|name| std::env::var(name).ok())) else {
        say(format!("{}: no compiled module is looked up: there is no cache folder of Wasmer (set WASMER_CACHE_DIR)", used.name));
        return Ok(Vec::new());
    };
    let Some(machine) = Machine::here() else {
        say(format!("{}: no compiled module is looked up: this system has none", used.name));
        return Ok(Vec::new());
    };
    let setup = Setup::from_env()?;
    let chosen = settings::load(store);
    if chosen.tools_modules == Some(ModuleSource::Local) {
        say(format!("{}: compiled-modules is local: the module is compiled here", used.name));
        return Ok(Vec::new());
    }
    replicate::refresh_list(&setup, say);
    let guard = replicate::guard_of(&setup, chosen.tools_list_days.unwrap_or(tools_list::LIST_DAYS));
    let mut kept = Vec::new();
    let on = Place { store, setup: &setup, machine: &machine, cache: &cache, patch_set: &patch_set, keep: runtime.keeps_stored(), guard: &guard };
    put_in(&on, used, say, &mut kept)?;
    Ok(kept)
}

#[cfg(test)]
#[path = "compiled_test.rs"]
mod tests;
