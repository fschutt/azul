//! An app's words through azul's localization (doc/guide/en/architecture/localization.md).
//!
//! - **The resources:** [`register`] gives the engine (`AppConfig::fluent_locales`) one Fluent
//!   resource per language - appkit's own words ([`APPKIT_EN`], [`APPKIT_DE`]), then the app's
//!   (its `resources/en.ftl`, `resources/de.ftl`) and anything it adds (azcloud-kit's error
//!   table). The engine's window makes ONE localizer of them and translates the DOM with it; the
//!   text that is no DOM text node is said with the same localizer, which the layout pass hands
//!   to [`begin_layout`] (`LayoutCallbackInfo::get_fluent_localizer`) and the engine sets for each
//!   callback, so the words are the window's whatever thread the loop runs on. (On Android the
//!   app's `start()` runs on the thread that loads the library and the loop on the activity's
//!   thread: resources kept by `start()` on its own thread are not the loop's.)
//! - **DOM text:** [`tr`] marks a key (`AzString::tr`): the layout pass translates it into the
//!   window's language. [`span`] is a key with arguments (`with_fluent_args`), [`text_dom`] a
//!   [`Text`].
//! - **A widget's words** (a button's, a ribbon's, a segmented control's label): [`label`] says
//!   a key here, in the language of the layout pass - widgets measure, wrap and join their
//!   labels (a ribbon's two-line label, "Copy options" of a split button), which would take a
//!   key apart - and passes plain words (an app not localized yet) as they are.
//! - **Text that is no DOM text node** (a window title, a menu entry, an accessible name, a
//!   tooltip, a placeholder): [`t`] / [`t_args`] / [`t_text`] in the language of the layout
//!   pass, which an app's layout callback names first ([`begin_layout`] - asking for it makes
//!   the layout depend on the language, so a switch builds it again).
//! - **Words said in a callback** (a notice, a window title, the name of a list a job's answer
//!   creates): the same [`t`] / [`t_args`] / [`t_text`], with no special code. The engine sets
//!   the words of the callback's own window for the whole call
//!   (`FluentLocalizerHandle::of_running_callback`): its language and its localizer. They are
//!   right on every thread, before the first layout pass (a job's answer on a phone comes
//!   first), and in a second window that speaks another language. [`translate`] /
//!   [`translate_text`] (`CallbackInfo::translate`) say the same words from the info, for
//!   code that has it. A language the callback switches itself (`CallbackInfo::set_locale`) is
//!   in force after the callback returns, not in it.
//! - **A thread that is neither**: a worker thread has no window. [`Voice::here`] on the UI
//!   thread and [`Voice::adopt`] on the worker hand it the words. A [`t`] with no words at all
//!   is a bug in the app, not a missing translation. In a debug build and in a test it panics
//!   with a line that names the key and the thread. In a release build it logs `[l10n]` once per
//!   key and thread ([`context_problems`] lists them) and says the key as the last resort.
//!   [`deny_missing_words`] makes a release thread panic too.
//! - **The language:** the engine's (the system's), or the Language setting / `--language`
//!   (`ui` applies it with `CallbackInfo::set_locale`). The words said in `start()`, before a
//!   window exists, are in the system's language too: [`register`] hands the thread the language
//!   of the app's config ([`follow_system`]), and a language the app chose first
//!   ([`set_locale`]) stays. The phones tell it too: Android's Java shell puts the phone's
//!   language in the environment before the library loads (`AZ_SYSTEM_LANGUAGE`), iOS reads
//!   `NSLocale.preferredLanguages`. An Android app with no Java shell says English until the
//!   first callback says the window's words.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use azul::{
    fluent::{FluentArg, FluentArgKV, FluentLocalizerHandle},
    fmt::{FmtArg, FmtValue},
    prelude::*,
    str::{String as AzString, StringPair},
    vec::{DomVec, FluentArgKVVec, FmtArgVec, StringPairVec, StringVec},
    widgets::{MoneyCurrency, MoneyInput, MoneyLocale},
};

pub use azul_pim::said::{Said, SaidArg};

pub use crate::phrase::{Arg, Part, Phrase, Text};

