//! Project Fluent-based localization support for Azul
//!
//! This module provides a flexible localization system based on Project Fluent:
//! - Load translations from .fluent files
//! - Load language packs from ZIP archives
//! - Syntax validation for .fluent files
//! - Create ZIP archives of translations
//!
//! # Example
//!
//! ```rust,ignore
//! use azul_layout::fluent::FluentLocalizerHandle;
//!
//! // Create a localizer with default locale
//! let mut localizer = FluentLocalizerHandle::create("en-US", &[]);
//!
//! // Load translations from a string
//! localizer.add_resource("en-US", r#"
//! hello = Hello, world!
//! greeting = Hello, { $name }!
//! emails = You have { $count ->
//!     [one] one new email
//!    *[other] { $count } new emails
//! }.
//! "#);
//!
//! // Or load from a ZIP file containing .fluent files
//! let zip_data: Vec<u8> = std::fs::read("translations.zip").unwrap();
//! localizer.load_from_zip(&zip_data);
//!
//! // Translate messages
//! let empty_args = FmtArgVec::new();
//! let msg = localizer.translate("en-US".into(), "hello".into(), empty_args);
//!
//! let args = FmtArgVec::from_vec(vec![FmtArg {
//!     key: AzString::from("name"),
//!     value: FmtValue::Str(AzString::from("Alice")),
//! }]);
//! let msg = localizer.translate("en-US".into(), "greeting".into(), args);
//! ```

use alloc::{
    borrow::ToOwned,
    boxed::Box,
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::Write,
    sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
};
use std::sync::Mutex;

use azul_css::{
    corety::OptionString, impl_option, impl_vec, impl_vec_clone, impl_vec_debug, AzString,
    OptionStringVec, StringVec, U8Vec,
};
use fluent::{concurrent::FluentBundle, FluentArgs, FluentResource, FluentValue};
use fluent_syntax::parser;
use unic_langid::LanguageIdentifier;

/// Report of missing translations across multiple locales.
#[derive(Debug, Default, Clone)]
pub struct TranslationCompletenessReport {
    /// Map of `locale -> missing message IDs`.
    pub missing_keys: BTreeMap<String, Vec<String>>,
}

impl core::fmt::Display for TranslationCompletenessReport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:#?}", self.missing_keys)
    }
}

/// `AppConfig::check_translations` - the translation-completeness check of
/// the localization guide, for an app's startup or its test suite.
pub trait AppConfigFluentExt {
    /// Which message ids each locale of `AppConfig::fluent_locales` lacks
    /// that another of its locales defines. An empty `missing_keys` means
    /// every locale translates every key; missing entries are also reported
    /// through `azul_core::diagnostics` (stderr by default).
    fn check_translations(&self) -> TranslationCompletenessReport;
}

impl AppConfigFluentExt for azul_core::resources::AppConfig {
    fn check_translations(&self) -> TranslationCompletenessReport {
        let Some(localizer) =
            FluentLocalizerHandle::from_locale_sources(self.fluent_locales.as_ref())
        else {
            return TranslationCompletenessReport::default();
        };
        let locales: Vec<String> = localizer
            .get_loaded_locales()
            .iter()
            .map(|locale| locale.as_str().to_string())
            .collect();
        let locales: Vec<&str> = locales.iter().map(String::as_str).collect();
        localizer.check_translations(&locales).err().unwrap_or_default()
    }
}

/// Error type for Fluent operations
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct FluentError {
    pub message: AzString,
}

impl FluentError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self {
            message: AzString::from(msg.into()),
        }
    }
}

/// Result of syntax checking a .fluent file
///
/// The `Errors` variant holds a list and `Ok` nothing, so the enum is as large as the list. It
/// is an FFI type with a fixed layout, which a `Box` would change.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
#[allow(variant_size_differences)]
pub enum FluentSyntaxCheckResult {
    /// File is valid
    Ok,
    /// File has syntax errors (each string is "line:column: message")
    Errors(StringVec),
}

impl FluentSyntaxCheckResult {
    /// Returns true if the result is Ok (no syntax errors).
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        match self {
            Self::Ok => true,
            Self::Errors(_) => false,
        }
    }

    /// Get the error strings if this is an Errors result.
    /// Returns None if this is Ok.
    #[must_use]
    pub fn get_errors(&self) -> OptionStringVec {
        match self {
            Self::Ok => OptionStringVec::None,
            Self::Errors(e) => OptionStringVec::Some(e.clone()),
        }
    }
}

// Import FmtArg types from fmt module
use crate::fmt::{FmtArg, FmtArgVec, FmtValue};

/// Information about a loaded language pack
#[derive(Debug, Clone)]
#[repr(C)]
pub struct FluentLanguageInfo {
    /// The locale identifier (e.g., "en-US", "de-DE")
    pub locale: AzString,
    /// Number of message IDs in this locale
    pub message_count: usize,
    /// List of all message IDs
    pub message_ids: Vec<AzString>,
}

/// Vec of `FluentLanguageInfo`
pub type FluentLanguageInfoVec = Vec<FluentLanguageInfo>;

/// Failure encountered while loading a Fluent language pack, categorized by variant with a human-readable detail message.
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum FluentLoadError {
    /// The ZIP archive could not be opened.
    OpenArchive(AzString),
    /// An entry inside the ZIP archive could not be read.
    ReadEntry(AzString),
    /// The locale could not be determined from a file path/name.
    UnknownLocale(AzString),
    /// A file's contents could not be read.
    ReadFile(AzString),
    /// A `.fluent`/`.ftl` resource failed to parse.
    Parse(AzString),
    /// A file was not valid UTF-8.
    InvalidUtf8(AzString),
    /// The file extension was not recognized.
    UnknownExtension(AzString),
}

impl_option!(
    FluentLoadError,
    OptionFluentLoadError,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    FluentLoadError,
    FluentLoadErrorVec,
    FluentLoadErrorVecDestructor,
    FluentLoadErrorVecDestructorType,
    FluentLoadErrorVecSlice,
    OptionFluentLoadError
);
impl_vec_clone!(
    FluentLoadError,
    FluentLoadErrorVec,
    FluentLoadErrorVecDestructor
);
impl_vec_debug!(FluentLoadError, FluentLoadErrorVec);

/// Result of loading a ZIP language pack
#[derive(Debug, Clone)]
#[repr(C)]
pub struct FluentZipLoadResult {
    /// Number of files successfully loaded
    pub files_loaded: usize,
    /// Number of files that failed to load
    pub files_failed: usize,
    /// Typed errors for failed files
    pub errors: FluentLoadErrorVec,
}

/// A single Fluent bundle for one locale
struct FluentLocaleBundle {
    bundle: FluentBundle<FluentResource>,
    /// Source files that were loaded (for debugging)
    sources: Vec<String>,
}

/// The largest integer below which every integer is exact in an `f64`: 2^53.
const F64_EXACT_INTEGER_LIMIT: u64 = 1 << 53;

/// The most bytes one file of a pack of translations unpacks to: 4 MiB. What is read stays in memory,
/// as text and parsed, and a pack may come from a stranger.
const MAX_TRANSLATION_BYTES: u64 = 4 << 20;
/// The most bytes all files of a pack of translations unpack to: 32 MiB.
const MAX_TRANSLATIONS_BYTES: u64 = 32 << 20;

/// The Fluent value of an integer argument.
///
/// Up to 2^53 the integer is a Fluent number. It prints its own digits and it takes part in plural
/// selection. Fluent's number is an `f64`, and above 2^53 an `f64` rounds: `i64::MAX` would print as
/// `9223372036854776000`. Such an integer is a string of its own digits instead. The string prints right.
/// It is no number to Fluent, so a selector over it takes the default variant and `NUMBER()` does not take it.
/// The number type of the crate has no way to hold both, and no count of things is that large.
fn integer_arg(n: i128) -> FluentValue<'static> {
    if n.unsigned_abs() <= u128::from(F64_EXACT_INTEGER_LIMIT) {
        FluentValue::from(n as f64)
    } else {
        FluentValue::from(n.to_string())
    }
}

impl FluentLocaleBundle {
    fn new(locale_str: &str) -> Option<Self> {
        let langid: LanguageIdentifier = locale_str.parse().ok()?;
        let mut bundle = FluentBundle::new_concurrent(vec![langid]);
        bundle.set_use_isolating(false); // Don't add Unicode isolation marks
        Some(Self {
            bundle,
            sources: Vec::new(),
        })
    }

    fn add_resource(&mut self, source: &str) -> Result<(), Vec<fluent::FluentError>> {
        let resource = FluentResource::try_new(source.to_owned()).map_err(|(_res, errors)| {
            errors
                .into_iter()
                .map(fluent::FluentError::ParserError)
                .collect::<Vec<_>>()
        })?;
        self.bundle.add_resource(resource)?;
        self.sources.push(source.to_owned());
        Ok(())
    }

    fn format(&self, message_id: &str, args: &FmtArgVec) -> Option<String> {
        let msg = self.bundle.get_message(message_id)?;
        let pattern = msg.value()?;

        let mut errors = vec![];
        let fluent_args = if args.is_empty() {
            None
        } else {
            let mut fa = FluentArgs::new();
            for arg in args {
                match &arg.value {
                    FmtValue::Str(s) => {
                        fa.set(
                            arg.key.as_str().to_owned(),
                            FluentValue::from(s.as_str().to_owned()),
                        );
                    }
                    FmtValue::Sint(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Uint(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Slong(n) => {
                        fa.set(arg.key.as_str().to_owned(), integer_arg(i128::from(*n)));
                    }
                    FmtValue::Ulong(n) => {
                        fa.set(arg.key.as_str().to_owned(), integer_arg(i128::from(*n)));
                    }
                    FmtValue::Float(n) => {
                        // Through the f32's shortest decimal form: `f64::from`
                        // is exact in binary, so 0.1f32 would print as
                        // 0.10000000149011612.
                        let widened = n.to_string().parse::<f64>().unwrap_or_else(|_| f64::from(*n));
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(widened));
                    }
                    FmtValue::Double(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(*n));
                    }
                    FmtValue::Bool(b) => {
                        fa.set(
                            arg.key.as_str().to_owned(),
                            FluentValue::from(if *b { "true" } else { "false" }),
                        );
                    }
                    // Handle remaining numeric types
                    FmtValue::Uchar(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Schar(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Ushort(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Sshort(n) => {
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(f64::from(*n)));
                    }
                    FmtValue::Isize(n) => {
                        fa.set(arg.key.as_str().to_owned(), integer_arg(*n as i128));
                    }
                    FmtValue::Usize(n) => {
                        fa.set(arg.key.as_str().to_owned(), integer_arg(*n as i128));
                    }
                    FmtValue::StrVec(sv) => {
                        // Convert string vec to comma-separated string
                        let joined: String =
                            sv.iter().map(AzString::as_str).collect::<Vec<_>>().join(", ");
                        fa.set(arg.key.as_str().to_owned(), FluentValue::from(joined));
                    }
                }
            }
            Some(fa)
        };

        let result = self
            .bundle
            .format_pattern(pattern, fluent_args.as_ref(), &mut errors);
        Some(result.to_string())
    }

    fn has_message(&self, message_id: &str) -> bool {
        self.bundle.has_message(message_id)
    }

    fn get_message_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for source in &self.sources {
            if let Ok(resource) = parser::parse(source.as_str()) {
                for entry in resource.body {
                    if let fluent_syntax::ast::Entry::Message(msg) = entry {
                        ids.push(msg.id.name.to_string());
                    }
                }
            }
        }
        ids
    }
}

/// Inner data for `FluentLocalizerHandle`
///
/// Its `Debug` says how many languages are known and leaves the bundles out: they sit behind
/// locks, and printing a localizer must not take them.
pub struct FluentLocalizerInner {
    /// Bundles for each locale
    bundles: Mutex<BTreeMap<String, FluentLocaleBundle>>,
    /// Default locale
    default_locale: Mutex<String>,
    /// Fallback chain (locale -> list of fallback locales)
    fallback_chain: Mutex<BTreeMap<String, Vec<String>>>,
    /// Allowed languages for adding resources.
    pub known_languages: Vec<azul_css::system::SystemLanguage>,
}

/// Thread-safe cache of Fluent localizers across multiple locales.
///
/// - Loads translations from individual `.fluent` strings or ZIP archives containing `.fluent` files.
/// - Safe to call concurrently from multiple threads.
#[repr(C)]
pub struct FluentLocalizerHandle {
    /// Opaque shared pointer to the underlying Fluent localization bundle store.
    pub ptr: *const FluentLocalizerInner,
    /// Shared atomic reference count tracking clones of this localizer handle.
    pub copies: *const AtomicUsize,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

/// The words a thread says until this drops (`FluentLocalizerHandle::enter_words`).
///
/// - The engine's own slot of "the words of what runs on this thread", the one a callback and a layout pass have set for them; dropping the guard puts back what was there before.
/// - Belongs to the thread that made it: drop it there, and in the opposite order of the guards made after it.
#[repr(C)]
pub struct FluentWordsGuard {
    /// Opaque owned record of the thread's previous words.
    pub ptr: *mut core::ffi::c_void,
    /// Whether dropping this guard puts the previous words back (cleared by the drop itself).
    pub run_destructor: bool,
}

impl FluentWordsGuard {
    fn of(invocation: azul_core::host_invoker::Invocation) -> Self {
        Self {
            ptr: Box::into_raw(Box::new(invocation)).cast(),
            run_destructor: true,
        }
    }
}

impl Drop for FluentWordsGuard {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            self.run_destructor = false;
            // SAFETY: `ptr` came from `Box::into_raw` of an `Invocation` in `of`, and is dropped once.
            drop(unsafe { Box::from_raw(self.ptr.cast::<azul_core::host_invoker::Invocation>()) });
        }
    }
}

impl core::fmt::Debug for FluentWordsGuard {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FluentWordsGuard").finish_non_exhaustive()
    }
}

unsafe impl Send for FluentLocalizerHandle {}
unsafe impl Sync for FluentLocalizerHandle {}

