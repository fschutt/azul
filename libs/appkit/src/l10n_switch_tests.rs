//! Switching the language changes the words (feature `azul`: azul's Fluent): a known label of
//! appkit's resources in English, in German, and English for a language without words of its
//! own.

use azul::fluent::FluentLocalizerHandle;

use crate::l10n::{
    app_word, date_text, decimal, grouped, is_key, keep, money, named, named_key,
    set_locale, sources, t, t_args, t_phrase, week_start, Arg, DateStyle, Phrase, Voice,
};

#[test]
fn switching_the_language_changes_a_known_label() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(t("kit-general-language"), "Language");
    assert_eq!(
        t_args("kit-about-title", &[("app", Arg::from("AzTest"))]),
        "About AzTest"
    );
    let _language = set_locale("de-DE");
    assert_eq!(t("kit-general-language"), "Sprache");
    assert_eq!(
        t_args("kit-about-title", &[("app", Arg::from("AzTest"))]),
        "Info zu AzTest"
    );
    let _language = set_locale("fr-FR");
    assert_eq!(
        t("kit-general-language"),
        "Language",
        "a language without words of its own: English"
    );
    let _language = set_locale("en-US");
}

#[test]
fn an_apps_words_join_appkits_and_a_key_is_told_from_plain_words() {
    let joined = sources(&[("en", "app-hello = Hello\n"), ("de", "app-hello = Hallo\n")]);
    assert_eq!(joined[0].0, "en", "English first: the engine's fallback");
    assert!(joined[0].1.contains("kit-general-language") && joined[0].1.contains("app-hello"));
    let _words = keep(&joined);
    let _language = set_locale("de-DE");
    assert_eq!(t("app-hello"), "Hallo");
    let _language = set_locale("en-US");
    assert!(is_key("kit-general-language"));
    assert!(!is_key("Data folder") && !is_key("General") && !is_key("kit_x"));
}

/// An app keys its own Options categories by their English names (`View`, its DOM id and
/// `open_settings`' argument); the list shows its message `<app>-category-<name>`.
#[test]
fn an_apps_own_category_is_said_by_its_key_and_shown_as_it_is_without_one() {
    let _words = keep(&sources(&[
        (
            "en",
            "aztest-category-view = View\naztest-category-use-with-others = Use with others\n",
        ),
        (
            "de",
            "aztest-category-view = Ansicht\naztest-category-use-with-others = Mit anderen\n",
        ),
    ]));
    let _language = set_locale("de-DE");
    assert_eq!(named("AzTest", "category", "View"), "Ansicht");
    assert_eq!(named("AzTest", "category", "Use with others"), "Mit anderen");
    assert_eq!(named("AzTest", "category", "Drives"), "Drives", "no message: the name");
    let _language = set_locale("en-US");
    assert_eq!(named("AzTest", "category", "View"), "View");
}

/// An app's own sentence of the kit's pages (the About page's summary): the message
/// `<app>-<what>` of its resources, else the words the app gave the kit.
#[test]
fn an_apps_summary_is_said_by_its_key_and_shown_as_given_without_one() {
    let _words = keep(&sources(&[
        ("en", "aztest-about-summary = A test app\n"),
        ("de", "aztest-about-summary = Eine Test-App\n"),
    ]));
    let _language = set_locale("de-DE");
    assert_eq!(app_word("AzTest", "about-summary", "A test app"), "Eine Test-App");
    assert_eq!(app_word("AzOther", "about-summary", "Another app"), "Another app");
    let _language = set_locale("en-US");
}

/// A big count is grouped as the window's language groups it: 1,234,567 in English,
/// 1.234.567 in German (the status line's "12,345 items").
#[test]
fn a_big_number_is_grouped_as_the_language_groups_it() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(grouped(1_234_567), "1,234,567");
    assert_eq!(grouped(999), "999");
    assert_eq!(grouped(1_000), "1,000");
    let _language = set_locale("de-DE");
    assert_eq!(grouped(1_234_567), "1.234.567");
    assert_eq!(grouped(0), "0");
    let _language = set_locale("en-US");
}