/// appkit's own words (the settings page, the About box), in English.
pub const APPKIT_EN: &str = include_str!("../resources/en.ftl");
/// appkit's own words in German.
pub const APPKIT_DE: &str = include_str!("../resources/de.ftl");

/// What [`t`] says its words with on a thread that has no callback running: a localizer and the
/// language of the pass.
///
/// [`t`] is a free function, so the thread has to carry what it needs. This is a COPY of what
/// the window holds (a counted handle of the window's localizer, a language tag), never the owner:
/// [`begin_layout`] sets it from the window at every layout pass, so the loop's thread says the
/// window's words whichever thread the app started on. In a callback the engine's words come
/// first ([`words_here`]); this is what the rest has: a layout pass, a worker thread, a test.
struct Context {
    /// The window's localizer, or the one [`keep`] made of resources (a test, a thread no pass
    /// has run on).
    localizer: Option<FluentLocalizerHandle>,
    /// The language of the layout pass ([`begin_layout`]).
    locale: String,
    /// The keys this thread said with no words at all, each reported once ([`context_problems`]).
    reported: BTreeSet<String>,
    /// Whether a [`t`] with no words panics instead of logging: on in a build with debug
    /// assertions (a debug build, a test), off in a release build, until [`deny_missing_words`].
    strict: bool,
    /// appkit's own words alone, for a [`t`] that has no words (made once, on the first).
    own: Option<FluentLocalizerHandle>,
    /// Whether the app picked the language itself ([`set_locale`]): [`register`] and
    /// [`follow_system`] leave a chosen language alone.
    chosen: bool,
}

thread_local! {
    /// The thread's [`Context`], the only per-thread state of this module.
    static CONTEXT: RefCell<Context> = RefCell::new(Context {
        localizer: None,
        locale: String::from("en-US"),
        reported: BTreeSet::new(),
        strict: cfg!(debug_assertions),
        own: None,
        chosen: false,
    });
}

/// The words [`t`] says here: a language and a localizer, and where they came from.
struct Words {
    locale: String,
    localizer: Option<FluentLocalizerHandle>,
    /// Whether a callback is running: its window's words, which the engine set for the call.
    in_callback: bool,
}

/// The words of a callback that is running, or the thread's own.
///
/// `running_locale` and `running_localizer` are what the engine says of the callback running on
/// this thread (`FluentLocalizerHandle::locale_of_running_callback` and `of_running_callback`),
/// `thread` what the thread kept. A callback says its window's language whatever the thread says;
/// a window whose app registered no translations has no localizer, and then the resources the
/// thread kept are the app's words.
fn choose_words(
    running_locale: Option<String>,
    running_localizer: Option<FluentLocalizerHandle>,
    thread: &Context,
) -> Words {
    match running_locale {
        Some(locale) => Words {
            locale,
            localizer: running_localizer.or_else(|| thread.localizer.clone()),
            in_callback: true,
        },
        None => Words {
            locale: thread.locale.clone(),
            localizer: thread.localizer.clone(),
            in_callback: false,
        },
    }
}

/// The words [`t`] says here ([`choose_words`] of what the engine and the thread have).
fn words_here() -> Words {
    let locale = running_locale();
    // The localizer is asked for only inside a callback.
    let localizer = locale
        .as_ref()
        .and_then(|_| FluentLocalizerHandle::of_running_callback().into_option());
    CONTEXT.with(|c| choose_words(locale, localizer, &c.borrow()))
}

/// The language of the callback running on this thread, `None` outside one.
fn running_locale() -> Option<String> {
    FluentLocalizerHandle::locale_of_running_callback()
        .into_option()
        .map(|locale| locale.as_str().to_string())
}

/// The resources per language: appkit's first, then `resources` in their order, each
/// language's joined into one resource; English first (the engine's fallback).
#[must_use]
pub fn sources(resources: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut by_tag: BTreeMap<String, String> = BTreeMap::new();
    by_tag.insert(String::from("en"), APPKIT_EN.to_string());
    by_tag.insert(String::from("de"), APPKIT_DE.to_string());
    for (tag, source) in resources {
        let joined = by_tag.entry((*tag).to_string()).or_default();
        if !joined.is_empty() && !joined.ends_with('\n') {
            joined.push('\n');
        }
        joined.push_str(source);
    }
    let mut out: Vec<(String, String)> = by_tag.into_iter().collect();
    out.sort_by_key(|(tag, _)| tag.as_str() != "en");
    out
}