impl Clone for FluentLocalizerHandle {
    fn clone(&self) -> Self {
        unsafe {
            self.copies
                .as_ref()
                .map(|m| m.fetch_add(1, AtomicOrdering::SeqCst));
        }
        Self {
            ptr: self.ptr,
            copies: self.copies,
            run_destructor: true,
        }
    }
}

impl core::fmt::Debug for FluentLocalizerInner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FluentLocalizerInner")
            .field("known_languages", &self.known_languages.len())
            .finish_non_exhaustive()
    }
}

impl Drop for FluentLocalizerHandle {
    fn drop(&mut self) {
        self.run_destructor = false;
        unsafe {
            let copies = (*self.copies).fetch_sub(1, AtomicOrdering::SeqCst);
            if copies == 1 {
                drop(Box::from_raw(self.ptr.cast_mut()));
                drop(Box::from_raw(self.copies.cast_mut()));
            }
        }
    }
}

impl core::fmt::Debug for FluentLocalizerHandle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let inner = self.inner();
        let default_locale = inner
            .default_locale
            .lock().map_or_else(|_| String::new(), |g| g.clone());
        f.debug_struct("FluentLocalizerHandle")
            .field("default_locale", &default_locale)
            .finish()
    }
}

impl Default for FluentLocalizerHandle {
    fn default() -> Self {
        Self::create("en-US", &[])
    }
}

impl FluentLocalizerHandle {
    /// Create a new Fluent localizer with the given default locale.
    ///
    /// # Arguments
    ///
    /// * `default_locale` - Default locale string (for example `"Hello"`).
    /// * `known_languages` - Known languages parameter (`SystemLanguageVecSlice`, passed as `SystemLanguageVecSlice`).
    ///
    /// # Returns
    ///
    /// A newly constructed `FluentLocalizerHandle` instance ready for configuration or use.
    #[must_use]
    pub fn create(default_locale: &str, known_languages: &[azul_css::system::SystemLanguage]) -> Self {
        Self {
            ptr: Box::into_raw(Box::new(FluentLocalizerInner {
                bundles: Mutex::new(BTreeMap::new()),
                default_locale: Mutex::new(default_locale.to_string()),
                fallback_chain: Mutex::new(BTreeMap::new()),
                known_languages: known_languages.to_vec(),
            })),
            copies: Box::into_raw(Box::new(AtomicUsize::new(1))),
            run_destructor: true,
        }
    }

    /// The Fluent localizer of the window the callback running on this thread belongs to.
    ///
    /// - Says a callback's words with [`Self::locale_of_running_callback`]: the engine sets both for the whole call, from the window the callback was dispatched for (an event, a timer, a thread's answer, the window's create callback), so they are right on any thread and before the first layout pass.
    /// - `None` outside a callback (a layout pass has `LayoutCallbackInfo::get_fluent_localizer`; a worker thread has what it was handed) and when the app registered no translations.
    ///
    /// # Returns
    ///
    /// `OptionFluentLocalizerHandle::Some(FluentLocalizerHandle)` when available, or `OptionFluentLocalizerHandle::None` if absent.
    #[must_use]
    pub fn of_running_callback() -> OptionFluentLocalizerHandle {
        match azul_core::host_invoker::running_words() {
            Some(words) => match words
                .localizer
                .as_ref()
                .and_then(|opaque| opaque.downcast_ref::<Self>())
            {
                Some(handle) => OptionFluentLocalizerHandle::Some(handle.clone()),
                None => OptionFluentLocalizerHandle::None,
            },
            None => OptionFluentLocalizerHandle::None,
        }
    }

    /// The language of the window the callback running on this thread belongs to, a BCP 47 tag (`de-DE`): the app's `set_locale` choice, else the system's.
    ///
    /// - A language this callback switches with `CallbackInfo::set_locale` is in force after the callback returns, not in it.
    /// - `None` outside a callback.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn locale_of_running_callback() -> OptionString {
        match azul_core::host_invoker::running_words() {
            Some(words) => OptionString::Some(words.locale.clone()),
            None => OptionString::None,
        }
    }

    /// Says this localizer's words in `locale` for whatever runs on this thread, until the returned guard drops.
    ///
    /// - For code that runs with no window of its own and still says words with `t()` and the like: an app's `start()` (it runs before the first window exists), a worker thread that was handed the words of the thread that started it, a test.
    /// - A callback and a layout pass have their window's words set by the engine; this is the same slot, so inside one the guard says its words over the window's until it drops.
    /// - Guards nest and must drop in the opposite order they were made, on the thread that made them.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP 47 language tag the words are said in (for example `"de-DE"`).
    ///
    /// # Returns
    ///
    /// The guard: the words are said until it drops.
    #[must_use]
    pub fn enter_words(&self, locale: &str) -> FluentWordsGuard {
        let words = azul_core::host_invoker::CallbackWords {
            locale: AzString::from(locale),
            localizer: Some(alloc::sync::Arc::new(self.clone())),
        };
        FluentWordsGuard::of(azul_core::host_invoker::enter_words(words))
    }

    /// Writes `message` to the diagnostics, once per `key`: a finding that was told before says nothing.
    ///
    /// For a word that was asked for where no window's words reach (a thread no one gave the words to): the app is told once and not at every frame.
    ///
    /// # Arguments
    ///
    /// * `key` - What the finding is about, the same for every time it happens (for example the message key).
    /// * `message` - The line to write, the first time.
    ///
    /// # Returns
    ///
    /// `true` if the line was written, `false` if this key was told before.
    #[must_use]
    pub fn report_once(key: &str, message: &str) -> bool {
        use core::hash::{Hash, Hasher};
        let mut hasher = azul_core::hash::DefaultHasher::default();
        "fluent-report-once".hash(&mut hasher);
        key.hash(&mut hasher);
        azul_core::diagnostics::emit_once(hasher.finish(), || message.to_string())
    }

    /// A localizer over an app's `(locale, .ftl source)` pairs
    /// (`AppConfig::fluent_locales`), or `None` when there are none.
    ///
    /// The default locale - where a key missing in the active locale is
    /// looked up last, then in its language (`en`) - is `en-US`, as for
    /// [`Self::default`]. A source that does not load (a parse error, or a
    /// message id the locale already has) is reported to the diagnostics sink
    /// and skipped; the other sources still load.
    #[must_use]
    pub fn from_locale_sources(sources: &[azul_core::window::AzStringPair]) -> Option<Self> {
        if sources.is_empty() {
            return None;
        }
        let localizer = Self::create("en-US", &[]);
        for source in sources {
            if !localizer.add_resource(source.key.as_str(), source.value.as_str()) {
                azul_core::diagnostics::emit(format!(
                    "[azul][warn] [fluent] the .ftl source for locale {:?} did not load \
                     (a syntax error, or a message id that locale already defines)",
                    source.key.as_str()
                ));
            }
        }
        Some(localizer)
    }

    /// Get a reference to the inner data.
    #[inline]
    const fn inner(&self) -> &FluentLocalizerInner {
        unsafe { &*self.ptr }
    }

    /// Get the default locale string.
    ///
    /// # Returns
    ///
    /// The requested default locale as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_default_locale(&self) -> AzString {
        self.inner()
            .default_locale
            .lock().map_or_else(|_| AzString::from("en-US"), |g| AzString::from(g.clone()))
    }

    /// Set the default locale.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    pub fn set_default_locale(&self, locale: &str) {
        if let Ok(mut guard) = self.inner().default_locale.lock() {
            *guard = locale.to_string();
        }
    }

    /// Set the fallback chain for a locale.
    ///
    /// When a message is not found in the requested locale, the localizer
    /// will try each fallback locale in order.
    ///
    /// # Example
    /// ```rust,ignore
    /// // For Swiss German, fall back to German, then English
    /// localizer.set_fallback_chain("de-CH", &["de-DE", "en-US"]);
    /// ```
    pub fn set_fallback_chain(&self, locale: &str, fallbacks: &[&str]) {
        if let Ok(mut guard) = self.inner().fallback_chain.lock() {
            guard.insert(
                locale.to_string(),
                fallbacks.iter().map(|s| (*s).to_string()).collect(),
            );
        }
    }

    /// Adds a Fluent (FTL) translation resource for `locale`, returning `true` on success.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `source` - Source string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `add_resource` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn add_resource(&self, locale: &str, source: &str) -> bool {
        if let size::Size::Over(_) = size::size_of(source) {
            return false;
        }
        // Validate locale against the known languages list (if non-empty)
        let inner = self.inner();
        if !inner.known_languages.is_empty()
            && !inner.known_languages.iter().any(|l| l.id.as_str() == locale)
        {
            return false;
        }
        if let Ok(mut bundles) = inner.bundles.lock() {
            let bundle = bundles.entry(locale.to_string()).or_insert_with(|| {
                FluentLocaleBundle::new(locale).unwrap_or_else(|| {
                    FluentLocaleBundle::new("en-US").expect("en-US should always work")
                })
            });
            bundle.add_resource(source).is_ok()
        } else {
            false
        }
    }

    /// Add a Fluent resource from bytes (for loading from files).
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `data` - Raw byte slice/buffer (`U8VecRef`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` if `add_resource_from_bytes` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn add_resource_from_bytes(&self, locale: &str, data: &[u8]) -> bool {
        match std::str::from_utf8(data) {
            Ok(source) => self.add_resource(locale, source),
            Err(_) => false,
        }
    }

    /// Load translations from a ZIP archive.
    ///
    /// The ZIP file should contain .fluent files organized by locale.
    /// File naming convention: `{locale}.fluent` or `{locale}/{filename}.fluent`
    ///
    /// # Arguments
    /// * `data` - The ZIP file contents
    /// * `locale_override` - If Some, all files in the ZIP will be loaded for this locale. If None,
    ///   the locale is detected from the file path.
    ///
    /// # Examples of valid ZIP structures:
    ///
    /// Flat structure:
    /// ```text
    /// translations.zip
    /// ├── en-US.fluent
    /// ├── de-DE.fluent
    /// └── fr-FR.fluent
    /// ```
    ///
    /// Nested structure:
    /// ```text
    /// translations.zip
    /// ├── en-US/
    /// │   ├── main.fluent
    /// │   └── errors.fluent
    /// ├── de-DE/
    /// │   ├── main.fluent
    /// │   └── errors.fluent
    /// ```
    #[must_use]
    pub fn load_from_zip_with_locale(
        &self,
        data: &[u8],
        locale_override: Option<&str>,
    ) -> FluentZipLoadResult {
        // Nothing is written: a path only names the locale, wherever it leads.
        let config = ZipReadConfig::default()
            .with_allow_path_traversal(true)
            .with_max_file_size(MAX_TRANSLATION_BYTES)
            .with_max_total_size(MAX_TRANSLATIONS_BYTES);
        let mut archive = match ZipReader::open(std::io::Cursor::new(data), &config) {
            Ok(a) => a,
            Err(e) => {
                return FluentZipLoadResult {
                    files_loaded: 0,
                    files_failed: 1,
                    errors: FluentLoadErrorVec::from_vec(vec![FluentLoadError::OpenArchive(
                        AzString::from(format!("Failed to open ZIP: {e}")),
                    )]),
                }
            }
        };

        let mut files_loaded = 0;
        let mut files_failed = 0;
        let mut errors: Vec<FluentLoadError> = Vec::new();
        let mut parts = 0;

        for i in 0..archive.len() {
            let entry = match archive.describe(i) {
                Ok(entry) => entry,
                Err(e) => {
                    files_failed += 1;
                    errors.push(FluentLoadError::ReadEntry(AzString::from(format!(
                        "Failed to read file {i}: {e}"
                    ))));
                    continue;
                }
            };
            let name = entry.path;

            // Skip directories and non-.fluent files
            if entry.is_directory || !name.ends_with(".fluent") {
                continue;
            }

            // Use locale override or extract from filename
            let locale = match locale_override {
                Some(l) => l.to_string(),
                None => if let Some(l) = extract_locale_from_path(&name) { l } else {
                    files_failed += 1;
                    errors.push(FluentLoadError::UnknownLocale(AzString::from(format!(
                        "Could not determine locale from path: {name}"
                    ))));
                    continue;
                },
            };

            // Read file content
            let content = archive
                .contents(i, &name)
                .map_err(|e| e.to_string())
                .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()));
            let content = match content {
                Ok(content) => content,
                Err(e) => {
                    files_failed += 1;
                    errors.push(FluentLoadError::ReadFile(AzString::from(format!(
                        "Failed to read {name}: {e}"
                    ))));
                    continue;
                }
            };

            let refused = match size::size_of(&content) {
                size::Size::Over(over) => Some(over.to_string()),
                size::Size::Parts(of_the_file) => {
                    parts += of_the_file;
                    (parts > size::MAX_PACK_PARTS)
                        .then(|| "the files before it are too large".to_string())
                }
            };
            if let Some(why) = refused {
                files_failed += 1;
                errors.push(FluentLoadError::Parse(AzString::from(format!(
                    "Left out {name}: {why}"
                ))));
                continue;
            }

            // Add resource
            if self.add_resource(&locale, &content) {
                files_loaded += 1;
            } else {
                files_failed += 1;
                errors.push(FluentLoadError::Parse(AzString::from(format!(
                    "Failed to parse {name}"
                ))));
            }
        }

        FluentZipLoadResult {
            files_loaded,
            files_failed,
            errors: FluentLoadErrorVec::from_vec(errors),
        }
    }

    /// Loads `.fluent` translation files (`{locale}.fluent` or `{locale}/{filename}.fluent`) from a ZIP archive.
    ///
    /// # Arguments
    ///
    /// * `data` - Raw byte slice/buffer (`U8VecRef`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// Resulting `FluentZipLoadResult` value from `FluentLocalizerHandle::load_from_zip`.
    #[must_use]
    pub fn load_from_zip(&self, data: &[u8]) -> FluentZipLoadResult {
        self.load_from_zip_with_locale(data, None)
    }

    /// Load translations from a ZIP archive (`U8Vec` for FFI).
    #[must_use]
    pub fn load_from_zip_bytes(&self, data: &U8Vec) -> FluentZipLoadResult {
        self.load_from_zip(data.as_slice())
    }

    /// Load translations from a ZIP archive with explicit locale (`U8Vec` for FFI).
    #[must_use]
    pub fn load_from_zip_bytes_with_locale(
        &self,
        data: &U8Vec,
        locale: &str,
    ) -> FluentZipLoadResult {
        self.load_from_zip_with_locale(data.as_slice(), Some(locale))
    }

    /// Load translations from a local file path.
    ///
    /// # Arguments
    /// * `path` - Path to a .fluent file or a .zip file
    /// * `locale_override` - If Some, use this locale. If None, detect from filename.
    #[must_use]
    pub fn load_from_path(&self, path: &str, locale_override: Option<&str>) -> FluentZipLoadResult {
        let path_obj = std::path::Path::new(path);

        // Read file contents
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(e) => {
                return FluentZipLoadResult {
                    files_loaded: 0,
                    files_failed: 1,
                    errors: FluentLoadErrorVec::from_vec(vec![FluentLoadError::ReadFile(
                        AzString::from(format!("Failed to read file '{path}': {e}")),
                    )]),
                }
            }
        };

        // Determine locale from filename if not overridden
        let locale = match locale_override {
            Some(l) => Some(l.to_string()),
            None => path_obj.file_stem().and_then(|s| s.to_str()).and_then(|s| {
                if looks_like_locale(s) {
                    Some(s.to_string())
                } else {
                    None
                }
            }),
        };

        // Handle based on file extension
        let extension = path_obj.extension().and_then(|s| s.to_str()).unwrap_or("");

        match extension {
            "zip" => self.load_from_zip_with_locale(&data, locale.as_deref()),
            "fluent" | "ftl" => {
                let Some(locale) = locale else {
                        return FluentZipLoadResult {
                            files_loaded: 0,
                            files_failed: 1,
                            errors: FluentLoadErrorVec::from_vec(vec![
                                FluentLoadError::UnknownLocale(AzString::from(format!(
                                    "Could not determine locale from filename: {path}"
                                ))),
                            ]),
                        }
                    };

                match std::str::from_utf8(&data) {
                    Ok(content) => {
                        if self.add_resource(&locale, content) {
                            FluentZipLoadResult {
                                files_loaded: 1,
                                files_failed: 0,
                                errors: FluentLoadErrorVec::new(),
                            }
                        } else {
                            FluentZipLoadResult {
                                files_loaded: 0,
                                files_failed: 1,
                                errors: FluentLoadErrorVec::from_vec(vec![FluentLoadError::Parse(
                                    AzString::from(format!("Failed to parse {path}")),
                                )]),
                            }
                        }
                    }
                    Err(e) => FluentZipLoadResult {
                        files_loaded: 0,
                        files_failed: 1,
                        errors: FluentLoadErrorVec::from_vec(vec![FluentLoadError::InvalidUtf8(
                            AzString::from(format!("Invalid UTF-8 in {path}: {e}")),
                        )]),
                    },
                }
            }
            _ => FluentZipLoadResult {
                files_loaded: 0,
                files_failed: 1,
                errors: FluentLoadErrorVec::from_vec(vec![FluentLoadError::UnknownExtension(
                    AzString::from(format!(
                        "Unknown file extension: {extension} (expected .fluent, .ftl, or .zip)"
                    )),
                )]),
            },
        }
    }

    /// Translate a message ID to the target locale.
    ///
    /// # Arguments
    /// * `locale` - The target locale (e.g., "en-US")
    /// * `message_id` - The message ID to translate
    /// * `args` - Format arguments (pass empty vec for no arguments)
    ///
    /// # Returns
    /// The translated string, or the message ID if not found.
    #[must_use]
    pub fn translate(&self, locale: AzString, message_id: AzString, args: FmtArgVec) -> AzString {
        // A text the engine's widgets put together from words of theirs: each word is a message of its own.
        let composed = crate::engine_words::compose(message_id.as_str(), |key, args| {
            Some(translate_or_engine_word(self, locale.as_str(), key, fmt_args_of(args)).as_str().to_string())
        });
        if let Some(said) = composed {
            return AzString::from(said);
        }
        // A POSIX or Java spelling (`de_DE`) is the BCP 47 one (`de-DE`) for the lookup.
        let spelled_with_hyphens;
        let locale = if locale.as_str().contains('_') {
            spelled_with_hyphens = locale.as_str().replace('_', "-");
            spelled_with_hyphens.as_str()
        } else {
            locale.as_str()
        };
        let message_id = message_id.as_str();

        // Try the requested locale first
        if let Some(result) = self.try_translate_tag(locale, message_id, &args) {
            return result;
        }

        // Try fallback chain
        if let Ok(fallbacks) = self.inner().fallback_chain.lock() {
            if let Some(chain) = fallbacks.get(locale) {
                for fallback in chain {
                    if let Some(result) = self.try_translate(fallback, message_id, &args) {
                        return result;
                    }
                }
            }
        }

        // Try the requested locale's language: `fr-CA` -> `fr`
        for parent in less_specific_locales(locale) {
            if let Some(result) = self.try_translate_tag(parent, message_id, &args) {
                return result;
            }
        }

        // Try default locale
        let default_locale = self
            .inner()
            .default_locale
            .lock().map_or_else(|_| "en-US".to_string(), |g| g.clone());

        if locale != default_locale {
            if let Some(result) = self.try_translate_tag(&default_locale, message_id, &args) {
                return result;
            }
            for parent in less_specific_locales(&default_locale) {
                if let Some(result) = self.try_translate_tag(parent, message_id, &args) {
                    return result;
                }
            }
        }

        // Return the message ID as fallback
        AzString::from(message_id.to_string())
    }

    /// Try to translate a message in a specific locale (no fallback).
    fn try_translate(&self, locale: &str, message_id: &str, args: &FmtArgVec) -> Option<AzString> {
        self.inner().bundles.lock().ok().and_then(|bundles| {
            bundles
                .get(locale)
                .and_then(|bundle| bundle.format(message_id, args).map(AzString::from))
        })
    }

    /// [`Self::try_translate`] for a requested language TAG: as it is written, then as a
    /// canonical tag writes it (`DE-de` is `de-DE`; a tag's case carries no meaning).
    fn try_translate_tag(&self, locale: &str, message_id: &str, args: &FmtArgVec) -> Option<AzString> {
        if let Some(found) = self.try_translate(locale, message_id, args) {
            return Some(found);
        }
        let canonical = canonical_tag_case(locale);
        if canonical == locale {
            return None;
        }
        self.try_translate(&canonical, message_id, args)
    }

    /// Check if a message ID exists in the given locale.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `message_id` - Message id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_message(&self, locale: &str, message_id: &str) -> bool {
        self.inner()
            .bundles
            .lock().is_ok_and(|bundles| {
                bundles
                    .get(locale)
                    .is_some_and(|b| b.has_message(message_id))
            })
    }

    /// Check translation completeness for the given locale codes.
    ///
    /// Iterates all localizable strings known to the localizer and returns a
    /// `TranslationCompletenessReport` for each requested locale. Missing
    /// entries are printed to `stderr`.
    ///
    /// Returns `Ok(())` when every requested locale has 100 % coverage for all
    /// known keys, and `Err(report)` when any key is missing in any locale.
    pub fn check_translations(&self, locales: &[&str]) -> Result<(), TranslationCompletenessReport> {
        let mut report = TranslationCompletenessReport::default();
        let mut all_keys = std::collections::BTreeSet::new();
        
        let inner = self.inner();
        // A poisoned lock still holds intact bundles (a panic elsewhere must
        // not turn a completeness check into a second panic).
        let bundles = match inner.bundles.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        // Collect all keys from all bundles
        for bundle in bundles.values() {
            for source in &bundle.sources {
                if let Ok(res) = FluentResource::try_new(source.clone()) {
                    for entry in res.entries() {
                        if let fluent_syntax::ast::Entry::Message(msg) = entry {
                            all_keys.insert(msg.id.name.to_owned());
                        }
                    }
                }
            }
        }
        
        // Check each requested locale
        for locale in locales {
            let mut missing = Vec::new();
            if let Some(bundle) = bundles.get(*locale) {
                for key in &all_keys {
                    if !bundle.has_message(key) {
                        missing.push(key.clone());
                    }
                }
            } else {
                missing.extend(all_keys.iter().cloned());
            }
            if !missing.is_empty() {
                report.missing_keys.insert(locale.to_string(), missing);
            }
        }
        drop(bundles);
        
        if report.missing_keys.is_empty() {
            Ok(())
        } else {
            // (Was `#[cfg(feature = "logging")] log::warn!` - a feature this
            // crate does not have, and a `log` it does not depend on.)
            for (locale, keys) in &report.missing_keys {
                for key in keys {
                    azul_core::diagnostics::emit(format!(
                        "[azul][warn] untranslated string '{key}' for requested language {locale}"
                    ));
                }
            }
            Err(report)
        }
    }

    /// Get the list of all loaded locales.
    ///
    /// # Returns
    ///
    /// The requested loaded locales as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_loaded_locales(&self) -> Vec<AzString> {
        self.inner()
            .bundles
            .lock()
            .ok()
            .map_or_default(|bundles| bundles.keys().map(|k| AzString::from(k.clone())).collect())
    }

    /// Get information about all loaded languages.
    #[must_use]
    pub fn get_language_info(&self) -> FluentLanguageInfoVec {
        self.inner()
            .bundles
            .lock()
            .ok()
            .map_or_default(|bundles| {
                bundles
                    .iter()
                    .map(|(locale, bundle)| {
                        let ids: Vec<AzString> = bundle
                            .get_message_ids()
                            .into_iter()
                            .map(AzString::from)
                            .collect();
                        FluentLanguageInfo {
                            locale: AzString::from(locale.clone()),
                            message_count: ids.len(),
                            message_ids: ids,
                        }
                    })
                    .collect()
            })
    }

    /// Clear all loaded resources for a specific locale.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    pub fn clear_locale(&self, locale: &str) {
        if let Ok(mut bundles) = self.inner().bundles.lock() {
            bundles.remove(locale);
        }
    }

    /// Clear all loaded resources.
    pub fn clear_all(&self) {
        if let Ok(mut bundles) = self.inner().bundles.lock() {
            bundles.clear();
        }
    }
}

