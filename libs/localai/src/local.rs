//! The models of this device, ready to ask: where the runtime is, which model an app uses, and a classifier and a writer that load
//! their model at the first question and let it go when the app drops them. Feature `loader`.
//!
//! What has to be on the disk, and where it comes from:
//!
//! * The runtime, one library: `libazul_localai_candle.so` (Linux, Android), `libazul_localai_candle.dylib` (macOS, iOS) or
//!   `azul_localai_candle.dll` (Windows). It is built from `libs/localai-candle` (`scripts/ci/localai_runtime.sh`) and ships
//!   with the app: in the archive of a desktop app in `runtime/` next to the program, in a macOS `.app` next to the program, in `lib/<abi>/` of
//!   an Android app, in `Frameworks/` of an iOS app. It is looked for in the variable [`RUNTIME_VAR`], in those places, in `runtime/` of the
//!   models folder and, on Android, in the library folder of the app (the loader finds it by its name).
//! * The writers (Qwen3 0.6B, 1.7B, 4B): the Download button of the On-device AI page. The files are pinned in the catalog.
//! * The Kev classifier: [`KEV_0_6B_GGUF`]. It has a Download button once `catalog::KEV_GGUF_URL` names where it is. It is made from the
//!   public adapter and the public base model by `scripts/publish_model.sh`; a file that was made or fetched by hand is installed with
//!   [`crate::fetch::CopyFetch`] into the models folder. Either way the store checks it against the catalog's pin.
//!
//! No model file is in git. Nothing here downloads anything.
//!
//! A model is loaded when the first question comes, not when the app asks for it: a mail pass with nothing for the model to decide loads
//! nothing. It is freed when the value is dropped, at the end of the pass or the notes. The runtime library stays mapped.
//!
//! The times of a model on a phone are not promised by any text of this crate.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    ask::{AiError, Classifier, Flow, GenLimits, Generated, Generator},
    catalog::{ModelSpec, KEV_0_6B, KEV_0_6B_GGUF, QWEN3_0_6B, QWEN3_1_7B, QWEN3_4B},
    limits::ram_short,
    loader::{LoadedGenerator, LoadedKev, LoaderError, Runtime},
    measured::{peak_mb, words_in, Measured},
    store::{ModelStore, Status},
};

/// The variable that names the runtime library (a path to the file), before any other place.
pub const RUNTIME_VAR: &str = "AZLIN_LOCALAI_RUNTIME";
/// The folder where the runtime is: next to the program of a Windows or Linux app, and in the models folder.
pub const RUNTIME_DIR: &str = "runtime";
/// The folder next to the executable where an iOS app keeps the libraries it ships (the system only loads code from there).
pub const FRAMEWORKS_DIR: &str = "Frameworks";
/// What an app names the library folder of an Android app in the list of places: the loader finds the file there by its name.
pub const ANDROID_LIBRARY_FOLDER: &str = "the library folder of the app";

/// The writers, the largest first: the order in which one is picked.
pub static WRITERS: [&ModelSpec; 3] = [&QWEN3_4B, &QWEN3_1_7B, &QWEN3_0_6B];

/// The file name of the runtime library on this platform.
#[must_use]
pub const fn runtime_file_name() -> &'static str {
    if cfg!(windows) {
        "azul_localai_candle.dll"
    } else if cfg!(target_vendor = "apple") {
        "libazul_localai_candle.dylib"
    } else {
        "libazul_localai_candle.so"
    }
}