/// Gives the engine the app's resources ([`sources`]: appkit's, then `resources`, e.g.
/// `[("en", include_str!("../resources/en.ftl")), ("de", ...)]`); the engine's window makes its
/// localizer of them. Also made into a localizer for [`t`] on this thread, for the words said
/// before a window's first layout pass has handed over its own ([`begin_layout`]), in the
/// system's language (`config.system_style`) unless the app chose one ([`follow_system`]): a
/// blank document's title made in `start()` is in the language of the desktop. Called once
/// where the app builds its `AppConfig`.
pub fn register(config: &mut AppConfig, resources: &[(&str, &str)]) {
    let sources = sources(resources);
    config.fluent_locales = StringPairVec::from_vec(
        sources
            .iter()
            .map(|(tag, source)| StringPair::create(tag.as_str(), source.as_str()))
            .collect(),
    );
    keep(&sources);
    follow_system(config.system_style.language.id.as_str());
}

/// This thread says its words in `system`, the system's language (a BCP 47 tag, `de-DE`), unless
/// the app chose its own with [`set_locale`] (the Language setting, `--language`). An empty tag
/// says nothing about the system's language and changes nothing. [`register`] does this with the
/// language of the app's config; code that runs before a config exists asks the system itself.
pub fn follow_system(system: &str) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        if !c.chosen && !system.is_empty() {
            c.locale.clear();
            c.locale.push_str(system);
        }
    });
}

/// Makes a localizer of `sources` for [`t`] on this thread (without a window: a test, the thread
/// that starts an app, until a layout pass hands it the window's).
pub fn keep(sources: &[(String, String)]) {
    let localizer = FluentLocalizerHandle::default();
    for (tag, source) in sources {
        let _ = localizer.add_resource(tag.as_str(), source.as_str());
    }
    CONTEXT.with(|c| c.borrow_mut().localizer = Some(localizer));
}

/// Whether two handles are the one localizer (the counted reference is the same).
fn same_localizer(a: Option<&FluentLocalizerHandle>, b: Option<&FluentLocalizerHandle>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.ptr == b.ptr,
        (None, None) => true,
        _ => false,
    }
}

/// A thread's language and words, for a worker thread that writes words itself (a printout laid
/// out off the UI thread): [`Voice::here`] on the UI thread, [`Voice::adopt`] on the worker, and
/// the worker's [`t`] says what the UI thread's would. (A worker's answers for the UI stay keys
/// or [`Text`]s, said by the UI thread.) A voice brings the localizer along (a counted handle,
/// `Send` and `Sync`); two voices are equal when they speak one language with the same localizer:
/// a printout made in another language is another printout.
#[derive(Clone)]
pub struct Voice {
    locale: String,
    localizer: Option<FluentLocalizerHandle>,
}

impl Voice {
    /// This thread's language ([`locale`]) and localizer: the window's of the callback that is
    /// running, else what the thread says.
    #[must_use]
    pub fn here() -> Self {
        let words = words_here();
        Self {
            locale: words.locale,
            localizer: words.localizer,
        }
    }

    /// This thread says its words as the voice's thread does: its localizer, in its language.
    pub fn adopt(&self) {
        CONTEXT.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(localizer) = &self.localizer {
                if !same_localizer(c.localizer.as_ref(), Some(localizer)) {
                    c.localizer = Some(localizer.clone());
                }
            }
            c.locale.clone_from(&self.locale);
        });
    }
}

impl PartialEq for Voice {
    fn eq(&self, other: &Self) -> bool {
        self.locale == other.locale
            && same_localizer(self.localizer.as_ref(), other.localizer.as_ref())
    }
}

impl Eq for Voice {}

/// The language alone: the resources are long.
impl std::fmt::Debug for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Voice")
            .field("locale", &self.locale)
            .finish_non_exhaustive()
    }
}

