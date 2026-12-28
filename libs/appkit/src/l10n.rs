//! An app's words through azul's localization (doc/guide/en/architecture/localization.md).
//!
//! - **The resources:** [`register`] gives the engine (`AppConfig::fluent_locales`) one Fluent
//!   resource per language - appkit's own words ([`APPKIT_EN`], [`APPKIT_DE`]), then the app's
//!   (its `resources/en.ftl`, `resources/de.ftl`) and anything it adds (azlin-cloud-kit's error
//!   table). The engine's window makes ONE localizer of them and translates the DOM with it.
//! - **Who says which words:** the kit keeps no state of its own. The words [`t`] says are the
//!   ones the engine has set for what runs on the thread (`FluentLocalizerHandle::enter_words`
//!   is the one slot): a callback and a layout pass have their window's language and localizer
//!   set for the whole call, whatever thread the loop runs, before the first layout pass and in
//!   a second window that speaks another language. The text of a layout needs no call first.
//! - **DOM text:** [`tr`] marks a key (`AzString::tr`): the layout pass translates it into the
//!   window's language. [`span`] is a key with arguments (`with_fluent_args`), [`text_dom`] a
//!   [`Text`].
//! - **A widget's words** (a button's, a ribbon's, a segmented control's label): [`label`] says
//!   a key here, in the language of the pass - widgets measure, wrap and join their
//!   labels (a ribbon's two-line label, "Copy options" of a split button), which would take a
//!   key apart - and passes plain words (an app not localized yet) as they are.
//! - **Text that is no DOM text node** (a window title, a menu entry, an accessible name, a
//!   tooltip, a placeholder; a notice, the name of a list a job's answer creates): [`t`] /
//!   [`t_args`] / [`t_text`], with no special code, in a callback and in a layout pass.
//!   [`translate`] / [`translate_text`] (`CallbackInfo::translate`) say the same words from the
//!   info, for code that has it. A language a callback switches itself
//!   (`CallbackInfo::set_locale`) is in force after the callback returns, not in it.
//! - **Code that is neither** (an app's `start()`, which runs before the first window exists, a
//!   worker thread, a test) says words while it holds a guard: [`register`] returns the one of
//!   the start, in the system's language of the app's config, and the code that starts the app
//!   keeps it for as long as `start()` runs. [`Voice::here`] on the UI thread and
//!   [`Voice::adopt`] on the worker hand a worker the UI thread's words; [`keep`] gives a test
//!   its own. A [`t`] with no words at all is a bug in the app, not a missing translation. In a
//!   debug build and in a test it panics with a line that names the key and the thread. In a
//!   release build it says the key and logs `[l10n]` once per key.
//! - **The rule for a guard:** bind it, and bind it first. `start()` begins with
//!   `let _words = crate::l10n::register(&mut config);`, a test with
//!   `let _words = crate::l10n::in_english();`, a worker with `let _words = voice.adopt();`.
//!   A guard that is not bound drops at once, and the code after it says no words. A helper
//!   that builds the state of a test leaves the guard to the test, because the guard of a
//!   helper drops when the helper returns.
//! - **The language:** the engine's (the system's), or the Language setting / `--language`
//!   (`ui` applies it with `CallbackInfo::set_locale`). The words said in `start()`, before a
//!   window exists, are in the system's language too: [`register`] enters the language of the
//!   app's config, and a language the app chose first ([`set_locale`]) is entered over it. The
//!   phones tell it too: Android's Java shell puts the phone's language in the environment
//!   before the library loads (`AZ_SYSTEM_LANGUAGE`), iOS reads `NSLocale.preferredLanguages`.
//!   An Android app with no Java shell says English until the first callback says the window's
//!   words.

use std::collections::BTreeMap;