/// The places the runtime is looked for, in order: the variable, the folder of the executable inside a macOS `.app`, else `runtime/` next to the
/// executable, `Frameworks/` next to the executable, `runtime/` of the models folder. (An Android app has one more place that is no file path:
/// [`ANDROID_LIBRARY_FOLDER`].)
///
/// A library that lies loose beside the program is not taken: a program that was started from the Downloads folder would run one that a web page
/// saved there. A web page cannot save into a folder of its own choice.
#[must_use]
pub fn runtime_candidates(var: Option<&str>, exe_dir: Option<&Path>, models_root: &Path) -> Vec<PathBuf> {
    let mut places = Vec::new();
    if let Some(path) = var.map(str::trim).filter(|v| !v.is_empty()) {
        places.push(PathBuf::from(path));
    }
    if let Some(dir) = exe_dir {
        let is_in_app = dir.ends_with("Contents/MacOS");
        places.push(if is_in_app { dir.to_path_buf() } else { dir.join(RUNTIME_DIR) }.join(runtime_file_name()));
        places.push(dir.join(FRAMEWORKS_DIR).join(runtime_file_name()));
    }
    places.push(models_root.join(RUNTIME_DIR).join(runtime_file_name()));
    places
}

/// The runtime library of this device: the first place of [`runtime_candidates`] that holds a file.
#[must_use]
pub fn find_runtime(models_root: &Path) -> Option<PathBuf> {
    let var = std::env::var(RUNTIME_VAR).ok();
    let exe_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    find_runtime_in(var.as_deref(), exe_dir.as_deref(), models_root)
}

/// [`find_runtime`] with the variable and the folder of the executable given.
#[must_use]
pub fn find_runtime_in(var: Option<&str>, exe_dir: Option<&Path>, models_root: &Path) -> Option<PathBuf> {
    runtime_candidates(var, exe_dir, models_root).into_iter().find(|p| p.is_file())
}

/// Opens the runtime of this device.
///
/// # Errors
///
/// [`AiError::RuntimeMissing`] with the places that were looked at when there is no runtime; [`AiError::Backend`] with why a file
/// was refused; [`AiError::NoModel`] on a processor that cannot run it.
pub fn open_runtime(models_root: &Path) -> Result<Runtime, AiError> {
    let var = std::env::var(RUNTIME_VAR).ok();
    let exe_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    open_runtime_in(var.as_deref(), exe_dir.as_deref(), models_root)
}

/// [`open_runtime`] with the variable and the folder of the executable given.
///
/// # Errors
///
/// As [`open_runtime`].
pub fn open_runtime_in(var: Option<&str>, exe_dir: Option<&Path>, models_root: &Path) -> Result<Runtime, AiError> {
    if let Some(path) = find_runtime_in(var, exe_dir, models_root) {
        return Ok(Runtime::open(&path)?);
    }
    // An Android app is no executable of its own: the library lies in the library folder of the app, where the loader finds a file by its name.
    if cfg!(target_os = "android") {
        match Runtime::open(Path::new(runtime_file_name())) {
            Ok(runtime) => return Ok(runtime),
            Err(LoaderError::Open(_)) => {}
            Err(other) => return Err(other.into()),
        }
    }
    let mut places: Vec<String> = Vec::new();
    if cfg!(target_os = "android") {
        places.push(ANDROID_LIBRARY_FOLDER.to_string());
    }
    places.extend(runtime_candidates(var, exe_dir, models_root).iter().map(|p| p.display().to_string()));
    Err(AiError::RuntimeMissing { file: runtime_file_name().to_string(), places })
}

/// What the files of a model are: not there (or half way: nothing to run), or whole.
fn present(store: &ModelStore, spec: &ModelSpec) -> bool {
    matches!(store.status(spec), Status::Installed { .. } | Status::Damaged { .. })
}

/// The writer to use: the largest installed one that fits in `free_mb` of free memory; when none fits, the smallest installed one (the
/// page has warned that it may be slow or stop, and a person who has no other writer still gets notes). `None` when no writer is there.
/// `free_mb` of `None` (the system does not say) fits everything.
#[must_use]
pub fn pick_writer(installed: impl Fn(&ModelSpec) -> bool, free_mb: Option<u64>) -> Option<&'static ModelSpec> {
    let mut there = WRITERS.iter().copied().filter(|spec| installed(spec));
    let first = there.clone().find(|spec| free_mb.is_none_or(|free| ram_short(spec.ram_mb, free).is_none()));
    first.or_else(|| there.next_back())
}