/// Money as the window's language writes it: EUR 1,234.50 in English, 1.234,50 EUR in German
/// (Buy storage's prices); a number written with a point takes the language's decimal mark
/// (1,5 TB, 7,5 % in German).
#[test]
fn money_and_decimals_are_written_as_the_language_writes_them() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(money(4990, "EUR"), "EUR 49.90");
    assert_eq!(money(123_450, "EUR"), "EUR 1,234.50");
    assert_eq!(money(5, "CHF"), "CHF 0.05");
    assert_eq!(decimal("1.5 TB"), "1.5 TB");
    let _language = set_locale("de-DE");
    assert_eq!(money(4990, "EUR"), "49,90 EUR");
    assert_eq!(money(123_450, "EUR"), "1.234,50 EUR");
    assert_eq!(decimal("1.5 TB"), "1,5 TB");
    assert_eq!(decimal("7.5"), "7,5");
    assert_eq!(decimal("100 GB"), "100 GB");
    let _language = set_locale("en-US");
}

/// Money in the payer's own currency (Buy storage's prices in zloty, yen, rupees): each
/// currency's own decimals (ISO 4217 - the yen and the won have none, the dinar three) and the
/// window's locale's marks and grouping (azul's MoneyLocale: lakhs and crores in India).
#[test]
fn money_has_the_currencys_own_decimals_and_the_locales_marks() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(money(160, "JPY"), "JPY 160");
    assert_eq!(money(1_500_000, "KRW"), "KRW 1,500,000");
    assert_eq!(money(449, "PLN"), "PLN 4.49");
    assert_eq!(money(1_234_567, "KWD"), "KWD 1,234.567");
    let _language = set_locale("de-DE");
    assert_eq!(money(160, "JPY"), "160 JPY");
    assert_eq!(money(449, "PLN"), "4,49 PLN");
    assert_eq!(money(123_450, "EUR"), "1.234,50 EUR");
    let _language = set_locale("en-IN");
    assert_eq!(money(123_456_789, "INR"), "INR 12,34,567.89");
    let _language = set_locale("en-US");
}

/// A word kept as its key (a worker thread's reason: it has no language) is said when its
/// phrase is shown, in the window's language - its own words when the resources have none.
#[test]
fn a_word_argument_is_said_when_its_phrase_is_shown() {
    let _words = keep(&sources(&[]));
    let phrase = Phrase::new("kit-about-title").arg(
        "app",
        Arg::word("kit-general-language", "Language"),
    );
    let _language = set_locale("en-US");
    assert_eq!(t_phrase(&phrase), "About Language");
    let _language = set_locale("de-DE");
    assert_eq!(t_phrase(&phrase), "Info zu Sprache");
    let missing =
        Phrase::new("kit-about-title").arg("app", Arg::word("kit-no-such-word", "AzTest"));
    assert_eq!(t_phrase(&missing), "Info zu AzTest");
    let _language = set_locale("en-US");
    // The key `named` looks a name up by: a worker makes it without the resources.
    assert_eq!(
        named_key("AzDrive", "reason", "it is the drive's root"),
        "azdrive-reason-it-is-the-drive-s-root"
    );
}