use azul::{
    fluent::{FluentArg, FluentArgKV, FluentLocalizerHandle},
    fmt::{FmtArg, FmtValue},
    prelude::*,
    str::{String as AzString, StringPair},
    vec::{DomVec, FluentArgKVVec, FmtArgVec, StringPairVec, StringVec},
    widgets::{DatePickerWeekStart, MoneyCurrency, MoneyInput, MoneyLocale},
};

pub use azul_pim::said::{Said, SaidArg};

pub use azul::fluent::FluentWordsGuard;

pub use crate::phrase::{Arg, Part, Phrase, Text};

/// appkit's own words (the settings page, the About box), in English.
pub const APPKIT_EN: &str = include_str!("../resources/en.ftl");
/// appkit's own words in German.
pub const APPKIT_DE: &str = include_str!("../resources/de.ftl");

/// The words [`t`] says here: a language and a localizer.
struct Words {
    locale: String,
    localizer: Option<FluentLocalizerHandle>,
    /// Whether the engine has set any words for what runs here (a callback, a layout pass, a
    /// guard): the language is its, whether it came with a localizer or not.
    set: bool,
}

/// The words the engine has set for what runs on this thread, or none.
///
/// `FluentLocalizerHandle::locale_of_running_callback` and `of_running_callback` say what the
/// engine set: the window's words for a callback or a layout pass, a guard's for code that has no
/// window. Nothing else keeps words: a thread that has none says none.
fn words_here() -> Words {
    match running_locale() {
        Some(locale) => Words {
            locale,
            localizer: FluentLocalizerHandle::of_running_callback().into_option(),
            set: true,
        },
        None => Words {
            locale: String::from("en-US"),
            localizer: None,
            set: false,
        },
    }
}

/// The language of the words set for this thread, `None` when none are set.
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
/// localizer of them. Returns the resources, for the code that says words with no window.
pub fn set_resources(config: &mut AppConfig, resources: &[(&str, &str)]) -> Vec<(String, String)> {
    let sources = sources(resources);
    config.fluent_locales = StringPairVec::from_vec(
        sources
            .iter()
            .map(|(tag, source)| StringPair::create(tag.as_str(), source.as_str()))
            .collect(),
    );
    sources
}

/// [`set_resources`], and the words of the start: a localizer of the same resources, in the
/// system's language (`config.system_style`), for the code that runs before a window exists (a
/// blank document's title made in `start()` is in the language of the desktop). The words are
/// said until the guard drops, so `start()` holds it. Called once where the app builds its
/// `AppConfig`.
#[must_use = "the words of the start are said until this guard drops: hold it for as long as start() runs"]
pub fn register(config: &mut AppConfig, resources: &[(&str, &str)]) -> FluentWordsGuard {
    let sources = set_resources(config, resources);
    keep_in(&sources, config.system_style.language.id.as_str())
}

/// This thread says the words of `sources` in English, until the guard drops (a test, or the
/// start of an app that asks no config).
#[must_use = "the words are said until this guard drops"]
pub fn keep(sources: &[(String, String)]) -> FluentWordsGuard {
    keep_in(sources, "en-US")
}

/// This thread says the words of `sources` in `language` (a BCP 47 tag; empty says English),
/// until the guard drops.
#[must_use = "the words are said until this guard drops"]
pub fn keep_in(sources: &[(String, String)], language: &str) -> FluentWordsGuard {
    let localizer = FluentLocalizerHandle::default();
    for (tag, source) in sources {
        let _ = localizer.add_resource(tag.as_str(), source.as_str());
    }
    let language = if language.is_empty() { "en-US" } else { language };
    localizer.enter_words(language)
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
    /// This thread's language ([`locale`]) and localizer: the words the engine set for what runs
    /// here.
    #[must_use]
    pub fn here() -> Self {
        let words = words_here();
        Self {
            locale: words.locale,
            localizer: words.localizer,
        }
    }

    /// This thread says its words as the voice's thread does: its localizer, in its language,
    /// until the guard drops.
    #[must_use = "the words are said until this guard drops"]
    pub fn adopt(&self) -> FluentWordsGuard {
        let localizer = self.localizer.clone().unwrap_or_default();
        localizer.enter_words(self.locale.as_str())
    }
}