/// At the start of an app's layout callback: the window's language and words for [`t`] in this
/// pass - the window's own localizer ([`enter_layout`]), so they are the window's on whatever
/// thread the loop runs. Asking for the language makes the layout depend on it: a language
/// switch builds it again.
pub fn begin_layout(info: &LayoutCallbackInfo) {
    let locale = info.get_locale();
    enter_layout(locale.as_str(), info.get_fluent_localizer().into_option());
}

/// What [`begin_layout`] does with what a layout pass hands over (a test hands it by hand): this
/// thread says `locale`, and - when the window has one - the window's `localizer`, which is
/// kept instead of the thread's own unless it is the same.
pub fn enter_layout(locale: &str, window_localizer: Option<FluentLocalizerHandle>) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        c.locale.clear();
        c.locale.push_str(locale);
        if let Some(window) = window_localizer {
            if !same_localizer(c.localizer.as_ref(), Some(&window)) {
                c.localizer = Some(window);
            }
        }
    });
}

/// The language [`t`] translates into, chosen by the app (the Language setting, `--language`, a
/// test): [`register`] and [`follow_system`] leave it. A layout pass sets the window's language
/// without choosing it ([`begin_layout`]).
pub fn set_locale(locale: &str) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        c.locale.clear();
        c.locale.push_str(locale);
        c.chosen = true;
    });
}

/// The language [`t`] translates into: the window's of the callback that is running, else the
/// layout pass's.
#[must_use]
pub fn locale() -> String {
    running_locale().unwrap_or_else(|| CONTEXT.with(|c| c.borrow().locale.clone()))
}

/// The keys this thread said with no words at all, in the order of the alphabet: the same
/// lines that were logged as `[l10n]`, for a test or a gate that has to fail on them.
#[must_use]
pub fn context_problems() -> Vec<String> {
    CONTEXT.with(|c| c.borrow().reported.iter().cloned().collect())
}

/// From now on a [`t`] on this thread that has no words at all panics instead of logging, in a
/// release build too (a debug build and a test do from the start): a gate that must not say a
/// key without a window's words.
pub fn deny_missing_words() {
    CONTEXT.with(|c| c.borrow_mut().strict = true);
}

/// A test of what a release build does: this thread says the key and logs, as a release build
/// does, instead of panicking (a worker that speaks before it adopts a [`Voice`]).
#[cfg(test)]
pub(crate) fn lenient() {
    CONTEXT.with(|c| c.borrow_mut().strict = false);
}