impl_option!(
    FluentLocalizerHandle,
    OptionFluentLocalizerHandle,
    copy = false,
    [Debug, Clone]
);

/// Returns the window's reference-counted, `Send + Sync` Fluent localizer built from `AppConfig::fluent_locales`, or `None` if no translations are registered.
///
/// - Allows translating plain text (placeholders, accessible names, labels) from any thread, including when the event loop runs on a different thread than app startup (e.g. Android).
/// - Does not record a locale layout dependency; call `get_locale()` to subscribe to locale changes.
///
/// # Returns
///
/// `OptionFluentLocalizerHandle::Some(FluentLocalizerHandle)` when available, or `OptionFluentLocalizerHandle::None` if absent.
#[must_use]
pub fn fluent_localizer_of(
    info: &azul_core::callbacks::LayoutCallbackInfo,
) -> OptionFluentLocalizerHandle {
    match info
        .localizer()
        .and_then(|opaque| opaque.downcast_ref::<FluentLocalizerHandle>())
    {
        Some(handle) => OptionFluentLocalizerHandle::Some(handle.clone()),
        None => OptionFluentLocalizerHandle::None,
    }
}

#[path = "fluent_size.rs"]
mod size;

// ============================================================================
// Syntax Checking
// ============================================================================

/// Validates Fluent (FTL) syntax in `source`, returning line/column errors if invalid.
///
/// # Arguments
///
/// * `source` - Source string (for example `"Hello"`).
///
/// # Returns
///
/// A new `FluentSyntaxCheckResult` instance initialized via `checkSyntax` (for example `FluentSyntaxCheckResult::checkSyntax(...)`).
#[must_use]
pub fn check_fluent_syntax(source: &str) -> FluentSyntaxCheckResult {
    if let size::Size::Over(over) = size::size_of(source) {
        return FluentSyntaxCheckResult::Errors(
            vec![AzString::from(format!("1:1: {over}"))].into(),
        );
    }
    match parser::parse(source) {
        Ok(_) => FluentSyntaxCheckResult::Ok,
        Err((_resource, errors)) => {
            let syntax_errors: Vec<AzString> = errors
                .iter()
                .map(|e| {
                    let message = format!("{:?}", e.kind);
                    let (line, column) = get_error_position(source, e.pos.start);
                    AzString::from(format!("{line}:{column}: {message}"))
                })
                .collect();
            FluentSyntaxCheckResult::Errors(syntax_errors.into())
        }
    }
}

/// Validates Fluent (FTL) syntax from raw bytes, returning errors if invalid.
///
/// # Arguments
///
/// * `data` - Raw byte slice/buffer (`U8VecRef`, for example `b"\x89PNG..."`).
///
/// # Returns
///
/// A new `FluentSyntaxCheckResult` instance initialized via `checkSyntaxBytes` (for example `FluentSyntaxCheckResult::checkSyntaxBytes(...)`).
#[must_use]
pub fn check_fluent_syntax_bytes(data: &[u8]) -> FluentSyntaxCheckResult {
    match std::str::from_utf8(data) {
        Ok(source) => check_fluent_syntax(source),
        Err(e) => FluentSyntaxCheckResult::Errors(
            vec![AzString::from(format!("0:0: Invalid UTF-8: {e}"))].into(),
        ),
    }
}

/// Get line and column number from byte offset
fn get_error_position(source: &str, offset: usize) -> (u32, u32) {
    let mut line = 1u32;
    let mut column = 1u32;

    for (i, ch) in source.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }

    (line, column)
}

// ============================================================================
// ZIP Creation (uses ZipFileEntry from zip module)
// ============================================================================

use crate::zip::{ZipFile, ZipFileEntry, ZipReadConfig, ZipReader, ZipWriteConfig};

/// Create a ZIP archive from Fluent file entries.
///
/// # Arguments
/// * `entries` - List of `ZipFileEntry` to include in the ZIP
///
/// # Returns
/// The ZIP file as a byte vector, or an error message.
pub fn create_fluent_zip(entries: Vec<ZipFileEntry>) -> Result<Vec<u8>, String> {
    let zip = ZipFile { entries };
    let config = ZipWriteConfig::default();
    zip.to_bytes(&config).map_err(|e| e.to_string())
}

