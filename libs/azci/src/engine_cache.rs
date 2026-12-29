//! The folder in which the engine of a job keeps its compiled modules.
//!
//! The engine runs what it finds in its cache without a check, so whoever writes there decides what later jobs run. One folder of the machine is
//! shared by all jobs, and the engine of a job only reads it. The job has a folder of its own beside its files, with links to the shared modules: a
//! module that is not there is compiled into the folder of the job, where only the next steps of the same job find it.
//!
//! What the shared folder gets comes from azci itself: a module of the signed list ([`crate::compiled`]), and what an engine compiled that had only
//! signed files in front of it: the warm-up of the base, and [`fill`], which compiles the programs of the tool store that a job before had to compile for
//! itself. Both write into a folder of their own, and azci moves the files.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
};

use azul_crypto::hash::HashRole;

use crate::{
    artifact::Machine,
    atoms, compiled,
    engine::Runtime,
    engine_embedded::cache_name,
    engine_lock::{Kept, Lock, Reach, OWN_FOLDERS},
    fsio::io_error,
    job::{Engine, Store},
    tool_use::{self, Used},
};

static MODULES: &str = "compiled";

/// The shared folder of an engine. It lies in the data folder of azci, where the engine of a job only reads, and has the name of the engine: a module that
/// another build compiled is not found in it. The folder of the person's own Wasmer (`~/.wasmer/cache`, `WASMER_CACHE_DIR`) is not taken, because each program
/// of the person writes there, and the engine runs a compiled module as it finds it.
pub fn shared(store: &Store, engine: &dyn Runtime) -> Result<PathBuf, String> {
    let name = match engine.patch_set(store) {
        Some(patches) => {
            let baseline = Machine::here().and_then(|machine| machine.baselines.first().copied()).unwrap_or("base");
            format!("{}-{}", cache_name(&patches, baseline), if engine.keeps_stored() { "inside" } else { "binary" })
        }
        // an engine that a person names (`AZCI_WASMER`): the same file gets the same folder
        None => {
            let program = engine.program();
            let meta = fs::metadata(program).map_err(|e| io_error(program, &e))?;
            let made = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
            let id = crate::cache::id_of(HashRole::Id, &[program.as_os_str().as_encoded_bytes(), format!(" {} {made}", meta.len()).as_bytes()]);
            format!("named-{}", crate::textfmt::head(id.rsplit('-').next().unwrap_or(&id), 12))
        }
    };
    Ok(store.root.join("engine").join("modules").join(name))
}

/// The files of a cache: the folder of the compiler, the name, the path.
fn modules_in(cache: &Path) -> io::Result<Vec<(String, String, fs::DirEntry)>> {
    let list = |folder: &Path| -> io::Result<Vec<fs::DirEntry>> {
        match fs::read_dir(folder) {
            Ok(entries) => entries.collect(),
            Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(why) => Err(why),
        }
    };
    let mut found = Vec::new();
    for compiler in list(&cache.join(MODULES))? {
        // a link is no folder here
        if !compiler.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = compiler.file_name().into_string() else { continue };
        for module in list(&compiler.path())? {
            if let Some(file) = module.file_name().to_str().filter(|file| is_module(file)) {
                found.push((name.clone(), file.to_string(), module));
            }
        }
    }
    Ok(found)
}

/// `<sha256 in upper case>.bin`.
fn is_module(file: &str) -> bool {
    file.strip_suffix(".bin").is_some_and(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)))
}