/// Whether `text` is a key (`kit-general-theme`): lowercase letters, digits and hyphens, at
/// least one hyphen.
#[must_use]
pub fn is_key(text: &str) -> bool {
    text.contains('-')
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A DOM text in the window's language: the key, which the layout pass translates.
#[must_use]
pub fn tr(key: &str) -> AzString {
    AzString::tr(key)
}

/// A widget's label: a key said in the language of the layout pass ([`t`]), plain words (an
/// app not localized yet) as they are.
#[must_use]
pub fn label(text: &str) -> AzString {
    AzString::from(t_label(text))
}

/// The labels as a `StringVec` (a segmented control's choices, a drop-down's), each a
/// [`label`].
#[must_use]
pub fn labels(texts: &[&str]) -> StringVec {
    StringVec::from_vec(texts.iter().map(|text| label(text)).collect())
}

/// A span of the key `key` with `args` (the layout pass translates it with them).
#[must_use]
pub fn span(key: &str, args: &[(&str, Arg)]) -> Dom {
    let span = Dom::create_span_with_text(tr(key));
    if args.is_empty() {
        span
    } else {
        span.with_fluent_args(fluent_args(args))
    }
}

/// A span of `phrase`.
#[must_use]
pub fn phrase_dom(phrase: &Phrase) -> Dom {
    let args: Vec<(&str, Arg)> = phrase
        .args
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    span(&phrase.key, &args)
}

/// `text` as DOM: a span per part (one part: that span).
#[must_use]
pub fn text_dom(text: &Text) -> Dom {
    let mut spans: Vec<Dom> = text
        .parts
        .iter()
        .map(|part| match part {
            Part::Plain(words) => Dom::create_span_with_text(AzString::from(words.as_str())),
            Part::Phrase(phrase) => phrase_dom(phrase),
        })
        .collect();
    if spans.len() == 1 {
        return spans.remove(0);
    }
    Dom::create_span().with_children(DomVec::from_vec(spans))
}

/// `args` as a DOM node's Fluent arguments.
#[must_use]
pub fn fluent_args(args: &[(&str, Arg)]) -> FluentArgKVVec {
    FluentArgKVVec::from_vec(
        args.iter()
            .map(|(key, value)| FluentArgKV {
                key: AzString::from(*key),
                value: match value {
                    Arg::Str(text) => FluentArg::String(AzString::from(text.as_str())),
                    Arg::Word { key, fallback } => {
                        FluentArg::String(AzString::from(word(key, fallback)))
                    }
                    Arg::Int(count) => FluentArg::I32(
                        i32::try_from(*count).unwrap_or(if *count < 0 { i32::MIN } else { i32::MAX }),
                    ),
                },
            })
            .collect(),
    )
}

/// The message `key` in the language of the layout pass, for text that is no DOM text node
/// (a window title, a menu entry, an accessible name, a tooltip); the key without resources.
#[must_use]
pub fn t(key: &str) -> String {
    t_args(key, &[])
}

/// [`t`] with arguments.
#[must_use]
pub fn t_args(key: &str, args: &[(&str, Arg)]) -> String {
    // The words of the arguments first: a word argument is a message of its own (and says
    // itself with the context, which no borrow may be held across).
    let args = fmt_args(args);
    let words = words_here();
    let localizer = match words.localizer {
        Some(localizer) => localizer,
        None => {
            // No window's words and nothing kept: appkit's own words at least, the key where
            // they have no message - and the app is told.
            missing_words(key, words.in_callback);
            own_words()
        }
    };
    localizer
        .translate(words.locale.as_str(), key, args)
        .as_str()
        .to_string()
}

/// appkit's own words alone as a localizer, made on the first call of the thread.
fn own_words() -> FluentLocalizerHandle {
    if let Some(own) = CONTEXT.with(|c| c.borrow().own.clone()) {
        return own;
    }
    let own = FluentLocalizerHandle::default();
    for (tag, source) in sources(&[]) {
        let _ = own.add_resource(tag.as_str(), source.as_str());
    }
    CONTEXT.with(|c| c.borrow_mut().own = Some(own.clone()));
    own
}

/// A [`t`] that has no words at all: a panic in a build with debug assertions and for a thread
/// that [`deny_missing_words`]; else logged once per key and thread (`[l10n]`) and kept for
/// [`context_problems`]. It is a bug of the app, not a missing translation: the resources are
/// in the window, and the words never reached the thread that asked.
fn missing_words(key: &str, in_callback: bool) {
    let (first, strict) = CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        (c.reported.insert(key.to_string()), c.strict)
    });
    let thread = std::thread::current();
    let line = format!(
        "[l10n] `{key}` said with no words on thread {}: {}; say it in a callback or a layout \
         pass (the engine hands those the window's words), give a worker thread the UI \
         thread's `Voice`, or keep the app's words on the thread (`l10n::keep`, in a test the \
         app's `in_english()`); a release build says the key",
        thread.name().unwrap_or("(unnamed)"),
        if in_callback {
            "the window of this callback has no resources and the thread kept none"
        } else {
            "it is no callback and no layout pass, and the thread kept no resources"
        },
    );
    assert!(!strict, "{line}");
    if first {
        eprintln!("{line}");
    }
}

/// The message `key` in the language of the layout pass, `fallback` when the resources have
/// none (an [`Arg::Word`], a kit word outside a window).
fn word(key: &str, fallback: &str) -> String {
    let said = t(key);
    if said == key {
        fallback.to_string()
    } else {
        said
    }
}

/// [`t`] of a [`label`]: a key translated, plain words as they are.
#[must_use]
pub fn t_label(text: &str) -> String {
    if is_key(text) {
        t(text)
    } else {
        text.to_string()
    }
}