/// Create a ZIP archive from locale/content pairs
pub fn create_fluent_zip_from_strings(files: Vec<(String, String)>) -> Result<Vec<u8>, String> {
    let entries: Vec<ZipFileEntry> = files
        .into_iter()
        .map(|(path, content)| ZipFileEntry::file(path, content.into_bytes()))
        .collect();
    create_fluent_zip(entries)
}

/// Replace every localizable text node of `dom` (a string made with
/// `AzString::tr`) with its translation into `locale`.
///
/// A text node's arguments are its own `fluent_args`, or - when it has none -
/// its parent element's: `Dom::create_p_with_text(AzString::tr(key))
/// .with_fluent_args(..)` and `<p data-l10n="key" data-l10n-name="..">` both
/// hang the arguments on the element and the key on its text child.
pub fn translate_texts_in_dom(dom: &mut azul_core::dom::Dom, localizer: &FluentLocalizerHandle, locale: &str) {
    translate_subtree(dom, localizer, locale, None);
}

fn translate_subtree(
    dom: &mut azul_core::dom::Dom,
    localizer: &FluentLocalizerHandle,
    locale: &str,
    parent_args: Option<&azul_core::dom::FluentArgKVVec>,
) {
    translate_node(&mut dom.root, localizer, locale, parent_args);

    let own_args = dom.root.fluent_args.as_deref();
    for child in dom.children.as_mut() {
        translate_subtree(child, localizer, locale, own_args);
    }
}

/// The message `key` in `locale`: the localizer's, else the engine's own word for the key (`crate::engine_words`: the words of
/// the engine's widgets, English or German), else the key itself. The localizer answers an id that no message defines with the id,
/// so an answer that is the key means "not translated".
pub(crate) fn translate_or_engine_word(
    localizer: &FluentLocalizerHandle,
    locale: &str,
    key: &str,
    args: FmtArgVec,
) -> AzString {
    let said = localizer.translate(
        AzString::from(locale),
        AzString::from(key),
        args.clone(),
    );
    if said.as_str() == key {
        if let Some(word) = crate::engine_words::engine_text(key, locale, &word_args_of(&args)) {
            return AzString::from(word);
        }
    }
    said
}