/// Makes the folder `own` of a job, or takes it as the steps before left it, and links the modules of `shared` that it lacks.
pub fn open(own: &Path, shared: &Path) -> Result<(), String> {
    for (_, folder) in OWN_FOLDERS {
        let folder = own.join(folder);
        crate::private::make_folder(&folder).map_err(|e| io_error(&folder, &e))?;
    }
    // an earlier step may have put a link here, for example `cache -> ~/.ssh`: azci refuses it instead of writing through it
    let modules = own.join(OWN_FOLDERS[0].1).join(MODULES);
    let mut folders: Vec<PathBuf> = OWN_FOLDERS.iter().map(|(_, folder)| own.join(folder)).chain([modules.clone()]).collect();
    match fs::read_dir(&modules) {
        Ok(entries) => folders.extend(entries.collect::<io::Result<Vec<_>>>().map_err(|e| io_error(&modules, &e))?.iter().map(fs::DirEntry::path)),
        Err(why) if why.kind() == io::ErrorKind::NotFound => {}
        Err(why) => return Err(io_error(&modules, &why)),
    }
    if let Some(odd) = folders.iter().find(|folder| fs::symlink_metadata(folder).is_ok_and(|meta| !meta.is_dir())) {
        return Err(format!("{}: a step put something else in the place of this folder", odd.display()));
    }
    let failed = |e: io::Error| io_error(shared, &e);
    let shared = match shared.canonicalize() {
        Ok(shared) => shared,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(why) => return Err(failed(why)),
    };
    for (compiler, file, module) in modules_in(&shared).map_err(failed)? {
        let folder = own.join(OWN_FOLDERS[0].1).join(MODULES).join(compiler);
        link(&module.path(), &folder.join(file)).map_err(|e| io_error(&folder, &e))?;
    }
    Ok(())
}

fn link(module: &Path, at: &Path) -> io::Result<()> {
    let folder = at.parent().ok_or(io::ErrorKind::InvalidInput)?;
    match make_link(module, at) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => {
            crate::private::make_folder(folder)?;
            make_link(module, at)
        }
        done => done,
    }
    .or_else(|why| if why.kind() == io::ErrorKind::AlreadyExists { Ok(()) } else { Err(why) })
}

#[cfg(unix)]
fn make_link(module: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(module, at)
}

#[cfg(not(unix))]
fn make_link(module: &Path, at: &Path) -> io::Result<()> {
    fs::copy(module, at).map(|_| ())
}

/// Moves the modules that an engine compiled into `own` to the shared folder. Only for an engine that compiled signed tools: the
/// output of an engine that ran the code of a job stays in the folder of that job.
pub fn adopt(own: &Path, shared: &Path) -> Result<(), String> {
    let cache = own.join(OWN_FOLDERS[0].1);
    for (compiler, file, module) in modules_in(&cache).map_err(|e| io_error(&cache, &e))? {
        // the links of `open` stay
        if module.file_type().is_ok_and(|kind| kind.is_file()) {
            place(&module.path(), &shared.join(MODULES).join(compiler).join(file))?;
        }
    }
    Ok(())
}

fn place(module: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Ok(());
    }
    let failed = |e: io::Error| io_error(to, &e);
    fs::create_dir_all(to.parent().ok_or("no folder")?).map_err(failed)?;
    let part = to.with_extension(format!("bin.{}.part", std::process::id()));
    if fs::rename(module, &part).is_err() {
        fs::copy(module, &part).map_err(failed)?;
    }
    fs::rename(&part, to).map_err(failed)
}

/// Where the names of the modules stand that a job compiled for itself although they are programs of the store.
fn wanted(store: &Store) -> PathBuf {
    store.root.join("engine").join("wanted")
}

/// The programs of the tools of a job: the name of the module in the cache, and its file or its package.
fn programs(store: &Store, tools: &[Used]) -> Vec<(String, Program)> {
    let mut out = Vec::new();
    for used in tools {
        if used.package {
            // drop: a package that cannot be read is said by `compiled::put`, and the job compiles it for itself
            let Ok(package) = atoms::of(store, used) else { continue };
            out.extend(package.atoms.into_iter().map(|atom| (atom.key, Program::Atom { package: used.clone(), name: atom.name })));
        } else if let Ok(key) = compiled::module_sha256(store, used) {
            out.push((key, Program::Module(tool_use::blob(store, used))));
        }
    }
    out
}

enum Program {
    Module(PathBuf),
    Atom { package: Used, name: String },
}