/// An app's own word for a thing it keys by its English name (a category of its Options,
/// `View`, which is the category's DOM id and `open_settings`' argument too): the message
/// `<app>-<what>-<name>` of the app's resources (`azdrive-category-view`; the app's and the
/// name's letters and digits, lower case, a hyphen for each run of others) in the language of
/// the layout pass; the name as it is when the app has no such message.
#[must_use]
pub fn named(app: &str, what: &str, name: &str) -> String {
    word(&named_key(app, what, name), name)
}

/// The key [`named`] looks `name` up by: `<app>-<what>-<name>` (`azdrive-category-view`) - for
/// a worker thread's [`Arg::word`], which has no resources.
#[must_use]
pub fn named_key(app: &str, what: &str, name: &str) -> String {
    format!("{}-{what}-{}", slug(app, false), slug(name, true))
}

/// An app's own sentence of the kit's pages (the About page's summary): the message
/// `<app>-<what>` of the app's resources (`azdrive-about-summary`) in the language of the
/// layout pass, else `fallback` (the words the app gave the kit).
#[must_use]
pub fn app_word(app: &str, what: &str, fallback: &str) -> String {
    word(&format!("{}-{what}", slug(app, false)), fallback)
}

/// `n` with its digits grouped by threes as the language of the layout pass groups them
/// (`kit-number-group-separator`: 1,234,567 in English, 1.234.567 in German). Fluent formats a
/// number without grouping, so a count shown big is handed to a message as this text (and as
/// the number, for the plural form).
#[must_use]
pub fn grouped(n: u64) -> String {
    let separator = word("kit-number-group-separator", ",");
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * separator.len());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(&separator);
        }
        out.push(c);
    }
    out
}

/// A number written with a decimal point (`1.5 TB`, `7.5`) with the decimal mark of the
/// language of the layout pass (`kit-number-decimal-separator`: 1.5 in English, 1,5 in German):
/// a point between two digits. For a text without grouped digits.
#[must_use]
pub fn decimal(text: &str) -> String {
    let mark = word("kit-number-decimal-separator", ".");
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let digit = |at: Option<usize>| {
            at.and_then(|at| chars.get(at))
                .is_some_and(char::is_ascii_digit)
        };
        if c == '.' && digit(i.checked_sub(1)) && digit(Some(i + 1)) {
            out.push_str(&mark);
        } else {
            out.push(c);
        }
    }
    out
}

/// `cents` - minor units - of `currency` (`EUR`) as the language of the layout pass writes money:
/// the currency's own decimals (ISO 4217: none for the yen, three for the Kuwaiti dinar), the
/// locale's decimal mark and grouping (azul's `MoneyLocale`, which knows lakhs and crores), and
/// the currency where the language puts it (`kit-money`): `EUR 1,234.50` in English,
/// `1.234,50 EUR` in German, `JPY 160`.
#[must_use]
pub fn money(cents: u64, currency: &str) -> String {
    // The contract's table (X-DELTA-AZDRIVE-MONEY-9): the widget's `MoneyCurrency::from_code` knew
    // five zero-decimal currencies where ISO 4217 has seventeen, and wrote a price in the CFA
    // franc a hundred times lower than the charge.
    let digits = u8::try_from(azlin_contract::minor_digits(currency)).unwrap_or(u8::MAX);
    let number = MoneyInput::format_amount(
        i64::try_from(cents).unwrap_or(i64::MAX),
        MoneyCurrency::create("", "", digits),
        MoneyLocale::from_tag(locale().as_str()),
    );
    let amount = number.as_str().to_string();
    let said = t_args(
        "kit-money",
        &[
            ("amount", Arg::from(amount.as_str())),
            ("currency", Arg::from(currency)),
        ],
    );
    if said == "kit-money" {
        format!("{currency} {amount}")
    } else {
        said
    }
}