/// Whether two handles are the one localizer (the counted reference is the same).
fn same_localizer(a: Option<&FluentLocalizerHandle>, b: Option<&FluentLocalizerHandle>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.ptr == b.ptr,
        (None, None) => true,
        _ => false,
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

/// The app picks its language itself (the Language setting, `--language`): the words said here
/// are the same localizer's, in `locale`, until the guard drops. Entered over the words of
/// [`register`], so a language chosen at the start wins over the system's.
#[must_use = "the language is said until this guard drops"]
pub fn set_locale(locale: &str) -> FluentWordsGuard {
    let localizer = FluentLocalizerHandle::of_running_callback()
        .into_option()
        .unwrap_or_default();
    localizer.enter_words(locale)
}

/// What a dialog of the system says of ours is in the language of the system, as the rest of that dialog is, whatever language the app has: the words are
/// said in `system` (a BCP 47 tag, `system_style.language.id`; empty says English) until the guard drops.
#[must_use = "the language is said until this guard drops"]
pub fn for_system_dialog(system: &str) -> FluentWordsGuard {
    set_locale(if system.is_empty() { "en-US" } else { system })
}

/// The language [`t`] translates into: the one of the words the engine set for what runs here
/// (the window's, in a callback and a layout pass), English where none are set.
#[must_use]
pub fn locale() -> String {
    running_locale().unwrap_or_else(|| String::from("en-US"))
}

/// The day pickers' word for a week's first day.
#[must_use]
pub fn picker_week_start(first: chrono::Weekday) -> DatePickerWeekStart {
    if first == chrono::Weekday::Mon {
        DatePickerWeekStart::Monday
    } else {
        DatePickerWeekStart::Sunday
    }
}

/// The day a week of a day picker starts on in the window's language and region (`azul_pim::dates::first_weekday`). For an app that has no
/// setting of its own for it.
#[must_use]
pub fn week_start() -> DatePickerWeekStart {
    picker_week_start(azul_pim::dates::first_weekday(&locale()))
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
    // The words of the arguments first: a word argument is a message of its own.
    let args = fmt_args(args);
    let words = words_here();
    let Some(localizer) = words.localizer else {
        // No words at all: a bug of the app (told), and the key as the last resort.
        missing_words(key, words.set);
        return key.to_string();
    };
    localizer
        .translate(words.locale.as_str(), key, args)
        .as_str()
        .to_string()
}

/// A [`t`] that has no words at all: a panic in a build with debug assertions (a debug build, a
/// test); else logged once per key (`[l10n]`) and the key said. It is a bug of the app, not a
/// missing translation: the resources are in the window, and the words never reached the thread
/// that asked.
fn missing_words(key: &str, language_set: bool) {
    let thread = std::thread::current();
    let line = format!(
        "[l10n] `{key}` said with no words on thread {}: {}; say it in a callback or a layout \
         pass (the engine hands those the window's words), hold the guard `register` returned for \
         as long as `start()` runs, give a worker thread the UI thread's `Voice`, or keep the app's \
         words on the thread (`l10n::keep`, in a test the app's `in_english()`); a release build \
         says the key",
        thread.name().unwrap_or("(unnamed)"),
        if language_set {
            "the words set for it have a language and no localizer"
        } else {
            "it is no callback and no layout pass, and no guard says words here"
        },
    );
    // A bug of the app says so where it is looked at: a debug build and a test stop here. (An `assert!` of a constant is the lint
    // `assertions_on_constants`: the condition is the build profile.)
    if cfg!(debug_assertions) {
        panic!("{line}");
    }
    let _ = FluentLocalizerHandle::report_once(key, line.as_str());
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

/// The weekdays' and months' words of the kit's resources (azlin-pim names the same ids:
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

/// Words azlin-pim knows to say ([`Said`]: a message of these resources and its arguments, such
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