/// Whether the only Kev on this device is the ONNX file of the catalog, which no runtime of this version reads: the sentence that says so.
#[must_use]
pub fn kev_onnx_only(store: &ModelStore) -> Option<&'static str> {
    (!present(store, &KEV_0_6B_GGUF) && present(store, &KEV_0_6B)).then_some(
        "the installed Kev file is the ONNX one; this version reads the GGUF file. Delete the ONNX one on the On-device AI page",
    )
}

/// A sentence the app says in the person's language: a key of this crate's words (`words::keys`) and its named arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub key: &'static str,
    pub args: Vec<(&'static str, String)>,
}

impl Said {
    fn of(error: &AiError) -> Option<Self> {
        matches!(error, AiError::RuntimeMissing { .. }).then(|| Self { key: error.key(), args: error.args() })
    }
}

/// The Kev classifier of this device. The model is loaded at the first question.
pub struct LocalKev {
    store: ModelStore,
    loaded: Option<LoadedKev>,
    problem: Option<String>,
    said: Option<Said>,
}

impl LocalKev {
    /// The classifier, or `None` when the Kev GGUF is not installed (the words decide alone then).
    #[must_use]
    pub fn of(store: &ModelStore) -> Option<Self> {
        present(store, &KEV_0_6B_GGUF).then(|| Self { store: store.clone(), loaded: None, problem: None, said: None })
    }

    /// Whether it is still what [`LocalKev::of`] would give: the files are there.
    #[must_use]
    pub fn fits(&self, store: &ModelStore) -> bool {
        self.store.root() == store.root() && present(store, &KEV_0_6B_GGUF)
    }

    /// Whether a model is in memory and nothing went wrong with it: worth keeping for the next pass.
    #[must_use]
    pub fn is_good(&self) -> bool {
        self.loaded.is_some() && self.problem.is_none()
    }

    /// Why a question could not be asked: the sentence of the runtime or the store, when one failed.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The same reason as words of the person's language, for the failures that have them (a runtime that is not on this device).
    #[must_use]
    pub fn said(&self) -> Option<&Said> {
        self.said.as_ref()
    }

    fn load(&mut self) -> Result<&mut LoadedKev, AiError> {
        if self.loaded.is_none() {
            let loaded: Result<LoadedKev, AiError> = (|| {
                let files = self.store.files(&KEV_0_6B_GGUF).map_err(|e| AiError::Backend(format!("the Kev files are not usable: {e}")))?;
                let runtime = open_runtime(self.store.root())?;
                runtime.kev(&files.path(KEV_0_6B_GGUF.files[0].name), &files.path(KEV_0_6B_GGUF.files[1].name), KEV_0_6B_GGUF.version)
            })();
            match loaded {
                Ok(kev) => self.loaded = Some(kev),
                Err(error) => {
                    self.problem = Some(sentence(&error));
                    self.said = Said::of(&error);
                    return Err(error);
                }
            }
        }
        self.loaded.as_mut().ok_or(AiError::NoModel)
    }
}

impl Classifier for LocalKev {
    fn version(&self) -> &str {
        KEV_0_6B_GGUF.version
    }

    fn ask(&mut self, text: &str, questions: &[&str], cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError> {
        let (fresh, start) = (self.loaded.is_none(), Instant::now());
        let kev = self.load()?;
        let load = fresh.then(|| start.elapsed());
        let start = Instant::now();
        let result = kev.ask(text, questions, cancel);
        if result.is_ok() {
            measure(KEV_0_6B_GGUF.id, load, words_in(text), start.elapsed());
        }
        if let Err(AiError::Backend(why)) = &result {
            self.problem = Some(why.clone());
        }
        result
    }
}

/// The writer of this device. The model is loaded at the first text.
pub struct LocalWriter {
    store: ModelStore,
    spec: &'static ModelSpec,
    loaded: Option<LoadedGenerator>,
    problem: Option<String>,
    said: Option<Said>,
}

impl LocalWriter {
    /// The writer [`pick_writer`] picks among the installed ones, or `None` when there is none (the key sentences then).
    #[must_use]
    pub fn of(store: &ModelStore, free_mb: Option<u64>) -> Option<Self> {
        pick_writer(|spec| present(store, spec), free_mb).map(|spec| Self { store: store.clone(), spec, loaded: None, problem: None, said: None })
    }