/// How a date is written ([`date_text`]): the styles the apps' views, lists and headers use, a
/// message of the kit's each (`kit-date-style-*`), the names the kit's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    /// Wednesday, 30 September 2026.
    DayLong,
    /// September 2026.
    MonthYear,
    /// 30 September 2026.
    Date,
    /// 30 September.
    DayMonth,
    /// Wednesday 30 September.
    WeekdayDayMonth,
    /// Wednesday.
    Weekday,
    /// Wed 30.
    ShortWeekdayDay,
    /// Wed 30 Sep.
    ShortDate,
    /// 30 Sep.
    DayShortMonth,
    /// 30 (a range's first day in its month: 28 - 30 September).
    DayOnly,
    /// Wed 30 Sep 2026 (a day not of this year).
    ShortDateYear,
    /// Wednesday 30 September 2026 (a day heading not of this year).
    WeekdayDate,
    /// 30 Sep 2026 (a day not of this year, in a column that is short of room).
    DayShortMonthYear,
    /// Wednesday 30 (a day of the last week, said in full).
    WeekdayDay,
}

impl DateStyle {
    fn key(self) -> &'static str {
        match self {
            DateStyle::DayLong => "kit-date-style-day-long",
            DateStyle::MonthYear => "kit-date-style-month-year",
            DateStyle::Date => "kit-date-style-date",
            DateStyle::DayMonth => "kit-date-style-day-month",
            DateStyle::WeekdayDayMonth => "kit-date-style-weekday-day-month",
            DateStyle::Weekday => "kit-date-style-weekday",
            DateStyle::ShortWeekdayDay => "kit-date-style-short-weekday-day",
            DateStyle::ShortDate => "kit-date-style-short-date",
            DateStyle::DayShortMonth => "kit-date-style-day-short-month",
            DateStyle::DayOnly => "kit-date-style-day-only",
            DateStyle::ShortDateYear => "kit-date-style-short-date-year",
            DateStyle::WeekdayDate => "kit-date-style-weekday-date",
            DateStyle::DayShortMonthYear => "kit-date-style-day-short-month-year",
            DateStyle::WeekdayDay => "kit-date-style-weekday-day",
        }
    }
}

/// The weekdays' and months' words of the kit's resources (azul-pim names the same ids:
/// `dates::weekday_message_id`, `month_message_id`, `month_short_message_id`).
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// The date `year`-`month`-`day` (`weekday` from Monday: 0 to 6) in `style`, as the language of
/// the layout pass writes it: `Wednesday, 30 September 2026`, `Mittwoch, 30. September 2026`.
#[must_use]
pub fn date_text(style: DateStyle, year: i32, month: u32, day: u32, weekday: u32) -> String {
    let weekday = WEEKDAYS[(weekday % 7) as usize];
    let month_name = MONTHS[(month.clamp(1, 12) - 1) as usize];
    let short_weekday = t(&format!("kit-weekday-short-{}", &weekday[..3]));
    let short_month = t(&format!("kit-month-short-{}", &month_name[..3]));
    t_args(
        style.key(),
        &[
            ("weekday", Arg::from(t(&format!("kit-weekday-{weekday}")))),
            ("wd", Arg::from(short_weekday)),
            ("day", Arg::from(day)),
            ("month", Arg::from(t(&format!("kit-month-{month_name}")))),
            ("mon", Arg::from(short_month)),
            ("year", Arg::from(year)),
        ],
    )
}

/// The short date of a list's date column: `day` as it is written when it is `today`. Under "Last Week" the weekday and the
/// day (`Sat 6`, `Sa. 6.`), before that the day and the month (`7 Dec`, `7. Dez.`), with the year when the day is not of
/// this year (`7 Dec 2025`). The heading over the rows says the rest. A list writes the time for the days of this week
/// (`azul_pim::dates::date_group`); this is the date for the days before.
#[must_use]
pub fn short_date(day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    use azul_pim::dates::{date_group, DateGroup};
    use chrono::Datelike;
    let style = if date_group(day, today) == DateGroup::LastWeek {
        DateStyle::ShortWeekdayDay
    } else if day.year() == today.year() {
        DateStyle::DayShortMonth
    } else {
        DateStyle::DayShortMonthYear
    };
    date_text(style, day.year(), day.month(), day.day(), day.weekday().num_days_from_monday())
}

/// [`short_date`] with the names in full, for a screen reader and for a tooltip: `Thursday 4`, `4 December`, `4 December 2025`.
#[must_use]
pub fn spoken_date(day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    use azul_pim::dates::{date_group, DateGroup};
    use chrono::Datelike;
    let style = if date_group(day, today) == DateGroup::LastWeek {
        DateStyle::WeekdayDay
    } else if day.year() == today.year() {
        DateStyle::DayMonth
    } else {
        DateStyle::Date
    };
    date_text(style, day.year(), day.month(), day.day(), day.weekday().num_days_from_monday())
}