/// A date as the window's language writes it, its names the kit's words: Wednesday, 30
/// September 2026 in English, Mittwoch, 30. September 2026 in German (a calendar's header, a
/// list's day, a column's head).
#[test]
fn a_date_is_written_as_the_language_writes_it() {
    let _words = keep(&sources(&[]));
    // Wednesday (the third day from Monday), 30 September 2026.
    let day = |style| date_text(style, 2026, 9, 30, 2);
    let _language = set_locale("en-US");
    assert_eq!(day(DateStyle::DayLong), "Wednesday, 30 September 2026");
    assert_eq!(day(DateStyle::MonthYear), "September 2026");
    assert_eq!(day(DateStyle::Date), "30 September 2026");
    assert_eq!(day(DateStyle::DayMonth), "30 September");
    assert_eq!(day(DateStyle::WeekdayDayMonth), "Wednesday 30 September");
    assert_eq!(day(DateStyle::Weekday), "Wednesday");
    assert_eq!(day(DateStyle::ShortWeekdayDay), "Wed 30");
    assert_eq!(day(DateStyle::ShortDate), "Wed 30 Sep");
    assert_eq!(day(DateStyle::DayShortMonth), "30 Sep");
    // A range's first day in its month: "28 - 30 September".
    assert_eq!(day(DateStyle::DayOnly), "30");
    // A day not of this year, short and long: AzTasks' due dates and its day headings.
    assert_eq!(day(DateStyle::ShortDateYear), "Wed 30 Sep 2026");
    assert_eq!(day(DateStyle::WeekdayDate), "Wednesday 30 September 2026");
    assert_eq!(t("kit-date-tomorrow"), "Tomorrow");
    let _language = set_locale("de-DE");
    assert_eq!(day(DateStyle::ShortDateYear), "Mi. 30. Sept. 2026");
    assert_eq!(day(DateStyle::WeekdayDate), "Mittwoch, 30. September 2026");
    assert_eq!(t("kit-date-tomorrow"), "Morgen");
    assert_eq!(day(DateStyle::DayLong), "Mittwoch, 30. September 2026");
    assert_eq!(day(DateStyle::WeekdayDayMonth), "Mittwoch, 30. September");
    assert_eq!(day(DateStyle::ShortWeekdayDay), "Mi. 30.");
    assert_eq!(day(DateStyle::ShortDate), "Mi. 30. Sept.");
    assert_eq!(day(DateStyle::DayOnly), "30.");
    assert_eq!(date_text(DateStyle::MonthYear, 2026, 3, 1, 6), "März 2026");
    let _language = set_locale("en-US");
}

/// The question a window asks before it closes over unsaved work, and its three buttons, are
/// said in the window's language: azul's own words are English only.
#[test]
fn the_close_question_and_its_buttons_are_in_the_windows_language() {
    use azul::dom::Dom;

    let _words = keep(&sources(&[]));
    let _language = set_locale("de-DE");
    let german = crate::ui::close_guard(Dom::create_div(), "Bericht");
    let _language = set_locale("en-US");
    let english = crate::ui::close_guard(Dom::create_div(), "Report");
    assert_eq!(german.question.as_str(), "\u{c4}nderungen an \u{201e}Bericht\u{201c} speichern?");
    assert_eq!(
        german.text.as_str(),
        "Ihre \u{c4}nderungen gehen verloren, wenn Sie sie nicht speichern."
    );
    assert_eq!(german.save_label.as_str(), "Speichern");
    assert_eq!(german.discard_label.as_str(), "Nicht speichern");
    assert_eq!(german.cancel_label.as_str(), "Abbrechen");
    assert_eq!(english.question.as_str(), "Save changes to \"Report\"?");
    assert_eq!(english.text.as_str(), "Your changes will be lost if you don't save them.");
    assert_eq!(english.save_label.as_str(), "Save");
    assert_eq!(english.discard_label.as_str(), "Don't Save");
    assert_eq!(english.cancel_label.as_str(), "Cancel");
}