/// The arguments of a word of the engine as the arguments of a message: [`word_args_of`] the other way.
fn fmt_args_of(args: &[(&str, crate::engine_words::WordArg<'_>)]) -> FmtArgVec {
    use crate::{
        engine_words::WordArg,
        fmt::{FmtArg, FmtValue},
    };

    let args: std::vec::Vec<FmtArg> = args
        .iter()
        .map(|(name, value)| FmtArg {
            key: AzString::from(*name),
            value: match value {
                WordArg::Text(text) => FmtValue::Str(AzString::from(*text)),
                WordArg::Number(number) => FmtValue::Slong(*number),
                WordArg::Float(fraction) => FmtValue::Float(*fraction),
            },
        })
        .collect();
    FmtArgVec::from_vec(args)
}

/// The arguments of a message as the engine's words fill them (`crate::engine_words::engine_text`): the texts and the numbers.
fn word_args_of(args: &FmtArgVec) -> std::vec::Vec<(&str, crate::engine_words::WordArg<'_>)> {
    use crate::{engine_words::WordArg, fmt::FmtValue};

    args.as_slice()
        .iter()
        .filter_map(|arg| {
            let value = match &arg.value {
                FmtValue::Str(text) => WordArg::Text(text.as_str()),
                FmtValue::Float(fraction) => WordArg::Float(*fraction),
                #[allow(clippy::cast_possible_truncation)]
                FmtValue::Double(fraction) => WordArg::Float(*fraction as f32),
                FmtValue::Uchar(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Schar(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Ushort(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Sshort(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Uint(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Sint(n) => WordArg::Number(i64::from(*n)),
                FmtValue::Slong(n) => WordArg::Number(*n),
                FmtValue::Ulong(n) => WordArg::Number(i64::try_from(*n).unwrap_or(i64::MAX)),
                FmtValue::Isize(n) => WordArg::Number(i64::try_from(*n).unwrap_or(i64::MAX)),
                FmtValue::Usize(n) => WordArg::Number(i64::try_from(*n).unwrap_or(i64::MAX)),
                _ => return None,
            };
            Some((arg.key.as_str(), value))
        })
        .collect()
}

#[inline]
fn translate_node(
    node: &mut azul_core::dom::NodeData,
    localizer: &FluentLocalizerHandle,
    locale: &str,
    parent_args: Option<&azul_core::dom::FluentArgKVVec>,
) {
    let (key, fmt_args) = {
        let azul_core::dom::NodeType::Text(text_box) = &node.node_type else {
            return;
        };

        if !text_box.as_ref().is_localizable() {
            return;
        }

        let args = node.fluent_args.as_deref().or(parent_args);
        (text_box.as_ref().as_str().to_owned(), extract_fluent_args(args))
    };

    let translated = translate_or_engine_word(localizer, locale, key.as_str(), fmt_args);

    // A translation holds its characters as the input rule has them, as every text does.
    if let azul_core::dom::NodeType::Text(text_box) = &mut node.node_type {
        *text_box = azul_css::css::BoxOrStatic::heap(
            azul_css::input_chars::normalize_input_az_string(translated),
        );
    }
    // The key is gone from the text now; remember it, so a locale change can
    // translate this node again in place (`localize_styled_dom`).
    node.set_localization_key(Some(AzString::from(key)));
}

/// Translate the localizable text of an already-built `StyledDom` into
/// `locale`, in place: text nodes that still hold an `AzString::tr` key, and
/// text nodes an earlier pass translated (they remember their key). A text
/// node's arguments are its own `fluent_args`, else its parent's - the rule
/// [`translate_texts_in_dom`] applies to a `Dom`.
///
/// This is what a locale change runs on the DOMs a window has already laid
/// out: only the strings change, `layout()` is not called again. Returns
/// whether any text changed - the caller owes the relayout.
pub fn localize_styled_dom(
    styled_dom: &mut azul_core::styled_dom::StyledDom,
    localizer: &FluentLocalizerHandle,
    locale: &str,
) -> bool {
    use azul_core::dom::NodeType;

    let parents: Vec<Option<usize>> = styled_dom
        .node_hierarchy
        .as_ref()
        .iter()
        .map(|item| item.parent_id().map(|parent| parent.index()))
        .collect();
    let nodes = styled_dom.node_data.as_mut();
    let mut changed = false;

    for idx in 0..nodes.len() {
        let key: String = match nodes[idx].get_node_type() {
            NodeType::Text(text) if text.as_ref().is_localizable() => text.as_ref().as_str().to_owned(),
            NodeType::Text(_) => match nodes[idx].get_localization_key() {
                Some(key) => key.as_str().to_owned(),
                None => continue,
            },
            _ => continue,
        };
        let fmt_args = {
            let parent_args = parents
                .get(idx)
                .copied()
                .flatten()
                .and_then(|parent| nodes.get(parent))
                .and_then(|parent| parent.fluent_args.as_deref());
            extract_fluent_args(nodes[idx].fluent_args.as_deref().or(parent_args))
        };
        // Compared as the node will hold it: `set_node_type` writes a text by the input rule.
        let translated = azul_css::input_chars::normalize_input_az_string(
            translate_or_engine_word(localizer, locale, key.as_str(), fmt_args),
        );

        let node = &mut nodes[idx];
        let unchanged = match node.get_node_type() {
            NodeType::Text(text) => {
                !text.as_ref().is_localizable() && text.as_ref().as_str() == translated.as_str()
            }
            _ => false,
        };
        node.set_localization_key(Some(AzString::from(key)));
        if !unchanged {
            node.set_node_type(NodeType::Text(azul_css::css::BoxOrStatic::heap(translated)));
            changed = true;
        }
    }
    changed
}

#[inline]
pub(crate) fn extract_fluent_args(
    args: Option<&azul_core::dom::FluentArgKVVec>,
) -> FmtArgVec {
    let Some(args) = args else {
        return FmtArgVec::new();
    };

    let mut fmt_args_vec = std::vec::Vec::with_capacity(args.as_slice().len());
    
    for arg in args.as_slice() {
        let value = match &arg.value {
            azul_core::dom::FluentArg::String(s) => FmtValue::Str(s.clone()),
            azul_core::dom::FluentArg::I32(i) => FmtValue::Sint(*i),
            azul_core::dom::FluentArg::F32(f) => FmtValue::Float(*f),
        };
        
        fmt_args_vec.push(crate::fmt::FmtArg {
            key: arg.key.clone(),
            value,
        });
    }
    
    FmtArgVec::from_vec(fmt_args_vec)
}

/// Export all translations from a `FluentLocalizerHandle` to a ZIP archive.
pub fn export_to_zip(localizer: &FluentLocalizerHandle) -> Result<Vec<u8>, String> {
    let bundles = localizer
        .inner()
        .bundles
        .lock()
        .map_err(|e| format!("Lock error: {e:?}"))?;

    let entries: Vec<ZipFileEntry> = bundles
        .iter()
        .flat_map(|(locale, bundle)| {
            bundle
                .sources
                .iter()
                .enumerate()
                .map(|(i, source)| {
                    let path = if bundle.sources.len() == 1 {
                        format!("{locale}.fluent")
                    } else {
                        format!("{locale}/part_{i}.fluent")
                    };
                    ZipFileEntry::file(path, source.clone().into_bytes())
                })
                .collect::<Vec<_>>()
        })
        .collect();
    drop(bundles);

    create_fluent_zip(entries)
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Extract locale from a file path.
///
/// Supports:
/// - "en-US.fluent" -> "en-US"
/// - "en-US/main.fluent" -> "en-US"
/// - "locales/en-US/main.fluent" -> "en-US"
fn extract_locale_from_path(path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');

    // Try to extract from directory structure first
    let parts: Vec<&str> = path.split('/').collect();

    if parts.len() >= 2 {
        // Check if second-to-last part looks like a locale (directory name)
        let potential_locale = parts[parts.len() - 2];
        if looks_like_locale(potential_locale) {
            return Some(potential_locale.to_string());
        }
    }

    // Try extracting from filename (strip .fluent suffix first)
    if let Some(filename) = parts.last() {
        let name = filename.trim_end_matches(".fluent");
        if looks_like_locale(name) {
            return Some(name.to_string());
        }
    }

    None
}

/// The less specific forms of a locale tag, most specific first:
/// `"zh-Hant-TW"` yields `"zh-Hant"`, then `"zh"` (BCP 47 "lookup"
/// truncation). `_` counts as a separator too, as in POSIX names (`de_DE`).
fn less_specific_locales(locale: &str) -> impl Iterator<Item = &str> + '_ {
    let mut rest = locale;
    core::iter::from_fn(move || {
        let cut = rest.rfind(['-', '_'])?;
        rest = &rest[..cut];
        if rest.is_empty() {
            None
        } else {
            Some(rest)
        }
    })
}

/// `tag` as a canonical BCP 47 tag writes its case: the language lower case, a four-letter script
/// Title case, a two-letter region upper case, any other subtag as it is (`DE-de` is `de-DE`,
/// `zh-hans-cn` is `zh-Hans-CN`).
fn canonical_tag_case(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len());
    for (index, subtag) in tag.split('-').enumerate() {
        if index > 0 {
            out.push('-');
        }
        let letters = subtag.bytes().all(|b| b.is_ascii_alphabetic());
        if index == 0 {
            out.push_str(&subtag.to_ascii_lowercase());
        } else if subtag.len() == 4 && letters {
            out.push_str(&subtag[..1].to_ascii_uppercase());
            out.push_str(&subtag[1..].to_ascii_lowercase());
        } else if subtag.len() == 2 && letters {
            out.push_str(&subtag.to_ascii_uppercase());
        } else {
            out.push_str(subtag);
        }
    }
    out
}

/// Check if a string looks like a BCP 47 locale identifier.
fn looks_like_locale(s: &str) -> bool {
    // Simple check: 2-3 letters, optionally followed by '-' and more
    // e.g., "en", "en-US", "zh-Hans-CN"
    let parts: Vec<&str> = s.split('-').collect();
    if parts.is_empty() {
        return false;
    }

    let first = parts[0];
    if first.len() < 2 || first.len() > 3 {
        return false;
    }
    if !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_translation() {
        let localizer = FluentLocalizerHandle::create("en-US", &[]);

        let ftl = r#"
hello = Hello, world!
greeting = Hello, { $name }!
"#;

        assert!(localizer.add_resource("en-US", ftl));

        let empty_args = FmtArgVec::new();
        let result =
            localizer.translate(AzString::from("en-US"), AzString::from("hello"), empty_args);
        assert_eq!(result.as_str(), "Hello, world!");

        let args = FmtArgVec::from_vec(vec![FmtArg {
            key: AzString::from("name"),
            value: FmtValue::Str(AzString::from("Alice")),
        }]);
        let result = localizer.translate(AzString::from("en-US"), AzString::from("greeting"), args);
        assert_eq!(result.as_str(), "Hello, Alice!");
    }

    #[test]
    fn a_fractional_f32_argument_renders_as_written_not_widened() {
        // `FluentArg::F32` is what `with_fluent_args` and `data-l10n-price="0.1"`
        // produce. Widening 0.1f32 to f64 yields 0.10000000149011612, and
        // Fluent prints an f64 with `to_string()` - every digit of it.
        let localizer = FluentLocalizerHandle::create("en-US", &[]);
        assert!(localizer.add_resource("en-US", "price = costs { $amount }\n"));
        let args = FmtArgVec::from_vec(vec![FmtArg {
            key: AzString::from("amount"),
            value: FmtValue::Float(0.1),
        }]);
        let result = localizer.translate(AzString::from("en-US"), AzString::from("price"), args);
        assert_eq!(result.as_str(), "costs 0.1");
    }

    #[test]
    fn a_key_missing_in_a_regional_locale_falls_back_to_its_language() {
        // doc/guide/en/architecture/localization.md, "Fallback Languages": a
        // key missing in `fr-CA` is searched in `fr`. This is also what makes
        // the guide's own setup work: it registers `en` and `de`, while the
        // OS reports `en-US` / `de-DE`.
        let localizer = FluentLocalizerHandle::create("en-US", &[]);
        assert!(localizer.add_resource("fr", "greeting = Bonjour\n"));
        assert!(localizer.add_resource("en", "greeting = Hello\n"));

        let tr = |locale: &str| {
            localizer
                .translate(AzString::from(locale), AzString::from("greeting"), FmtArgVec::new())
                .as_str()
                .to_string()
        };
        assert_eq!(tr("fr-CA"), "Bonjour");
        assert_eq!(tr("fr-Latn-CA"), "Bonjour");
        // A locale with nothing of its own ends at the DEFAULT locale's
        // language (`en-US` -> `en`), not at the raw key.
        assert_eq!(tr("ja-JP"), "Hello");
    }

    #[test]
    fn arguments_attached_to_an_element_reach_its_translated_text() {
        use azul_core::dom::{Dom, FluentArg, FluentArgKV, NodeType};

        let localizer = FluentLocalizerHandle::create("en-US", &[]);
        assert!(localizer.add_resource("en-US", "welcome-greeting = Welcome back, { $userName }!\n"));

        // The guide's own example (localization.md, "Translatable Strings"):
        // the arguments hang on the `<p>`, the key is the text child that
        // `create_p_with_text` makes.
        let mut dom = Dom::create_p_with_text(AzString::tr("welcome-greeting")).with_fluent_args(
            vec![FluentArgKV {
                key: "userName".into(),
                value: FluentArg::String("Alice".into()),
            }],
        );
        translate_texts_in_dom(&mut dom, &localizer, "en-US");

        let text = match &dom.children.as_ref()[0].root.node_type {
            NodeType::Text(t) => t.as_ref().as_str().to_string(),
            other => panic!("expected the text child, got {other:?}"),
        };
        assert_eq!(text, "Welcome back, Alice!");
    }

    #[test]
    fn app_config_check_translations_reports_the_keys_a_locale_lacks() {
        // localization.md, "Translation Completeness":
        //   let report = app_config.check_translations();
        //   if !report.missing_keys.is_empty() { .. }
        use azul_core::{
            resources::AppConfig,
            window::{AzStringPair, StringPairVec},
        };

        let mut app_config = AppConfig {
            fluent_locales: StringPairVec::from_vec(vec![
                AzStringPair::create("en".into(), "greeting = Hello\nfarewell = Bye\n".into()),
                AzStringPair::create("de".into(), "greeting = Hallo\n".into()),
            ]),
            ..AppConfig::default()
        };

        let report = app_config.check_translations();
        assert_eq!(
            report.missing_keys.get("de"),
            Some(&vec!["farewell".to_string()]),
            "{report}"
        );
        assert!(!report.missing_keys.contains_key("en"), "{report}");

        // Complete translations: an empty report.
        app_config.fluent_locales = StringPairVec::from_vec(vec![
            AzStringPair::create("en".into(), "greeting = Hello\n".into()),
            AzStringPair::create("de".into(), "greeting = Hallo\n".into()),
        ]);
        assert!(app_config.check_translations().missing_keys.is_empty());
    }

    #[test]
    fn test_syntax_check() {
        // Valid FTL
        let valid = "hello = Hello, world!";
        assert!(matches!(
            check_fluent_syntax(valid),
            FluentSyntaxCheckResult::Ok
        ));

        // Invalid FTL (missing value)
        let invalid = "hello = ";
        let result = check_fluent_syntax(invalid);
        assert!(matches!(result, FluentSyntaxCheckResult::Errors(_)));
    }

    #[test]
    fn test_locale_extraction() {
        assert_eq!(
            extract_locale_from_path("en-US.fluent"),
            Some("en-US".to_string())
        );
        assert_eq!(
            extract_locale_from_path("en-US/main.fluent"),
            Some("en-US".to_string())
        );
        assert_eq!(
            extract_locale_from_path("locales/de-DE/errors.fluent"),
            Some("de-DE".to_string())
        );
    }

    #[test]
    fn test_looks_like_locale() {
        assert!(looks_like_locale("en"));
        assert!(looks_like_locale("en-US"));
        assert!(looks_like_locale("zh-Hans-CN"));
        assert!(!looks_like_locale("main"));
        assert!(!looks_like_locale("1234"));
    }
}

#[cfg(test)]
mod autotest_generated {
    use super::*;

    // ------------------------------------------------------------------
    // helpers
    // ------------------------------------------------------------------

    static TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temp directory, so that filename-derived locales ("en-US.ftl")
    /// can be used verbatim without colliding between parallel tests.
    fn tmp_dir() -> std::path::PathBuf {
        let n = TMP_COUNTER.fetch_add(1, AtomicOrdering::SeqCst);
        let mut p = std::env::temp_dir();
        p.push(format!("azul_fluent_autotest_{}_{}", std::process::id(), n));
        std::fs::create_dir_all(&p).expect("temp dir");
        p
    }

    fn args_of(pairs: Vec<(&str, FmtValue)>) -> FmtArgVec {
        FmtArgVec::from_vec(
            pairs
                .into_iter()
                .map(|(k, v)| FmtArg {
                    key: AzString::from(k),
                    value: v,
                })
                .collect::<Vec<_>>(),
        )
    }

    fn tr(h: &FluentLocalizerHandle, locale: &str, id: &str) -> String {
        h.translate(AzString::from(locale), AzString::from(id), FmtArgVec::new())
            .as_str()
            .to_string()
    }

    // ------------------------------------------------------------------
    // FluentError::new  (constructor)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_fluent_error_new_preserves_payload_exactly() {
        assert_eq!(FluentError::new("").message.as_str(), "");
        assert_eq!(FluentError::new(String::new()).message.as_str(), "");

        // AzString is length-prefixed, so an interior NUL must survive intact
        let nul = FluentError::new("a\0b");
        assert_eq!(nul.message.as_str(), "a\0b");
        assert_eq!(nul.message.as_str().len(), 3);

        // emoji + combining mark + bidi override + BOM round-trip byte-for-byte
        let uni = "\u{1F600}e\u{0301}\u{202E}\u{FEFF}";
        assert_eq!(FluentError::new(uni).message.as_str(), uni);

        // 1 MiB payload: no truncation, no panic
        let huge = "x".repeat(1024 * 1024);
        let big = FluentError::new(huge.clone());
        assert_eq!(big.message.as_str().len(), huge.len());

        // Clone / PartialEq invariants
        assert_eq!(big.clone(), big);
        assert_ne!(FluentError::new("a"), FluentError::new("b"));
    }

    // ------------------------------------------------------------------
    // FluentSyntaxCheckResult::is_ok / get_errors  (predicate + getter)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_syntax_check_result_predicate_and_getter_stay_dual() {
        let ok = FluentSyntaxCheckResult::Ok;
        assert!(ok.is_ok());
        assert!(matches!(ok.get_errors(), OptionStringVec::None));

        // an *empty* error list is still not "Ok" -- the variant decides, not the count
        let empty_errs = FluentSyntaxCheckResult::Errors(StringVec::from_vec(Vec::new()));
        assert!(!empty_errs.is_ok());
        match empty_errs.get_errors() {
            OptionStringVec::Some(v) => assert_eq!(v.len(), 0),
            OptionStringVec::None => panic!("Errors(_) must yield Some even when empty"),
        }

        let errs = FluentSyntaxCheckResult::Errors(StringVec::from_vec(vec![
            AzString::from("1:1: bad"),
            AzString::from("\u{1F600}"),
        ]));
        assert!(!errs.is_ok());

        // the getter is pure: repeated calls yield identical content and never drain
        match (errs.get_errors(), errs.get_errors()) {
            (OptionStringVec::Some(a), OptionStringVec::Some(b)) => {
                assert_eq!(a.as_slice(), b.as_slice());
                assert_eq!(a.len(), 2);
                assert_eq!(a.as_slice()[1].as_str(), "\u{1F600}");
            }
            _ => panic!("Errors(_) must yield Some"),
        }

        // invariant: is_ok() <=> get_errors() is None
        for r in [FluentSyntaxCheckResult::Ok, errs] {
            let is_none = matches!(r.get_errors(), OptionStringVec::None);
            assert_eq!(r.is_ok(), is_none);
        }
    }

    // ------------------------------------------------------------------
    // looks_like_locale  (private helper)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_looks_like_locale_edge_and_garbage_inputs() {
        for good in ["en", "de", "eng", "en-US", "zh-Hans-CN", "EN-us"] {
            assert!(
                looks_like_locale(good),
                "{good:?} should look like a locale"
            );
        }
        // first subtag must be 2-3 ASCII letters -- everything else is rejected
        for bad in [
            "",
            "e",
            "abcd",
            "main",
            "1234",
            "e2",
            "-",
            "-en",
            " en",
            "en ",
            "\u{1F600}",
            "0",
            "-0",
            "\t",
            "\u{0301}en",
        ] {
            assert!(!looks_like_locale(bad), "{bad:?} must be rejected");
        }

        // LAXNESS (pinned, not endorsed): only the *first* subtag is inspected, so any
        // 2-3 letter word passes -- including numeric-looking literals and source dirs...
        assert!(looks_like_locale("inf"));
        assert!(looks_like_locale("NaN"));
        assert!(looks_like_locale("src"));
        // ...and everything after the first '-' is never validated at all.
        assert!(looks_like_locale("en-!!!!-\u{1F600}"));

        // huge inputs terminate immediately (length check on the first subtag)
        assert!(!looks_like_locale(&"a".repeat(1_000_000)));
        assert!(!looks_like_locale(&"a-".repeat(100_000)));
        assert!(looks_like_locale(&format!("en-{}", "US-".repeat(100_000))));
    }

    // ------------------------------------------------------------------
    // extract_locale_from_path  (parser)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_extract_locale_from_path_rejects_junk_without_panic() {
        // empty / whitespace / garbage / unicode -> None
        for none in [
            "",
            "   ",
            "\t\n",
            "/",
            "//////",
            "!!!.fluent",
            "1234.fluent",
            ".fluent",
            "\u{1F600}/\u{0301}.fluent",
            "valid;garbage.fluent",
        ] {
            assert_eq!(extract_locale_from_path(none), None, "{none:?}");
        }

        // positive controls (the documented cases)
        assert_eq!(
            extract_locale_from_path("en-US.fluent"),
            Some("en-US".to_string())
        );
        assert_eq!(
            extract_locale_from_path("/en-US/main.fluent"),
            Some("en-US".to_string())
        );
        assert_eq!(
            extract_locale_from_path("locales/de-DE/errors.fluent"),
            Some("de-DE".to_string())
        );

        // SHARP EDGE: the directory wins, the filename is ignored entirely
        assert_eq!(
            extract_locale_from_path("de-DE/en-US.fluent"),
            Some("de-DE".to_string())
        );
        // SHARP EDGE: any 2-3 letter directory is taken for a locale
        assert_eq!(
            extract_locale_from_path("src/hello.fluent"),
            Some("src".to_string())
        );
        // SHARP EDGE: trim_end_matches strips *every* trailing ".fluent", not just one
        assert_eq!(
            extract_locale_from_path("en.fluent.fluent.fluent"),
            Some("en".to_string())
        );
        // no extension is required at all
        assert_eq!(extract_locale_from_path("fr"), Some("fr".to_string()));
        assert_eq!(
            extract_locale_from_path("fr-FR/anything.txt"),
            Some("fr-FR".to_string())
        );

        // 1 MiB of path segments: linear, no hang
        let long = format!("{}x.fluent", "a/".repeat(200_000));
        assert_eq!(extract_locale_from_path(&long), None);
        // 10_000 traversal segments are silently ignored
        let deep = format!("{}en-US/x.fluent", "../".repeat(10_000));
        assert_eq!(extract_locale_from_path(&deep), Some("en-US".to_string()));

        // deterministic across calls
        assert_eq!(
            extract_locale_from_path("en-US.fluent"),
            extract_locale_from_path("en-US.fluent")
        );
    }

    // ------------------------------------------------------------------
    // FluentLocaleBundle::new  (parser, private)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_locale_bundle_new_tracks_langid_parse_and_never_panics() {
        let long_lang = "a".repeat(1_000_000);
        let many_subtags = format!("en-{}", "US-".repeat(50_000));
        let cases: Vec<&str> = vec![
            "",
            " ",
            "   ",
            "\t\n",
            "!!!",
            "en US",
            "en-US;garbage",
            "  en-US  ",
            "0",
            "-0",
            "9223372036854775807",
            "NaN",
            "inf",
            "1e309",
            "\u{1F600}",
            "e\u{0301}n-US",
            "en\u{0000}US",
            "en-US\n",
            "en",
            "en-US",
            "zh-Hans-CN",
            "EN-us",
            &long_lang,
            &many_subtags,
        ];
        for c in cases {
            // invariant: a bundle exists exactly when unic-langid accepts the tag,
            // and the outcome is deterministic across calls
            let parses = c.parse::<LanguageIdentifier>().is_ok();
            assert_eq!(
                FluentLocaleBundle::new(c).is_some(),
                parses,
                "bundle/langid disagree for {c:?}"
            );
            assert_eq!(FluentLocaleBundle::new(c).is_some(), parses, "{c:?}");
        }

        // positive controls
        assert!(FluentLocaleBundle::new("en-US").is_some());
        assert!(FluentLocaleBundle::new("en").is_some());
        assert!(FluentLocaleBundle::new("zh-Hans-CN").is_some());
        // unambiguous garbage
        assert!(FluentLocaleBundle::new("!!!").is_none());
        assert!(FluentLocaleBundle::new("en US").is_none());
        assert!(FluentLocaleBundle::new("\u{1F600}").is_none());
        assert!(FluentLocaleBundle::new(&long_lang).is_none());
    }

    // ------------------------------------------------------------------
    // FluentLocaleBundle::add_resource  (parser, private)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_locale_bundle_add_resource_edge_sources() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");

        // an empty source is a valid (empty) FTL resource
        assert!(b.add_resource("").is_ok());
        assert!(b.get_message_ids().is_empty());

        // blank *lines* are valid FTL...
        assert!(b.add_resource("   \n").is_ok());
        assert!(b.add_resource("\n\n\n").is_ok());
        // ...but FTL's blank_inline is SPACE-only and must be terminated by an EOL, so
        // trailing spaces with no newline -- and any tab at all -- are junk.
        assert!(b.add_resource("   ").is_err());
        assert!(b.add_resource("\t").is_err());
        assert!(b.add_resource("\t\n").is_err());

        // garbage / malformed / truncated: Err, never a panic
        for junk in [
            "!!!",
            "= no id",
            "\u{1F600} = x",
            "{",
            "}",
            "hello =",
            "hello = { $x",
            "hello = { $x ->",
            "\0",
            "\u{FEFF}hello = Hello",
        ] {
            assert!(b.add_resource(junk).is_err(), "{junk:?} must not parse");
        }

        // a rejected source is not recorded
        assert!(b.get_message_ids().is_empty());

        // 1 MiB of valid FTL parses without hanging
        let mut big = String::with_capacity(1_200_000);
        for i in 0..40_000 {
            big.push_str(&format!("m{i} = value {i}\n"));
        }
        assert!(b.add_resource(&big).is_ok());
        assert_eq!(b.get_message_ids().len(), 40_000);
        assert!(b.has_message("m39999"));
    }

    // ------------------------------------------------------------------
    // FluentLocaleBundle::format / has_message / get_message_ids
    // ------------------------------------------------------------------

    #[test]
    fn autotest_locale_bundle_format_and_ids_positive_control() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b
            .add_resource("hello = Hello\ngreeting = Hi, { $name }!\n")
            .is_ok());

        assert!(b.has_message("hello"));
        assert!(!b.has_message("nope"));
        assert!(!b.has_message(""));
        assert!(!b.has_message("\u{1F600}"));
        assert!(!b.has_message(&"x".repeat(100_000)));

        assert_eq!(
            b.format("hello", &FmtArgVec::new()).as_deref(),
            Some("Hello")
        );
        assert_eq!(b.format("missing", &FmtArgVec::new()), None);
        assert_eq!(b.format("", &FmtArgVec::new()), None);
        assert_eq!(b.format(&"x".repeat(100_000), &FmtArgVec::new()), None);

        // a supplied arg the message never uses is ignored
        let unused = args_of(vec![("unused", FmtValue::Str(AzString::from("z")))]);
        assert_eq!(b.format("hello", &unused).as_deref(), Some("Hello"));

        // a *missing* arg is rendered as the literal placeholder, never a panic
        assert_eq!(
            b.format("greeting", &FmtArgVec::new()).as_deref(),
            Some("Hi, {$name}!")
        );
        // isolation marks are disabled, so the substitution is byte-exact
        let named = args_of(vec![("name", FmtValue::Str(AzString::from("Alice")))]);
        assert_eq!(b.format("greeting", &named).as_deref(), Some("Hi, Alice!"));

        assert_eq!(
            b.get_message_ids(),
            vec!["hello".to_string(), "greeting".to_string()]
        );
    }

    #[test]
    fn autotest_locale_bundle_format_numeric_extremes_do_not_panic() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b.add_resource("v = ({ $v })\n").is_ok());

        let cases: Vec<FmtValue> = vec![
            FmtValue::Bool(true),
            FmtValue::Bool(false),
            FmtValue::Uchar(0),
            FmtValue::Uchar(u8::MAX),
            FmtValue::Schar(i8::MIN),
            FmtValue::Schar(i8::MAX),
            FmtValue::Ushort(u16::MAX),
            FmtValue::Sshort(i16::MIN),
            FmtValue::Uint(0),
            FmtValue::Uint(u32::MAX),
            FmtValue::Sint(i32::MIN),
            FmtValue::Sint(i32::MAX),
            FmtValue::Ulong(u64::MAX),
            FmtValue::Slong(i64::MIN),
            FmtValue::Slong(i64::MAX),
            FmtValue::Isize(isize::MIN),
            FmtValue::Isize(isize::MAX),
            FmtValue::Usize(0),
            FmtValue::Usize(usize::MAX),
            FmtValue::Float(f32::NAN),
            FmtValue::Float(f32::INFINITY),
            FmtValue::Float(f32::NEG_INFINITY),
            FmtValue::Float(f32::MIN_POSITIVE),
            FmtValue::Float(-0.0),
            FmtValue::Double(f64::NAN),
            FmtValue::Double(f64::INFINITY),
            FmtValue::Double(f64::NEG_INFINITY),
            FmtValue::Double(f64::MAX),
            FmtValue::Double(f64::MIN_POSITIVE),
            FmtValue::Double(-0.0),
            FmtValue::Str(AzString::from("")),
            FmtValue::Str(AzString::from("\u{1F600}e\u{0301}")),
            FmtValue::Str(AzString::from("{ $v }")),
            FmtValue::StrVec(StringVec::from_vec(Vec::new())),
            FmtValue::StrVec(StringVec::from_vec(vec![
                AzString::from("a"),
                AzString::from("b"),
            ])),
        ];
        for v in cases {
            let out = b
                .format("v", &args_of(vec![("v", v.clone())]))
                .expect("message `v` exists, so format() must return Some");
            assert!(
                out.starts_with('(') && out.ends_with(')'),
                "{v:?} formatted to {out:?}"
            );
        }

        // deterministic values
        assert_eq!(
            b.format("v", &args_of(vec![("v", FmtValue::Double(42.0))]))
                .as_deref(),
            Some("(42)")
        );
        assert_eq!(
            b.format("v", &args_of(vec![("v", FmtValue::Bool(true))]))
                .as_deref(),
            Some("(true)")
        );
        assert_eq!(
            b.format("v", &args_of(vec![("v", FmtValue::Slong(1_234_567))]))
                .as_deref(),
            Some("(1234567)")
        );
        // a string vec is joined with ", "
        assert_eq!(
            b.format(
                "v",
                &args_of(vec![(
                    "v",
                    FmtValue::StrVec(StringVec::from_vec(vec![
                        AzString::from("a"),
                        AzString::from("b"),
                    ]))
                )])
            )
            .as_deref(),
            Some("(a, b)")
        );

        // an integer above 2^53 prints its own digits (see `integer_arg`)
        let out = b
            .format("v", &args_of(vec![("v", FmtValue::Slong(i64::MAX))]))
            .expect("some");
        assert_eq!(out, format!("({})", i64::MAX));
    }

    #[test]
    fn integer_args_print_their_own_digits_at_every_size() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b.add_resource("v = ({ $v })\n").is_ok());
        let two_53: i64 = 1 << 53;
        let cases: Vec<(FmtValue, String)> = vec![
            (FmtValue::Slong(0), "0".into()),
            (FmtValue::Slong(-7), "-7".into()),
            (FmtValue::Slong(two_53 - 1), "9007199254740991".into()),
            (FmtValue::Slong(two_53), "9007199254740992".into()),
            (FmtValue::Slong(two_53 + 1), "9007199254740993".into()),
            (FmtValue::Slong(-two_53 - 1), "-9007199254740993".into()),
            (FmtValue::Slong(i64::MAX), "9223372036854775807".into()),
            (FmtValue::Slong(i64::MIN), "-9223372036854775808".into()),
            (FmtValue::Ulong(u64::MAX), "18446744073709551615".into()),
            (FmtValue::Isize(isize::MAX), isize::MAX.to_string()),
            (FmtValue::Isize(isize::MIN), isize::MIN.to_string()),
            (FmtValue::Usize(usize::MAX), usize::MAX.to_string()),
        ];
        for (value, digits) in cases {
            let out = b.format("v", &args_of(vec![("v", value.clone())]));
            assert_eq!(out.as_deref(), Some(format!("({digits})").as_str()), "{value:?}");
        }
    }

    #[test]
    fn plural_selection_over_an_integer_arg_is_exact_up_to_two_to_the_53() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b
            .add_resource("emails = { $count ->\n    [one] one email\n   *[other] many emails\n}\n")
            .is_ok());
        let emails = |value: FmtValue| b.format("emails", &args_of(vec![("count", value)]));
        assert_eq!(emails(FmtValue::Slong(1)).as_deref(), Some("one email"));
        assert_eq!(emails(FmtValue::Ulong(1)).as_deref(), Some("one email"));
        assert_eq!(emails(FmtValue::Isize(1)).as_deref(), Some("one email"));
        assert_eq!(emails(FmtValue::Usize(1)).as_deref(), Some("one email"));
        assert_eq!(emails(FmtValue::Slong(2)).as_deref(), Some("many emails"));
        assert_eq!(emails(FmtValue::Slong(1 << 53)).as_deref(), Some("many emails"));
        // above 2^53 the arg is a string of digits: the default variant answers, and nothing panics
        assert_eq!(emails(FmtValue::Slong(i64::MAX)).as_deref(), Some("many emails"));
        assert_eq!(emails(FmtValue::Ulong(u64::MAX)).as_deref(), Some("many emails"));
    }

    #[test]
    fn autotest_locale_bundle_format_select_expression_nan_and_inf() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b
            .add_resource("emails = { $count ->\n    [one] one email\n   *[other] many emails\n}\n")
            .is_ok());

        assert_eq!(
            b.format("emails", &args_of(vec![("count", FmtValue::Uint(1))]))
                .as_deref(),
            Some("one email")
        );
        assert_eq!(
            b.format("emails", &args_of(vec![("count", FmtValue::Uint(5))]))
                .as_deref(),
            Some("many emails")
        );
        // NaN / +-inf drive the CLDR plural-operand conversion; they must fall through
        // to the default variant rather than panicking inside intl_pluralrules.
        for weird in [
            FmtValue::Double(f64::NAN),
            FmtValue::Double(f64::INFINITY),
            FmtValue::Double(f64::NEG_INFINITY),
            FmtValue::Double(f64::MAX),
            FmtValue::Double(f64::MIN_POSITIVE),
            FmtValue::Float(f32::NAN),
            FmtValue::Slong(i64::MIN),
            FmtValue::Ulong(u64::MAX),
        ] {
            assert_eq!(
                b.format("emails", &args_of(vec![("count", weird.clone())]))
                    .as_deref(),
                Some("many emails"),
                "{weird:?}"
            );
        }
    }

    #[test]
    fn autotest_locale_bundle_format_duplicate_and_bulk_args() {
        let mut b = FluentLocaleBundle::new("en-US").expect("en-US");
        assert!(b.add_resource("v = ({ $v })\n").is_ok());

        // duplicate keys: last write wins (FluentArgs::set overwrites)
        let dup = FmtArgVec::from_vec(vec![
            FmtArg {
                key: AzString::from("v"),
                value: FmtValue::Sint(1),
            },
            FmtArg {
                key: AzString::from("v"),
                value: FmtValue::Sint(2),
            },
        ]);
        assert_eq!(b.format("v", &dup).as_deref(), Some("(2)"));

        // an empty key is legal on the args side but can never be referenced
        let empty_key = args_of(vec![("", FmtValue::Sint(7))]);
        assert_eq!(b.format("v", &empty_key).as_deref(), Some("({$v})"));

        // 10_000 unused args: no panic, no blow-up
        let many = FmtArgVec::from_vec(
            (0..10_000usize)
                .map(|i| FmtArg {
                    key: AzString::from(format!("k{i}")),
                    value: FmtValue::Usize(i),
                })
                .collect::<Vec<_>>(),
        );
        assert_eq!(b.format("v", &many).as_deref(), Some("({$v})"));
    }

    // ------------------------------------------------------------------
    // get_error_position  (numeric)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_get_error_position_boundaries_and_saturation() {
        // zero offset / empty source
        assert_eq!(get_error_position("", 0), (1, 1));
        // an offset far past the end saturates at the final position, never panics
        assert_eq!(get_error_position("", usize::MAX), (1, 1));
        assert_eq!(get_error_position("abc", 0), (1, 1));
        assert_eq!(get_error_position("abc", 1), (1, 2));
        assert_eq!(get_error_position("abc", 3), (1, 4));
        assert_eq!(get_error_position("abc", usize::MAX), (1, 4));

        // '\n' terminates the line it sits on; the column resets afterwards
        assert_eq!(get_error_position("a\nb", 1), (1, 2));
        assert_eq!(get_error_position("a\nb", 2), (2, 1));
        assert_eq!(get_error_position("a\nb", 3), (2, 2));
        assert_eq!(get_error_position("\n\n\n", usize::MAX), (4, 1));
        // CRLF: '\r' is an ordinary column, only '\n' breaks the line
        assert_eq!(get_error_position("a\r\nb", 3), (2, 1));

        // offsets are BYTES but columns are CHARS: an offset landing inside a
        // multi-byte char resolves to the next boundary instead of slicing/panicking
        assert_eq!(get_error_position("\u{1F600}x", 0), (1, 1));
        assert_eq!(get_error_position("\u{1F600}x", 1), (1, 2)); // mid-emoji
        assert_eq!(get_error_position("\u{1F600}x", 3), (1, 2)); // mid-emoji
        assert_eq!(get_error_position("\u{1F600}x", 4), (1, 2));
        assert_eq!(get_error_position("\u{1F600}x", 5), (1, 3));
        // combining marks occupy their own column
        assert_eq!(get_error_position("e\u{0301}", usize::MAX), (1, 3));

        // large inputs: linear scan, no u32 overflow at these sizes
        assert_eq!(
            get_error_position(&"a".repeat(200_000), usize::MAX),
            (1, 200_001)
        );
        assert_eq!(
            get_error_position(&"\n".repeat(200_000), usize::MAX),
            (200_001, 1)
        );
    }

    // ------------------------------------------------------------------
    // check_fluent_syntax / check_fluent_syntax_bytes
    // ------------------------------------------------------------------

    #[test]
    fn autotest_check_fluent_syntax_edge_sources() {
        // an empty source is valid FTL
        assert!(check_fluent_syntax("").is_ok());
        assert!(check_fluent_syntax("hello = Hello, world!").is_ok());
        assert!(check_fluent_syntax("# just a comment\n").is_ok());
        // blank lines are valid...
        assert!(check_fluent_syntax("   \n").is_ok());
        assert!(check_fluent_syntax("\n\n\n").is_ok());
        // ...but unterminated trailing spaces and tabs are junk
        assert!(!check_fluent_syntax("   ").is_ok());
        assert!(!check_fluent_syntax("\t\n").is_ok());

        // garbage / unicode / control chars: deterministic, never a panic
        for src in [
            "\u{1F600}",
            "\u{0301}",
            "\0\0\0",
            "= = =",
            "{{{{",
            "]]]]",
            "-",
            "hello = { $x",
            "valid = 1;garbage",
        ] {
            let a = check_fluent_syntax(src).is_ok();
            let b = check_fluent_syntax(src).is_ok();
            assert_eq!(a, b, "{src:?} must be deterministic");
        }

        // errors are prefixed with the 1-based "line:column: " of the failure
        let r = check_fluent_syntax("ok = 1\nbad line here\n");
        match r.get_errors() {
            OptionStringVec::Some(e) => {
                assert!(!e.is_empty());
                assert!(
                    e.as_slice()[0].as_str().starts_with("2:"),
                    "{:?}",
                    e.as_slice()[0]
                );
            }
            OptionStringVec::None => panic!("expected a syntax error"),
        }

        // 400 KB of valid FTL: parses without hanging
        let mut big = String::with_capacity(600_000);
        for i in 0..40_000 {
            big.push_str(&format!("m{i} = v{i}\n"));
        }
        assert!(check_fluent_syntax(&big).is_ok());

        // many errors in a long source still terminate (note: each error re-scans the
        // whole source to compute its line/column, so this is O(source x errors))
        let mut junky = String::new();
        for i in 0..2_000 {
            junky.push_str(&format!("ok{i} = v\n!!!\n"));
        }
        assert!(!check_fluent_syntax(&junky).is_ok());
    }

    #[test]
    fn autotest_check_fluent_syntax_bytes_invalid_utf8_and_bom() {
        assert!(check_fluent_syntax_bytes(b"").is_ok());
        assert!(check_fluent_syntax_bytes(b"hello = Hello").is_ok());

        // invalid UTF-8 is reported as a single 0:0 error, not a panic
        let r = check_fluent_syntax_bytes(&[0xFF, 0xFE, 0x00]);
        match r.get_errors() {
            OptionStringVec::Some(e) => {
                assert_eq!(e.len(), 1);
                assert!(e.as_slice()[0].as_str().starts_with("0:0: Invalid UTF-8"));
            }
            OptionStringVec::None => panic!("invalid UTF-8 must be an error"),
        }
        // truncated multi-byte sequence
        assert!(!check_fluent_syntax_bytes(&[0xE2, 0x82]).is_ok());

        // SHARP EDGE: a UTF-8 BOM is *not* stripped, so a BOM-prefixed .ftl is junk
        assert!(!check_fluent_syntax_bytes("\u{FEFF}hello = Hello".as_bytes()).is_ok());
    }

    #[test]
    fn autotest_check_fluent_syntax_deep_placeable_nesting_does_not_overflow() {
        // The recursive-descent parser has no depth guard, so the nesting is measured before it
        // is asked (`fluent_size`): the verdict comes on the 2 MiB stack of a test.
        assert!(check_fluent_syntax("m = {{{\"x\"}}}").is_ok());
        let depth = 100_000;
        let src = format!("m = {}\"x\"{}", "{".repeat(depth), "}".repeat(depth));
        assert!(!check_fluent_syntax(&src).is_ok());
    }

    // ------------------------------------------------------------------
    // FluentLocalizerHandle: create / inner / default locale / Clone / Drop
    // ------------------------------------------------------------------

    #[test]
    fn autotest_localizer_default_locale_roundtrip_and_garbage() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert_eq!(h.get_default_locale().as_str(), "en-US");

        // create() validates nothing: any string is stored verbatim
        for junk in ["", "   ", "!!!", "\u{1F600}", "en\0US", "\u{0301}"] {
            let g = FluentLocalizerHandle::create(junk, &[]);
            assert_eq!(g.get_default_locale().as_str(), junk);
        }
        let long = "x".repeat(100_000);
        let g = FluentLocalizerHandle::create(&long, &[]);
        assert_eq!(g.get_default_locale().as_str(), long.as_str());

        // set_default_locale overwrites, and clones share one inner allocation
        h.set_default_locale("de-DE");
        assert_eq!(h.get_default_locale().as_str(), "de-DE");
        let c = h.clone();
        c.set_default_locale("fr-FR");
        assert_eq!(h.get_default_locale().as_str(), "fr-FR");
        assert!(core::ptr::eq(h.inner(), c.inner()));

        assert_eq!(
            FluentLocalizerHandle::default()
                .get_default_locale()
                .as_str(),
            "en-US"
        );
        // Debug takes the same mutex the getter does -- it must not deadlock
        assert!(format!("{h:?}").contains("fr-FR"));
    }

    #[test]
    fn autotest_localizer_clone_drop_refcount_is_sound() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "k = v\n"));

        // 1_000 clones, all dropped: the shared inner must survive
        let clones: Vec<FluentLocalizerHandle> = (0..1_000).map(|_| h.clone()).collect();
        for c in &clones {
            assert_eq!(tr(c, "en-US", "k"), "v");
        }
        drop(clones);
        assert_eq!(tr(&h, "en-US", "k"), "v");

        // the handle is Send + Sync: hammer it from 8 threads
        let shared = h.clone();
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let s = shared.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        let _ = s.add_resource(&format!("l{i}"), &format!("m{i} = v{i}\n"));
                        let _ = s.get_loaded_locales();
                        let _ = s.get_language_info();
                        let _ = tr(&s, "en-US", "k");
                        let _ = s.clone();
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().expect("worker thread panicked");
        }
        assert_eq!(tr(&h, "en-US", "k"), "v");
    }

    // ------------------------------------------------------------------
    // FluentLocalizerHandle::add_resource / add_resource_from_bytes
    // ------------------------------------------------------------------

    #[test]
    fn autotest_localizer_invalid_locale_silently_falls_back_to_an_en_us_bundle() {
        let h = FluentLocalizerHandle::create("en-US", &[]);

        // "!!!" is not a BCP-47 tag: FluentLocaleBundle::new() returns None and the code
        // substitutes an en-US bundle -- stored under the bogus key, reported as success.
        assert!(h.add_resource("!!!", "k = v\n"));
        assert!(h.has_message("!!!", "k"));
        assert_eq!(
            h.get_loaded_locales()
                .iter()
                .map(|s| s.as_str().to_string())
                .collect::<Vec<_>>(),
            vec!["!!!".to_string()]
        );
        assert_eq!(tr(&h, "!!!", "k"), "v");

        // same for the empty locale and for unicode junk
        assert!(h.add_resource("", "e = 1\n"));
        assert!(h.has_message("", "e"));
        assert!(h.add_resource("\u{1F600}", "u = 2\n"));
        assert!(h.has_message("\u{1F600}", "u"));

        // malformed FTL is still rejected
        assert!(!h.add_resource("en-US", "!!!"));
        assert!(!h.add_resource("en-US", "hello ="));
        // an empty source is accepted (it is an empty resource)
        assert!(h.add_resource("en-US", ""));
    }

    #[test]
    fn autotest_localizer_add_resource_from_bytes_rejects_invalid_utf8() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource_from_bytes("en-US", b"k = v\n"));
        assert!(h.has_message("en-US", "k"));
        assert!(h.add_resource_from_bytes("en-US", b""));

        // invalid UTF-8 -> false, nothing registered, no panic
        assert!(!h.add_resource_from_bytes("de-DE", &[0xFF, 0xFF]));
        assert!(!h.add_resource_from_bytes("de-DE", &[0xE2, 0x82]));
        assert!(!h.add_resource_from_bytes("de-DE", &[0x80]));
        // the failed locale was never even created
        assert!(!h.has_message("de-DE", "k"));
        assert_eq!(h.get_loaded_locales().len(), 1);
    }

    #[test]
    fn autotest_localizer_duplicate_ids_rejected_and_partial_adds_go_untracked() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "a = 1\n"));
        // re-defining an existing id is an override error -> false, first definition wins
        assert!(!h.add_resource("en-US", "a = 2\n"));
        assert_eq!(tr(&h, "en-US", "a"), "1");

        // BUG (pinned as current behaviour, NOT endorsed): a resource that redefines one
        // id but also introduces a NEW one is reported as a total failure and is never
        // pushed to `sources` -- yet fluent already registered the new id in the bundle.
        // So `b` is live for translate()/has_message() but invisible to
        // get_language_info(), and export_to_zip() silently drops it.
        assert!(!h.add_resource("en-US", "a = 3\nb = 9\n"));
        assert!(h.has_message("en-US", "b"));
        assert_eq!(tr(&h, "en-US", "b"), "9");

        let info = h.get_language_info();
        assert_eq!(info.len(), 1);
        let ids: Vec<&str> = info[0].message_ids.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            ids,
            vec!["a"],
            "`b` is live in the bundle but missing from the tracked sources"
        );
        assert_eq!(info[0].message_count, 1);

        // ...and it vanishes across an export/re-import round-trip
        let zip = export_to_zip(&h).expect("export");
        let h2 = FluentLocalizerHandle::create("en-US", &[]);
        let r = h2.load_from_zip(&zip);
        assert_eq!(r.files_failed, 0, "{:?}", r.errors);
        assert!(h2.has_message("en-US", "a"));
        assert!(
            !h2.has_message("en-US", "b"),
            "round-trip silently drops the partially-added message"
        );
    }

    // ------------------------------------------------------------------
    // translate / try_translate / fallback chain
    // ------------------------------------------------------------------

    #[test]
    fn autotest_translate_fallback_chain_terminates_on_cycles() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "only-en = EN\n"));
        assert!(h.add_resource("de-DE", "only-de = DE\n"));
        assert!(h.add_resource("de-CH", "only-ch = CH\n"));
        h.set_fallback_chain("de-CH", &["de-DE", "en-US"]);

        assert_eq!(tr(&h, "de-CH", "only-ch"), "CH"); // direct hit
        assert_eq!(tr(&h, "de-CH", "only-de"), "DE"); // first fallback
        assert_eq!(tr(&h, "de-CH", "only-en"), "EN"); // second fallback

        // nothing anywhere -> the message id itself is echoed back
        assert_eq!(tr(&h, "de-CH", "missing"), "missing");
        assert_eq!(tr(&h, "de-CH", ""), "");
        assert_eq!(tr(&h, "de-CH", "\u{1F600}"), "\u{1F600}");
        assert_eq!(tr(&h, "de-CH", "  spaced  "), "  spaced  "); // never trimmed

        // an entirely unknown locale still reaches the default locale
        assert_eq!(tr(&h, "xx-XX", "only-en"), "EN");
        assert_eq!(tr(&h, "", "only-en"), "EN");
        assert_eq!(tr(&h, &"z".repeat(100_000), "only-en"), "EN");

        // an empty chain is a no-op (the default locale still answers, or the id echoes)
        h.set_fallback_chain("de-CH", &[]);
        assert_eq!(tr(&h, "de-CH", "only-de"), "only-de");
        assert_eq!(tr(&h, "de-CH", "only-en"), "EN"); // via the default locale

        // a 10_000-entry chain is walked linearly, then the default locale answers
        let many: Vec<String> = (0..10_000).map(|i| format!("l{i}")).collect();
        let refs: Vec<&str> = many.iter().map(|s| s.as_str()).collect();
        h.set_fallback_chain("zz-ZZ", &refs);
        assert_eq!(tr(&h, "zz-ZZ", "only-en"), "EN");
    }

    #[test]
    fn autotest_translate_fallback_chain_is_one_hop_and_cycle_safe() {
        // default locale deliberately has no bundle, so only the chain can answer
        let g = FluentLocalizerHandle::create("qq-QQ", &[]);
        assert!(g.add_resource("en-US", "only-en = EN\n"));
        assert!(g.add_resource("de-DE", "only-de = DE\n"));
        assert!(g.add_resource("de-CH", "only-ch = CH\n"));
        g.set_fallback_chain("de-CH", &["de-DE"]);
        g.set_fallback_chain("de-DE", &["en-US"]);

        assert_eq!(tr(&g, "de-CH", "only-ch"), "CH"); // direct
        assert_eq!(tr(&g, "de-CH", "only-de"), "DE"); // one hop
                                                      // the chain is NOT transitive: de-CH -> de-DE
                                                      // -> en-US never reaches en-US
        assert_eq!(tr(&g, "de-CH", "only-en"), "only-en");
        // an unreachable default locale simply means the id is echoed back
        assert_eq!(tr(&g, "qq-QQ", "only-en"), "only-en");

        // self-referential and mutually-recursive chains terminate instead of looping
        g.set_fallback_chain("de-DE", &["de-DE"]);
        assert_eq!(tr(&g, "de-DE", "missing"), "missing");
        g.set_fallback_chain("de-CH", &["de-DE"]);
        g.set_fallback_chain("de-DE", &["de-CH"]);
        assert_eq!(tr(&g, "de-CH", "missing"), "missing");
        assert_eq!(tr(&g, "de-DE", "missing"), "missing");
        // ...and the one legal hop across the cycle still resolves
        assert_eq!(tr(&g, "de-CH", "only-de"), "DE");
        assert_eq!(tr(&g, "de-DE", "only-ch"), "CH");
    }

    #[test]
    fn autotest_try_translate_is_strict_about_the_locale_key() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "k = v\n"));

        let empty = FmtArgVec::new();
        assert_eq!(
            h.try_translate("en-US", "k", &empty)
                .map(|s| s.as_str().to_string()),
            Some("v".to_string())
        );
        // no fallback, no normalisation, no trimming: the locale key is a raw string
        assert_eq!(h.try_translate("en", "k", &empty), None);
        assert_eq!(h.try_translate("EN-US", "k", &empty), None);
        assert_eq!(h.try_translate(" en-US ", "k", &empty), None);
        assert_eq!(h.try_translate("", "k", &empty), None);
        assert_eq!(h.try_translate("\u{1F600}", "k", &empty), None);
        assert_eq!(h.try_translate(&"x".repeat(100_000), "k", &empty), None);
        // unknown message in a known locale
        assert_eq!(h.try_translate("en-US", "nope", &empty), None);
        assert_eq!(h.try_translate("en-US", "", &empty), None);
    }

    // ------------------------------------------------------------------
    // has_message / get_loaded_locales / get_language_info / clear_*
    // ------------------------------------------------------------------

    #[test]
    fn autotest_localizer_has_message_edge_inputs() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "k = v\n"));

        assert!(h.has_message("en-US", "k"));
        assert!(!h.has_message("en-US", "K")); // case-sensitive
        assert!(!h.has_message("en-US", "k ")); // never trimmed
        assert!(!h.has_message("en-US", " k"));
        assert!(!h.has_message("en-US", ""));
        assert!(!h.has_message("", "k")); // unknown locale
        assert!(!h.has_message("EN-US", "k")); // locale keys are NOT normalised
        assert!(!h.has_message("en-US", &"k".repeat(100_000)));
        assert!(!h.has_message(&"x".repeat(100_000), "k"));

        // has_message is a pure lookup and must never create a bundle
        assert_eq!(h.get_loaded_locales().len(), 1);
    }

    /// A file of a pack that is far larger than a translation is not taken in, and the others are.
    #[test]
    fn a_huge_file_in_a_pack_of_translations_is_left_out() {
        let comment = |bytes: u64| format!("# {}", "x".repeat(usize::try_from(bytes).unwrap() - 2));
        let pack = |files: Vec<(&str, String)>| {
            create_fluent_zip_from_strings(files.into_iter().map(|(path, text)| (path.to_string(), text)).collect())
                .expect("a pack")
        };

        let zip = pack(vec![
            ("de-DE.fluent", comment(MAX_TRANSLATION_BYTES + 1)),
            ("en-US.fluent", "k = v\n".to_string()),
        ]);
        let h = FluentLocalizerHandle::create("en-US", &[]);
        let r = h.load_from_zip(&zip);
        assert_eq!((r.files_loaded, r.files_failed), (1, 1), "{:?}", r.errors);
        assert!(h.has_message("en-US", "k"));
        assert_eq!(h.get_loaded_locales().len(), 1);

        // Nine files that are each small enough come to the limit of all.
        let names: Vec<String> = (0..9).map(|i| format!("en-US/{i}.fluent")).collect();
        let files = names.iter().enumerate().map(|(i, name)| {
            let key = format!("k{i} = v\n");
            (name.as_str(), key.clone() + &comment(MAX_TRANSLATION_BYTES - key.len() as u64))
        });
        let h = FluentLocalizerHandle::create("en-US", &[]);
        let r = h.load_from_zip(&pack(files.collect()));
        assert_eq!((r.files_loaded, r.files_failed), (8, 1), "{:?}", r.errors);
        assert!(h.has_message("en-US", "k7") && !h.has_message("en-US", "k8"));
    }

    #[test]
    fn autotest_localizer_getters_on_an_empty_instance() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.get_loaded_locales().is_empty());
        assert!(h.get_language_info().is_empty());
        assert_eq!(h.get_default_locale().as_str(), "en-US");
        assert!(!h.has_message("en-US", "anything"));
        assert_eq!(tr(&h, "en-US", "anything"), "anything");
        // exporting nothing yields a valid (empty) archive
        let empty_zip = export_to_zip(&h).expect("empty export");
        let r = h.load_from_zip(&empty_zip);
        assert_eq!((r.files_loaded, r.files_failed), (0, 0));

        // clearing an empty instance is a no-op, not a panic
        h.clear_locale("en-US");
        h.clear_locale("");
        h.clear_locale("\u{1F600}");
        h.clear_all();
        h.clear_all();
        assert!(h.get_loaded_locales().is_empty());
    }

    #[test]
    fn autotest_localizer_clear_locale_and_clear_all() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "k = v\n"));
        assert!(h.add_resource("de-DE", "k = w\n"));
        assert_eq!(h.get_loaded_locales().len(), 2);

        h.clear_locale("fr-FR"); // unknown locale: no-op
        assert_eq!(h.get_loaded_locales().len(), 2);
        h.clear_locale("de-DE");
        assert_eq!(h.get_loaded_locales().len(), 1);
        assert!(!h.has_message("de-DE", "k"));
        assert!(h.has_message("en-US", "k"));
        // clearing resources must not touch the default locale
        assert_eq!(h.get_default_locale().as_str(), "en-US");

        h.clear_all();
        assert!(h.get_loaded_locales().is_empty());
        assert!(h.get_language_info().is_empty());
        // translate degrades to echoing the id...
        assert_eq!(tr(&h, "en-US", "k"), "k");
        // ...and the bundle can be repopulated with a previously-duplicate id
        assert!(h.add_resource("en-US", "k = v2\n"));
        assert_eq!(tr(&h, "en-US", "k"), "v2");
    }

    #[test]
    fn autotest_localizer_get_language_info_reports_ids_per_locale() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        assert!(h.add_resource("en-US", "a = A\nb = B\n"));
        assert!(h.add_resource("de-DE", "c = C\n"));

        let info = h.get_language_info();
        assert_eq!(info.len(), 2);
        // BTreeMap ordering: "de-DE" sorts before "en-US"
        assert_eq!(info[0].locale.as_str(), "de-DE");
        assert_eq!(info[0].message_count, 1);
        assert_eq!(info[1].locale.as_str(), "en-US");
        assert_eq!(info[1].message_count, 2);
        // message_count must always agree with the id list it is derived from
        for i in &info {
            assert_eq!(i.message_count, i.message_ids.len());
        }
        let en: Vec<&str> = info[1].message_ids.iter().map(|s| s.as_str()).collect();
        assert_eq!(en, vec!["a", "b"]);
    }

    // ------------------------------------------------------------------
    // ZIP: create / export / load  (round-trip)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_zip_export_import_roundtrip_is_lossless() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        // two separate sources for one locale -> exported as part_0 / part_1
        assert!(h.add_resource("de-DE", "a = A\n"));
        assert!(h.add_resource("de-DE", "b = B\n"));
        assert!(h.add_resource("en-US", "c = C\n"));

        let bytes = export_to_zip(&h).expect("export");
        let h2 = FluentLocalizerHandle::create("en-US", &[]);
        let res = h2.load_from_zip(&bytes);
        assert_eq!(res.files_failed, 0, "{:?}", res.errors);
        assert_eq!(res.files_loaded, 3);

        for (loc, id, want) in [
            ("de-DE", "a", "A"),
            ("de-DE", "b", "B"),
            ("en-US", "c", "C"),
        ] {
            assert!(h2.has_message(loc, id), "{loc}/{id}");
            assert_eq!(tr(&h2, loc, id), want);
        }
        let mut locales: Vec<String> = h2
            .get_loaded_locales()
            .iter()
            .map(|s| s.as_str().to_string())
            .collect();
        locales.sort();
        assert_eq!(locales, vec!["de-DE".to_string(), "en-US".to_string()]);

        // exporting the re-imported handle produces the same message set again
        let bytes2 = export_to_zip(&h2).expect("re-export");
        let h3 = FluentLocalizerHandle::create("en-US", &[]);
        assert_eq!(h3.load_from_zip(&bytes2).files_loaded, 3);
        assert_eq!(tr(&h3, "de-DE", "b"), "B");
    }

    #[test]
    fn autotest_create_fluent_zip_edge_entries() {
        let h = FluentLocalizerHandle::create("en-US", &[]);

        // an empty archive is valid and loads zero files (and zero failures)
        let empty = create_fluent_zip(Vec::new()).expect("empty zip");
        let r = h.load_from_zip(&empty);
        assert_eq!((r.files_loaded, r.files_failed), (0, 0));
        let r = h.load_from_zip_bytes(&U8Vec::from_vec(empty.clone()));
        assert_eq!((r.files_loaded, r.files_failed), (0, 0));

        // non-.fluent members are skipped silently, not counted as failures
        let zip = create_fluent_zip_from_strings(vec![
            ("README.md".to_string(), "not a translation".to_string()),
            ("en-US.fluent".to_string(), "k = v\n".to_string()),
        ])
        .expect("zip");
        let r = h.load_from_zip(&zip);
        assert_eq!((r.files_loaded, r.files_failed), (1, 0));
        assert_eq!(tr(&h, "en-US", "k"), "v");

        // a .fluent whose path carries no locale is a failure; siblings still load
        let zip = create_fluent_zip_from_strings(vec![
            (
                "whatever-long-name.fluent".to_string(),
                "x = 1\n".to_string(),
            ),
            ("fr-FR.fluent".to_string(), "y = 2\n".to_string()),
        ])
        .expect("zip");
        let r = h.load_from_zip(&zip);
        assert_eq!(r.files_loaded, 1);
        assert_eq!(r.files_failed, 1);
        assert_eq!(r.errors.len(), 1);
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::UnknownLocale(_)
        ));
        assert_eq!(tr(&h, "fr-FR", "y"), "2");

        // ...and an explicit locale override rescues it
        let r = h.load_from_zip_bytes_with_locale(&U8Vec::from_vec(zip), "es-ES");
        assert_eq!(r.files_failed, 0, "{:?}", r.errors);
        assert_eq!(r.files_loaded, 2);
        assert_eq!(tr(&h, "es-ES", "x"), "1");
        assert_eq!(tr(&h, "es-ES", "y"), "2");

        // a member with broken FTL is a Parse failure
        let zip = create_fluent_zip_from_strings(vec![(
            "it-IT.fluent".to_string(),
            "!!! broken\n".to_string(),
        )])
        .expect("zip");
        let r = h.load_from_zip(&zip);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(r.errors.as_slice()[0], FluentLoadError::Parse(_)));

        // a member that is no text is a ReadFile failure; siblings still load
        let zip = crate::zip::zip_create(
            vec![
                ZipFileEntry::file("it-IT.fluent", vec![0xFF, 0xFE, 0x00]),
                ZipFileEntry::file("pt-PT.fluent", b"z = 3\n".to_vec()),
            ],
            &ZipWriteConfig::default(),
        )
        .expect("zip");
        let r = h.load_from_zip(&zip);
        assert_eq!((r.files_loaded, r.files_failed), (1, 1));
        assert!(matches!(r.errors.as_slice()[0], FluentLoadError::ReadFile(_)));
        assert_eq!(tr(&h, "pt-PT", "z"), "3");
    }

    #[test]
    fn autotest_load_from_zip_rejects_malformed_archives() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        for data in [
            &b""[..],
            &b"not a zip at all"[..],
            &[0x50, 0x4B, 0x03, 0x04][..], // truncated local file header
            &[0xFFu8; 64][..],
        ] {
            let r = h.load_from_zip(data);
            assert_eq!(r.files_loaded, 0);
            assert_eq!(r.files_failed, 1);
            assert_eq!(r.errors.len(), 1);
            assert!(matches!(
                r.errors.as_slice()[0],
                FluentLoadError::OpenArchive(_)
            ));
        }

        // a 4 MiB non-zip blob is rejected promptly, not scanned forever
        let big = vec![0u8; 4 * 1024 * 1024];
        let r = h.load_from_zip(&big);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(h.get_loaded_locales().is_empty());
    }

    #[test]
    fn autotest_load_from_path_edge_cases() {
        let h = FluentLocalizerHandle::create("en-US", &[]);
        let dir = tmp_dir();

        // missing file -> ReadFile, no panic
        let missing = dir.join("en-US.fluent");
        let r = h.load_from_path(missing.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::ReadFile(_)
        ));

        // empty path, directory path, NUL-in-path, over-long path: all ReadFile, no panic
        for bad in [
            String::new(),
            dir.to_str().expect("utf8").to_string(),
            "a\0b.fluent".to_string(),
            format!("/{}.fluent", "p".repeat(9_000)),
        ] {
            let r = h.load_from_path(&bad, None);
            assert_eq!(r.files_failed, 1, "{bad:?}");
            assert_eq!(r.files_loaded, 0, "{bad:?}");
        }

        // a real .fluent whose stem is not a locale -> UnknownLocale ...
        let p = dir.join("translations.fluent");
        std::fs::write(&p, b"k = v\n").expect("write");
        let r = h.load_from_path(p.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::UnknownLocale(_)
        ));
        // ... and an override rescues it
        let r = h.load_from_path(p.to_str().expect("utf8"), Some("de-DE"));
        assert_eq!((r.files_loaded, r.files_failed), (1, 0));
        assert_eq!(tr(&h, "de-DE", "k"), "v");

        // unknown extension -> UnknownExtension (the file is read first, then rejected)
        let t = dir.join("en-US.txt");
        std::fs::write(&t, b"k = v\n").expect("write");
        let r = h.load_from_path(t.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::UnknownExtension(_)
        ));

        // no extension at all -> UnknownExtension
        let n = dir.join("en-US");
        std::fs::write(&n, b"k = v\n").expect("write");
        let r = h.load_from_path(n.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::UnknownExtension(_)
        ));

        // invalid UTF-8 in a .ftl -> InvalidUtf8
        let u = dir.join("es-ES.ftl");
        std::fs::write(&u, [0xFFu8, 0xFE, 0xFD]).expect("write");
        let r = h.load_from_path(u.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(
            r.errors.as_slice()[0],
            FluentLoadError::InvalidUtf8(_)
        ));

        // broken FTL in a .ftl -> Parse
        let b = dir.join("fr-FR.ftl");
        std::fs::write(&b, b"!!! broken\n").expect("write");
        let r = h.load_from_path(b.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (0, 1));
        assert!(matches!(r.errors.as_slice()[0], FluentLoadError::Parse(_)));

        // a real .zip on disk loads through the same path
        let z = dir.join("pack.zip");
        let zip = create_fluent_zip_from_strings(vec![(
            "it-IT.fluent".to_string(),
            "k = v\n".to_string(),
        )])
        .expect("zip");
        std::fs::write(&z, &zip).expect("write");
        let r = h.load_from_path(z.to_str().expect("utf8"), None);
        assert_eq!((r.files_loaded, r.files_failed), (1, 0));
        assert_eq!(tr(&h, "it-IT", "k"), "v");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[path = "fluent_test.rs"]
mod fluent_test;
