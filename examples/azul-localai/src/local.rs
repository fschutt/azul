//! The models of this device, ready to ask: where the runtime is, which model an app uses, and a classifier and a writer that load
//! their model at the first question and let it go when the app drops them. Feature `loader`.
//!
//! What has to be on the disk, and where it comes from:
//!
//! * The runtime, one library: `libazul_localai_candle.so` (Linux, Android), `libazul_localai_candle.dylib` (macOS) or
//!   `azul_localai_candle.dll` (Windows). It is built from `examples/azul-localai-candle` (`cargo build --release --lib` there) and
//!   ships next to the app. It is looked for in the variable [`RUNTIME_VAR`], next to the executable, and in `runtime/` of the models folder.
//! * The writers (Qwen3 0.6B, 1.7B, 4B): the Download button of the On-device AI page. The files are pinned in the catalog.
//! * The Kev classifier: [`KEV_0_6B_GGUF`]. It is not published yet (ledger LAI-14), so it has no Download button. It is made from the
//!   public adapter and the public base model by `bench/run.sh candle-kev`, which prints its size and SHA-384, and installed with
//!   [`crate::fetch::CopyFetch`] into the models folder, where the store checks it against the catalog's pin.
//!
//! No model file is in git. Nothing here downloads anything.
//!
//! A model is loaded when the first question comes, not when the app asks for it: a mail pass with nothing for the model to decide loads
//! nothing. It is freed when the value is dropped, at the end of the pass or the notes. The runtime library stays mapped.
//!
//! The times of a model on a phone are not promised by any text of this crate.

use std::path::{Path, PathBuf};

use crate::{
    ask::{AiError, Classifier, Flow, GenLimits, Generated, Generator},
    catalog::{ModelSpec, KEV_0_6B, KEV_0_6B_GGUF, QWEN3_0_6B, QWEN3_1_7B, QWEN3_4B},
    limits::ram_short,
    loader::{LoadedGenerator, LoadedKev, Runtime},
    store::{ModelStore, Status},
};

/// The variable that names the runtime library (a path to the file), before any other place.
pub const RUNTIME_VAR: &str = "AZLIN_LOCALAI_RUNTIME";
/// The folder of the models folder where the runtime may be.
pub const RUNTIME_DIR: &str = "runtime";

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

/// The places the runtime is looked for, in order: the variable, the folder of the executable, `runtime/` of the models folder.
#[must_use]
pub fn runtime_candidates(var: Option<&str>, exe_dir: Option<&Path>, models_root: &Path) -> Vec<PathBuf> {
    let mut places = Vec::new();
    if let Some(path) = var.map(str::trim).filter(|v| !v.is_empty()) {
        places.push(PathBuf::from(path));
    }
    if let Some(dir) = exe_dir {
        places.push(dir.join(runtime_file_name()));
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
/// [`AiError::Backend`] with the places that were looked at when there is no runtime, or why the file was refused;
/// [`AiError::NoModel`] on a processor that cannot run it.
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
    let Some(path) = find_runtime_in(var, exe_dir, models_root) else {
        return Err(AiError::Backend(format!(
            "the on-device AI runtime ({}) was not found: set {RUNTIME_VAR}, or put it next to the app or in {}",
            runtime_file_name(),
            models_root.join(RUNTIME_DIR).display()
        )));
    };
    Ok(Runtime::open(&path)?)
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
        "the installed Kev file is the ONNX one; this version reads the GGUF file, which is not published yet",
    )
}

/// The Kev classifier of this device. The model is loaded at the first question.
pub struct LocalKev {
    store: ModelStore,
    loaded: Option<LoadedKev>,
    problem: Option<String>,
}

impl LocalKev {
    /// The classifier, or `None` when the Kev GGUF is not installed (the words decide alone then).
    #[must_use]
    pub fn of(store: &ModelStore) -> Option<Self> {
        present(store, &KEV_0_6B_GGUF).then(|| Self { store: store.clone(), loaded: None, problem: None })
    }

    /// Why a question could not be asked: the sentence of the runtime or the store, when one failed.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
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
        let result = self.load()?.ask(text, questions, cancel);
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
}

impl LocalWriter {
    /// The writer [`pick_writer`] picks among the installed ones, or `None` when there is none (the key sentences then).
    #[must_use]
    pub fn of(store: &ModelStore, free_mb: Option<u64>) -> Option<Self> {
        pick_writer(|spec| present(store, spec), free_mb).map(|spec| Self { store: store.clone(), spec, loaded: None, problem: None })
    }

    /// The model that was picked.
    #[must_use]
    pub fn spec(&self) -> &'static ModelSpec {
        self.spec
    }

    /// Why a text could not be written: the sentence of the runtime or the store, when one failed.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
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
        let result = self.load()?.generate(system, user, limits, cancel, on_text);
        if let Err(AiError::Backend(why)) = &result {
            self.problem = Some(why.clone());
        }
        result
    }
}

fn sentence(error: &AiError) -> String {
    match error {
        AiError::Backend(why) => why.clone(),
        AiError::NoModel => "this processor cannot run the on-device AI runtime".to_string(),
        AiError::Cancelled => "stopped".to_string(),
        AiError::TooLarge(_) => "the text is larger than the model takes".to_string(),
    }
}

#[cfg(test)]
#[path = "local_test.rs"]
mod local_test;