#[test]
fn a_worker_thread_that_adopts_the_ui_threads_voice_says_its_words_in_its_language() {
    let _words = keep(&sources(&[]));
    let _german = set_locale("de-DE");
    let voice = Voice::here();
    let _english = set_locale("en-US");
    let (before, after) = std::thread::spawn(move || {
        // a thread with no words panics in a debug build and says the key in a release build
        let before = std::panic::catch_unwind(|| t("kit-general-language"));
        let _adopted = voice.adopt();
        (before, t("kit-general-language"))
    })
    .join()
    .expect("the worker thread ends");
    if cfg!(debug_assertions) {
        assert!(before.is_err(), "a new thread has no words: a debug build does not say a key");
    } else {
        assert_eq!(before.ok().as_deref(), Some("kit-general-language"));
    }
    assert_eq!(after, "Sprache", "the voice's language, not this thread's English");
    assert_eq!(Voice::here(), Voice::here());
    assert_ne!(Voice::here(), voice_in("de-DE"), "a printout in another language differs");
}

/// A worker that spoke before it adopts a voice speaks the voice's app words once it adopts it:
/// the voice brings its thread's resources.
#[test]
fn a_worker_that_spoke_before_it_adopts_a_voice_speaks_the_voices_words() {
    let _words = keep(&sources(&[
        ("en", "aztest-voice = Voice\n"),
        ("de", "aztest-voice = Stimme\n"),
    ]));
    let _german = set_locale("de-DE");
    let voice = Voice::here();
    let _english = set_locale("en-US");
    let said = std::thread::spawn(move || {
        let _spoke_before = std::panic::catch_unwind(|| t("kit-general-language"));
        let _adopted = voice.adopt();
        t("aztest-voice")
    })
    .join()
    .expect("the worker thread ends");
    assert_eq!(said, "Stimme");
}

/// The voice of a thread speaking `locale`.
fn voice_in(locale: &str) -> Voice {
    let here = crate::l10n::locale();
    let _language = set_locale(locale);
    let voice = Voice::here();
    let _language = set_locale(&here);
    voice
}

/// What a repeat rule does (azlin-pim's description) in the window's language.
#[test]
fn a_repeat_rule_is_said_in_english_and_german() {
    use azul_pim::rrule::Rule;
    use chrono::NaiveDate;

    use crate::l10n::t_said;

    let _words = keep(&sources(&[]));
    let first = NaiveDate::from_ymd_opt(2026, 9, 30).expect("a day");
    let said = |text: &str| t_said(&Rule::parse(text).expect("a rule").description(first));
    let _language = set_locale("en-US");
    assert_eq!(said("FREQ=WEEKLY"), "Weekly on Wednesday");
    assert_eq!(said("FREQ=DAILY"), "Daily");
    assert_eq!(said("FREQ=DAILY;INTERVAL=3"), "Every 3 days");
    assert_eq!(said("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"), "Every weekday");
    assert_eq!(
        said("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;COUNT=10"),
        "Every 2 weeks on Monday and Friday, 10 times"
    );
    assert_eq!(said("FREQ=WEEKLY;COUNT=1"), "Weekly on Wednesday, once");
    assert_eq!(said("FREQ=MONTHLY"), "Monthly on day 30");
    assert_eq!(
        said("FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20261231"),
        "Monthly on the last Friday, until 31 December 2026"
    );
    assert_eq!(
        said("FREQ=MONTHLY;BYDAY=2TU"),
        "Monthly on the second Tuesday"
    );
    assert_eq!(said("FREQ=YEARLY"), "Yearly on 30 September");
    assert_eq!(
        said("FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU"),
        "Yearly on the last Sunday of March"
    );
    let _language = set_locale("de-DE");
    assert_eq!(said("FREQ=WEEKLY"), "Wöchentlich am Mittwoch");
    assert_eq!(said("FREQ=DAILY;INTERVAL=3"), "Alle 3 Tage");
    assert_eq!(said("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"), "Jeden Werktag");
    assert_eq!(
        said("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;COUNT=10"),
        "Alle 2 Wochen am Montag und Freitag, 10-mal"
    );
    assert_eq!(said("FREQ=MONTHLY"), "Monatlich am 30.");
    assert_eq!(
        said("FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20261231"),
        "Monatlich am letzten Freitag, bis 31. Dezember 2026"
    );
    assert_eq!(said("FREQ=YEARLY"), "Jährlich am 30. September");
    assert_eq!(
        said("FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU"),
        "Jährlich am letzten Sonntag im März"
    );
    let _language = set_locale("en-US");
}

