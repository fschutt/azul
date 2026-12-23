//! What a runtime gives the rest of the crate: a classifier (yes or no, with a chance) and a generator (text). And a model that is
//! loaded when it is needed and unloaded when it has been idle.
//!
//! A runtime is another crate (it brings the inference library): it implements these two traits. No model runs on a UI thread: the
//! app calls these from an azul Thread, and passes a `cancel` that the runtime asks between steps.

use crate::limits::Note;

/// What went wrong with a question or a generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    /// No model is installed (or none is loaded and none can be).
    NoModel,
    /// `cancel` said stop.
    Cancelled,
    /// The input is larger than the model takes, even after the cuts.
    TooLarge(Note),
    /// The runtime failed: its sentence.
    Backend(String),
    /// The runtime library is not on this device. It ships with the app: `file` is its name, `places` is where it was looked for.
    RuntimeMissing { file: String, places: Vec<String> },
}

impl AiError {
    /// The l10n key of the sentence the app says.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            AiError::NoModel => "ai-error-no-model",
            AiError::Cancelled => "ai-error-cancelled",
            AiError::TooLarge(_) => "ai-error-too-large",
            AiError::Backend(_) => "ai-error-backend",
            AiError::RuntimeMissing { .. } => "ai-error-runtime-missing",
        }
    }

    /// The named arguments of the sentence of [`AiError::key`], for the errors that have any: `file` and `places` of a missing runtime
    /// (the places are one text, separated by commas).
    #[must_use]
    pub fn args(&self) -> Vec<(&'static str, String)> {
        match self {
            AiError::RuntimeMissing { file, places } => vec![("file", file.clone()), ("places", places.join(", "))],
            _ => Vec::new(),
        }
    }
}

/// Answers yes or no questions about a text. The same input gives the same answer (no sampling).
pub trait Classifier: Send {
    /// The model version a cached answer names (`ModelSpec::version`).
    fn version(&self) -> &str;

    /// The chance of "yes" for each question about `text`. `None` for a question the model could not answer.
    ///
    /// # Errors
    ///
    /// [`AiError`].
    fn ask(&mut self, text: &str, questions: &[&str], cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError>;
}

/// Whether a generation goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

/// How much a generation may read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GenLimits {
    /// Tokens of the prompt; a longer one is an error ([`AiError::TooLarge`]), the caller chunks.
    pub max_prompt_tokens: usize,
    /// Tokens written at most.
    pub max_new_tokens: usize,
}

/// What a generation wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Generated {
    pub text: String,
    pub prompt_tokens: usize,
    pub new_tokens: usize,
    /// It stopped because of the token limit or a stop from the caller, not because the model finished.
    pub cut_short: bool,
}

/// Writes text. Greedy decoding: the same prompt gives the same text.
pub trait Generator: Send {
    fn version(&self) -> &str;

    /// Writes the answer to `user` under `system`. `on_text` gets the text as it grows and can stop it.
    ///
    /// # Errors
    ///
    /// [`AiError`].
    fn generate(
        &mut self,
        system: &str,
        user: &str,
        limits: &GenLimits,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> Flow,
    ) -> Result<Generated, AiError>;
}

/// A model that is loaded when it is first needed and unloaded after it has been idle: ONE copy per process, owned by the app's state.
///
/// Times are milliseconds the caller reads from its clock, so nothing here reads a clock or keeps a global.
#[derive(Debug)]
pub struct Resident<T> {
    value: Option<T>,
    last_used_ms: u64,
}

impl<T> Default for Resident<T> {
    fn default() -> Self {
        Self { value: None, last_used_ms: 0 }
    }
}

impl<T> Resident<T> {
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.value.is_some()
    }

    /// The loaded model, loading it first when it is not (`load` runs once, on the caller's thread).
    ///
    /// # Errors
    ///
    /// What `load` returns.
    pub fn get_or_load<E>(&mut self, now_ms: u64, load: impl FnOnce() -> Result<T, E>) -> Result<&mut T, E> {
        if self.value.is_none() {
            self.value = Some(load()?);
        }
        self.last_used_ms = now_ms;
        Ok(self.value.as_mut().expect("loaded above"))
    }

    /// Takes the model out, for work that owns it meanwhile; [`Resident::put`] brings it back.
    pub fn take(&mut self) -> Option<T> {
        self.value.take()
    }

    /// Keeps `value`, last used at `now_ms`.
    pub fn put(&mut self, now_ms: u64, value: T) {
        self.value = Some(value);
        self.last_used_ms = now_ms;
    }

    /// Unloads the model when it was last used `idle_ms` ago or more. Returns whether it did.
    pub fn unload_if_idle(&mut self, now_ms: u64, idle_ms: u64) -> bool {
        if self.value.is_some() && now_ms.saturating_sub(self.last_used_ms) >= idle_ms {
            self.value = None;
            return true;
        }
        false
    }

    /// Unloads the model now (a delete, a low-memory warning).
    pub fn unload(&mut self) {
        self.value = None;
    }
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod ask_test;