    /// The model that was picked.
    #[must_use]
    pub fn spec(&self) -> &'static ModelSpec {
        self.spec
    }

    /// Whether it is still what [`LocalWriter::of`] would give: the memory it holds itself counts as free.
    #[must_use]
    pub fn fits(&self, store: &ModelStore, free_mb: Option<u64>) -> bool {
        let own = if self.loaded.is_some() { u64::from(self.spec.ram_mb) } else { 0 };
        self.store.root() == store.root() && pick_writer(|spec| present(store, spec), free_mb.map(|free| free + own)).is_some_and(|spec| spec.id == self.spec.id)
    }

    /// Whether a model is in memory and nothing went wrong with it: worth keeping for the next notes.
    #[must_use]
    pub fn is_good(&self) -> bool {
        self.loaded.is_some() && self.problem.is_none()
    }

    /// Why a text could not be written: the sentence of the runtime or the store, when one failed.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The same reason as words of the person's language, for the failures that have them (a runtime that is not on this device).
    #[must_use]
    pub fn said(&self) -> Option<&Said> {
        self.said.as_ref()
    }

    fn load(&mut self) -> Result<&mut LoadedGenerator, AiError> {
        if self.loaded.is_none() {
            let spec = self.spec;
            let loaded: Result<LoadedGenerator, AiError> = (|| {
                let files = self.store.files(spec).map_err(|e| AiError::Backend(format!("the files of {} are not usable: {e}", spec.id)))?;
                let runtime = open_runtime(self.store.root())?;
                runtime.generator(&files.path(spec.files[0].name), &files.path(spec.files[1].name), spec.version)
            })();
            match loaded {
                Ok(generator) => self.loaded = Some(generator),
                Err(error) => {
                    self.problem = Some(sentence(&error));
                    self.said = Said::of(&error);
                    return Err(error);
                }
            }
        }
        self.loaded.as_mut().ok_or(AiError::NoModel)
    }
}

impl Generator for LocalWriter {
    fn version(&self) -> &str {
        self.spec.version
    }

    fn generate(
        &mut self,
        system: &str,
        user: &str,
        limits: &GenLimits,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> Flow,
    ) -> Result<Generated, AiError> {
        let (fresh, start) = (self.loaded.is_none(), Instant::now());
        let writer = self.load()?;
        let load = fresh.then(|| start.elapsed());
        let start = Instant::now();
        let result = writer.generate(system, user, limits, cancel, on_text);
        if let Ok(written) = &result {
            measure(self.spec.id, load, words_in(&written.text), start.elapsed());
        }
        if let Err(AiError::Backend(why)) = &result {
            self.problem = Some(why.clone());
        }
        result
    }
}

/// One line in the log: what this piece of work took ([`crate::measured`]).
fn measure(model_id: &'static str, load: Option<Duration>, words: usize, work: Duration) {
    println!("{}", Measured { model_id, load, words, work, peak_mb: peak_mb() }.line());
}

fn sentence(error: &AiError) -> String {
    match error {
        AiError::Backend(why) => why.clone(),
        AiError::NoModel => "this processor cannot run the on-device AI runtime".to_string(),
        AiError::Cancelled => "stopped".to_string(),
        AiError::TooLarge(_) => "the text is larger than the model takes".to_string(),
        AiError::RuntimeMissing { file, places } => {
            format!("the on-device AI runtime ({file}) was not found: it ships with the app and belongs next to it; looked in {}", places.join(", "))
        }
    }
}

#[cfg(test)]
#[path = "local_test.rs"]
mod local_test;