/// "a, b and c", in the window's language.
#[test]
fn a_list_is_joined_as_the_language_joins_it() {
    use crate::l10n::and_list;

    let _words = keep(&sources(&[]));
    let list = |items: &[&str]| and_list(items.iter().map(|i| (*i).to_string()).collect());
    let _language = set_locale("en-US");
    assert_eq!(list(&[]), "");
    assert_eq!(list(&["Monday"]), "Monday");
    assert_eq!(list(&["Monday", "Friday"]), "Monday and Friday");
    assert_eq!(list(&["a", "b", "c"]), "a, b and c");
    let _language = set_locale("de-DE");
    assert_eq!(list(&["a", "b", "c"]), "a, b und c");
    let _language = set_locale("en-US");
}

/// A to-do's repeat (azlin-pim's Repeat::description) and a task's priority, colour and sort,
/// in the window's language.
#[test]
fn a_tasks_repeat_and_its_words_are_said_in_english_and_german() {
    use azul_pim::{
        repeat::{Repeat, Unit},
        task::{ListColor, Priority, SortMode},
    };
    use chrono::Weekday;

    use crate::l10n::t_said;

    let _words = keep(&sources(&[]));
    let said = |r: Repeat| t_said(&r.description());
    let on_mon_wed = || Repeat::weekly().on_weekdays(&[Weekday::Wed, Weekday::Mon]);
    let _language = set_locale("en-US");
    assert_eq!(said(Repeat::daily()), "Daily");
    assert_eq!(said(Repeat::new(3, Unit::Day)), "Every 3 days");
    assert_eq!(said(Repeat::weekdays()), "Weekdays");
    assert_eq!(said(on_mon_wed()), "Weekly on Mon and Wed");
    assert_eq!(said(Repeat::new(2, Unit::Week)), "Every 2 weeks");
    assert_eq!(
        said(Repeat::monthly().on_month_day(31)),
        "Monthly on the 31st"
    );
    assert_eq!(
        said(Repeat::monthly().on_month_day(12)),
        "Monthly on the 12th"
    );
    assert_eq!(
        said(Repeat::monthly().on_month_day(22)),
        "Monthly on the 22nd"
    );
    assert_eq!(said(Repeat::yearly()), "Yearly");
    assert_eq!(
        said(Repeat::daily().counting_from_completion(true)),
        "Daily after completion"
    );
    assert_eq!(t(Priority::High.message_id()), "High");
    assert_eq!(t(ListColor::Gray.message_id()), "Gray");
    assert_eq!(t(SortMode::Due.message_id()), "Due date");
    let _language = set_locale("de-DE");
    assert_eq!(said(Repeat::weekdays()), "Werktags");
    assert_eq!(said(on_mon_wed()), "Wöchentlich am Mo und Mi");
    assert_eq!(said(Repeat::monthly().on_month_day(31)), "Monatlich am 31.");
    assert_eq!(
        said(Repeat::daily().counting_from_completion(true)),
        "Täglich nach Erledigung"
    );
    assert_eq!(t(Priority::High.message_id()), "Hoch");
    assert_eq!(t(SortMode::Due.message_id()), "Fälligkeitsdatum");
    let _language = set_locale("en-US");
}

/// What the engine's window makes of the app's resources (`AppConfig::fluent_locales`): the
/// localizer its layout pass translates with and hands to the callback.
fn the_windows_localizer(resources: &[(String, String)]) -> FluentLocalizerHandle {
    let window = FluentLocalizerHandle::default();
    for (tag, source) in resources {
        let _ = window.add_resource(tag.as_str(), source.as_str());
    }
    window
}