/// Notes which programs of the store the job had to compile, after its end. Its own results are not taken.
pub fn note(store: &Store, own: &Path, tools: &[Used]) -> Result<(), String> {
    let cache = own.join(OWN_FOLDERS[0].1);
    let new: Vec<(String, String)> = modules_in(&cache)
        .map_err(|e| io_error(&cache, &e))?
        .into_iter()
        .filter(|(_, _, module)| module.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|(compiler, file, _)| (compiler, file.trim_end_matches(".bin").to_string()))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let folder = wanted(store);
    crate::private::make_folder(&folder).map_err(|e| io_error(&folder, &e))?;
    for (key, _) in programs(store, tools) {
        if let Some((compiler, _)) = new.iter().find(|(_, there)| *there == key) {
            let file = folder.join(&key);
            crate::private::write(&file, compiler).map_err(|e| io_error(&file, &e))?;
        }
    }
    Ok(())
}

/// Compiles the programs among `tools` that a job before had to compile for itself, for all jobs. A program that does not compile stays with the jobs.
pub fn fill(store: &Store, engine: &dyn Runtime, backend: Engine, lock: Lock, tools: &[Used], say: &mut dyn FnMut(String)) {
    let folder = wanted(store);
    if backend != Engine::Cranelift || !fs::read_dir(&folder).is_ok_and(|mut names| names.next().is_some()) {
        return;
    }
    let shared = match shared(store, engine) {
        Ok(shared) => shared,
        Err(why) => return say(format!("no program is compiled for all jobs: {why}")),
    };
    for (key, program) in programs(store, tools) {
        let note = folder.join(&key);
        let Ok(compiler) = fs::read_to_string(&note) else { continue };
        // who takes the note away compiles: two steps that start together do not both do it
        if fs::remove_file(&note).is_err() {
            continue;
        }
        if let Err(why) = compile(store, engine, lock, &program, &shared.join(MODULES).join(&compiler).join(format!("{key}.bin")), &compiler) {
            say(format!("{key}: not compiled for all jobs: {why}"));
        }
    }
}

fn compile(store: &Store, engine: &dyn Runtime, lock: Lock, program: &Program, to: &Path, compiler: &str) -> Result<(), String> {
    if to.exists() {
        return Ok(());
    }
    let own = Prepared::new(store)?;
    let module = own.folder.join("program.wasm");
    let bytes = match program {
        Program::Module(file) => fs::copy(file, &module).map(|_| ()).map_err(|e| io_error(file, &e)),
        Program::Atom { package, name } => atoms::write_atom(store, package, name, &module),
    };
    bytes?;
    let made = own.folder.join("made.wasmu");
    let reach = Reach { write: vec![own.folder.clone()], kept: Kept::here(store)?, ..Reach::nothing(lock) };
    let words = ["compile", "--cranelift", "-o"].map(str::to_string).into_iter().chain([made.display().to_string(), module.display().to_string()]);
    let mut start = engine.command(&words.collect::<Vec<_>>(), &reach)?;
    let watch = crate::host_panic::Watch::new()?;
    watch.give(start.command());
    start.command().stdin(Stdio::null());
    let out = start.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    // the folder of the cache is named after the compiler and its settings: another one is not what the engine looks for
    let said = String::from_utf8_lossy(&out.stdout);
    let id = said.lines().find_map(|line| line.strip_prefix("Compiler: ")).unwrap_or_default().trim();
    if id.is_empty() || !compiler.starts_with(id) {
        return Err(format!("the engine compiled for {id:?}, and its cache is {compiler:?}"));
    }
    if !fs::symlink_metadata(&made).is_ok_and(|meta| meta.is_file()) {
        return Err("the engine made no file".to_string());
    }
    place(&made, to)
}

/// A folder of azci for one run of the engine that prepares something. It goes with this value.
pub struct Prepared {
    pub folder: PathBuf,
}

impl Prepared {
    pub fn new(store: &Store) -> Result<Prepared, String> {
        let name = crate::door_secrets::word("prepare-")?;
        let folder = store.root.join("engine").join(name.chars().take(28).collect::<String>());
        crate::private::make_folder(&folder).map_err(|e| io_error(&folder, &e))?;
        Ok(Prepared { folder })
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        // drop: a folder that is left only takes disk space
        let _ = crate::own_lane::remove_tree(&self.folder);
    }
}

#[cfg(test)]
#[path = "engine_cache_test.rs"]
mod tests;