/// Words azul-pim knows to say ([`Said`]: a message of these resources and its arguments, such
/// as a repeat rule's description) in the language of the layout pass.
#[must_use]
pub fn t_said(said: &Said) -> String {
    let args: Vec<(&str, Arg)> = said
        .args
        .iter()
        .map(|(name, value)| (*name, said_arg(value)))
        .collect();
    t_args(said.id, &args)
}

fn said_arg(value: &SaidArg) -> Arg {
    use chrono::Datelike;
    let day = |style, date: &chrono::NaiveDate| {
        date_text(
            style,
            date.year(),
            date.month(),
            date.day(),
            date.weekday().num_days_from_monday(),
        )
    };
    match value {
        SaidArg::Number(n) => Arg::from(*n),
        SaidArg::Said(said) => Arg::from(t_said(said)),
        SaidArg::List(items) => Arg::from(and_list(items.iter().map(t_said).collect())),
        SaidArg::DayMonth(date) => Arg::from(day(DateStyle::DayMonth, date)),
        SaidArg::Date(date) => Arg::from(day(DateStyle::Date, date)),
    }
}

/// `items` as a list in the language of the layout pass: "a, b and c" (`kit-list-and`), one
/// as it is, none empty.
#[must_use]
pub fn and_list(mut items: Vec<String>) -> String {
    let Some(last) = items.pop() else {
        return String::new();
    };
    if items.is_empty() {
        return last;
    }
    t_args(
        "kit-list-and",
        &[
            ("first", Arg::from(items.join(", "))),
            ("last", Arg::from(last)),
        ],
    )
}

/// `text`'s letters and digits in lower case; `hyphens`: a hyphen for each run of others.
fn slug(text: &str, hyphens: bool) -> String {
    let mut slug = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if hyphens && !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_string()
}

/// `text` in the language of the layout pass.
#[must_use]
pub fn t_text(text: &Text) -> String {
    let mut out = String::new();
    for part in &text.parts {
        match part {
            Part::Plain(words) => out.push_str(words),
            Part::Phrase(phrase) => out.push_str(&t_phrase(phrase)),
        }
    }
    out
}

/// `phrase` in the language of the layout pass.
#[must_use]
pub fn t_phrase(phrase: &Phrase) -> String {
    let args: Vec<(&str, Arg)> = phrase
        .args
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    t_args(&phrase.key, &args)
}

fn fmt_args(args: &[(&str, Arg)]) -> FmtArgVec {
    FmtArgVec::from_vec(
        args.iter()
            .map(|(key, value)| FmtArg {
                key: AzString::from(*key),
                value: match value {
                    Arg::Str(text) => FmtValue::Str(AzString::from(text.as_str())),
                    Arg::Word { key, fallback } => {
                        FmtValue::Str(AzString::from(word(key, fallback)))
                    }
                    Arg::Int(count) => FmtValue::Slong(*count),
                },
            })
            .collect(),
    )
}

/// The message `key` with `args` in a callback: the engine's translation into the window's
/// language (a notification's body, a window title set from a callback).
#[must_use]
pub fn translate(info: &CallbackInfo, key: &str, args: &[(&str, Arg)]) -> String {
    info.translate(AzString::from(key), fluent_args(args))
        .as_str()
        .to_string()
}

/// `text` in a callback, in the window's language.
#[must_use]
pub fn translate_text(info: &CallbackInfo, text: &Text) -> String {
    let mut out = String::new();
    for part in &text.parts {
        match part {
            Part::Plain(words) => out.push_str(words),
            Part::Phrase(phrase) => {
                let args: Vec<(&str, Arg)> = phrase
                    .args
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.clone()))
                    .collect();
                out.push_str(&translate(info, &phrase.key, &args));
            }
        }
    }
    out
}

#[cfg(all(test, feature = "azul"))]
#[path = "l10n_test.rs"]
mod l10n_test;