/// The loop's thread is not the thread the app started on. Android runs `start()` from a
/// constructor on the thread that loads the library and the loop on the activity's thread: the
/// resources `register` made a localizer of live on the first, and every key an app said as plain
/// text (a placeholder, a button's label, an accessible name - AzMaps' `azmaps-from`, AzPaint's
/// `azpaint-header`) came out as the key on the second. The engine sets the window's own words
/// for a callback and a layout pass (`FluentLocalizerHandle::enter_words` is the same slot): they
/// are the window's, whatever thread the loop runs.
#[test]
fn the_loops_thread_says_the_apps_words_though_another_thread_started_the_app() {
    let resources = sources(&[
        ("en", "aztest-from = From\n"),
        ("de", "aztest-from = Von\n"),
    ]);
    let _words = keep(&resources);
    let window = the_windows_localizer(&resources);

    let (in_german, in_english) = std::thread::spawn(move || {
        // The loop's thread: it never ran `register` or `keep`.
        let in_german = {
            let _pass = window.enter_words("de-DE");
            t("aztest-from")
        };
        let _pass = window.enter_words("en-US");
        (in_german, t("aztest-from"))
    })
    .join()
    .expect("the loop's thread ends");

    assert_eq!(in_german, "Von");
    assert_eq!(in_english, "From");
    assert_eq!(t("aztest-from"), "From", "the thread that started the app says its words as before");
}

/// A window of an app that registered nothing has no localizer: the words set for it have a
/// language and no localizer, and the guard the app holds says what it has.
#[test]
fn a_guard_over_the_words_changes_the_language_and_nothing_else() {
    let _words = keep(&sources(&[("en", "aztest-kept = Kept\n"), ("de", "aztest-kept = Behalten\n")]));
    let _german = set_locale("de-DE");
    assert_eq!(crate::l10n::locale(), "de-DE");
    assert_eq!(t("aztest-kept"), "Behalten");
}

/// A worker's voice made on the loop's thread brings the window's words: nothing was ever
/// registered on that thread, so there are no resources of its own to carry.
#[test]
fn a_voice_made_on_the_loops_thread_brings_the_windows_words_to_a_worker() {
    let window = the_windows_localizer(&sources(&[
        ("en", "aztest-voice = Voice\n"),
        ("de", "aztest-voice = Stimme\n"),
    ]));
    let said = std::thread::spawn(move || {
        let _pass = window.enter_words("de-DE");
        let voice = Voice::here();
        std::thread::spawn(move || {
            let _adopted = voice.adopt();
            t("aztest-voice")
        })
        .join()
        .expect("the worker ends")
    })
    .join()
    .expect("the loop's thread ends");
    assert_eq!(said, "Stimme");
}

/// Two voices of one window are the same voice, and one of another language is not.
#[test]
fn voices_of_one_window_are_equal_and_a_voice_in_another_language_is_not() {
    let window = the_windows_localizer(&sources(&[]));
    let (a, b, other) = std::thread::spawn(move || {
        let a = {
            let _pass = window.enter_words("de-DE");
            Voice::here()
        };
        let b = {
            let _pass = window.enter_words("de-DE");
            Voice::here()
        };
        let _pass = window.enter_words("en-US");
        (a, b, Voice::here())
    })
    .join()
    .expect("the thread ends");
    assert_eq!(a, b);
    assert_ne!(a, other);
}

/// AzMail's calendar began its weeks on Sunday in German: the picker's own default. An app without a setting for it asks the language.
#[test]
fn a_day_picker_starts_its_weeks_on_the_day_of_the_language() {
    use azul::widgets::DatePickerWeekStart;
    let _words = keep(&sources(&[]));
    let _language = set_locale("de-DE");
    assert!(matches!(week_start(), DatePickerWeekStart::Monday));
    let _language = set_locale("en-US");
    assert!(matches!(week_start(), DatePickerWeekStart::Sunday));
}
