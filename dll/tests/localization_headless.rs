//! Fluent localization through the real shell pipeline (`HeadlessWindow`).
//!
//! The app registers its `.ftl` sources in `AppConfig::fluent_locales` (the
//! "Startup" section of `doc/guide/en/architecture/localization.md`), its
//! `layout()` returns `AzString::tr` keys, and what the window lays out must
//! be the translation - not the key, and not last frame's translation.
#![cfg(feature = "fluent")]

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc, Mutex,
    },
};

use azul::desktop::shell2::{
    common::{app_shared::AppShared, event::SharedUndoManager, PlatformWindow},
    headless::HeadlessWindow,
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, LayoutCallbackType},
    dom::{Dom, DomId, FluentArg, FluentArgKV, NodeType},
    events::ProcessEventResult,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::{OptionRefAny, RefAny},
    resources::AppConfig,
    window::{AzStringPair, DarkLightMode, OptionDarkLightMode, StringPairVec},
};
use azul_css::{corety::AzString, system::SystemLanguage};
use azul_layout::{
    callbacks::CallbackChange,
    fluent::{fluent_localizer_of, FluentLocalizerHandle},
    fmt::FmtArgVec,
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

const EN: &str = "greeting = Hello
unread = { $count ->
    [one] one new email
   *[other] { $count } new emails
}
";

const DE: &str = "greeting = Hallo
unread = { $count ->
    [one] eine neue E-Mail
   *[other] { $count } neue E-Mails
}
";

#[derive(Clone)]
struct Model {
    unread: Arc<AtomicI32>,
    layout_calls: Arc<AtomicI32>,
}

impl Model {
    fn new(unread: i32) -> Self {
        Self {
            unread: Arc::new(AtomicI32::new(unread)),
            layout_calls: Arc::new(AtomicI32::new(0)),
        }
    }
}

/// The guide's shapes: a key as a paragraph's text, and a key whose
/// arguments hang on the paragraph.
extern "C" fn layout_cb(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let unread = match data.downcast_ref::<Model>() {
        Some(model) => {
            model.layout_calls.fetch_add(1, Ordering::SeqCst);
            model.unread.load(Ordering::SeqCst)
        }
        None => 0,
    };
    Dom::create_body()
        .with_child(Dom::create_p_with_text(AzString::tr("greeting")))
        .with_child(
            Dom::create_p_with_text(AzString::tr("unread")).with_fluent_args(vec![FluentArgKV {
                key: "count".into(),
                value: FluentArg::I32(unread),
            }]),
        )
}

fn make_window(model: Model) -> HeadlessWindow {
    make_window_with(RefAny::new(model), layout_cb)
}

fn make_window_with(data: RefAny, layout: LayoutCallbackType) -> HeadlessWindow {
    make_window_of(&Arc::new(AppShared::new(&AppConfig::default())), data, layout)
}

/// A window of the app that owns `app`.
fn make_window_of(app: &Arc<AppShared>, data: RefAny, layout: LayoutCallbackType) -> HeadlessWindow {
    let mut config = AppConfig::default();
    config.fluent_locales = StringPairVec::from_vec(vec![
        AzStringPair {
            key: "en".into(),
            value: EN.into(),
        },
        AzStringPair {
            key: "de".into(),
            value: DE.into(),
        },
    ]);
    // Hermetic: the window starts in en-US whatever the host desktop says.
    config.system_style.language = SystemLanguage::new("en-US", false);

    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: layout,
        ctx: OptionRefAny::None,
    };

    HeadlessWindow::with_app_shared(
        options,
        Arc::new(RefCell::new(data)),
        SharedUndoManager::new(),
        Arc::clone(app),
        config,
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// Every text the root DOM lays out, in document order.
fn laid_out_texts(window: &HeadlessWindow) -> Vec<String> {
    let layout_window = window
        .common
        .layout_window
        .as_ref()
        .expect("layout window present after regenerate_layout");
    let layout_result = layout_window
        .layout_results
        .get(&DomId::ROOT_ID)
        .expect("root DOM laid out");
    layout_result
        .styled_dom
        .node_data
        .as_ref()
        .iter()
        .filter_map(|node| match node.get_node_type() {
            NodeType::Text(text) => Some(text.as_ref().as_str().to_string()),
            _ => None,
        })
        .collect()
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t == wanted)
}

#[test]
fn a_translation_key_in_the_app_dom_is_laid_out_as_its_translation() {
    let mut window = make_window(Model::new(3));
    window.regenerate_layout().expect("first layout");

    let texts = laid_out_texts(&window);
    // The OS says en-US; the app registered `en` - the language fallback.
    assert!(has(&texts, "Hello"), "got {texts:?}");
    assert!(has(&texts, "3 new emails"), "got {texts:?}");
}

#[test]
fn a_changed_argument_is_laid_out_after_the_next_rebuild() {
    let model = Model::new(3);
    let mut window = make_window(model.clone());
    window.regenerate_layout().expect("first layout");

    model.unread.store(1, Ordering::SeqCst);
    window.regenerate_layout().expect("second layout");

    let texts = laid_out_texts(&window);
    assert!(has(&texts, "one new email"), "got {texts:?}");
}

// CallbackInfo::set_locale

#[test]
fn set_locale_on_a_window_with_translations_builds_the_dom_again_in_the_new_language() {
    // The window has translations, so its `layout()` may say words with `t()`: the layout depends
    // on the language, and a switch builds it again (the layout pass says its window's words).
    let model = Model::new(3);
    let mut window = make_window(model.clone());
    window.regenerate_layout().expect("first layout");
    let layout_calls_before = model.layout_calls.load(Ordering::SeqCst);
    assert!(layout_calls_before >= 1);

    let result = window.apply_user_change(&CallbackChange::SetLocale {
        locale: "de-DE".into(),
    });
    assert_eq!(
        result,
        ProcessEventResult::ShouldRegenerateDomCurrentWindow,
        "layout() may have said words: its DOM is built again"
    );
    window.regenerate_layout().expect("the rebuild");

    // The keys `layout()` returns are the same ones as before; the rebuild is still in the new language.
    let texts = laid_out_texts(&window);
    assert!(has(&texts, "Hallo"), "got {texts:?}");
    assert!(has(&texts, "3 neue E-Mails"), "got {texts:?}");
    assert_eq!(
        model.layout_calls.load(Ordering::SeqCst),
        layout_calls_before + 1,
        "layout() ran once more, for the new language"
    );
}

/// A `layout()` of an app that registered nothing: it says one word of the engine's own.
extern "C" fn engine_word_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    if let Some(model) = data.downcast_ref::<Model>() {
        model.layout_calls.fetch_add(1, Ordering::SeqCst);
    }
    Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("azul-sheet-close")))
}

#[test]
fn set_locale_relocalizes_the_laid_out_text_in_place_where_the_app_registered_no_translations() {
    // No resources, no localizer: `layout()` has no word of its own to say, so only the strings of
    // the laid-out DOM are translated again (the engine's words) and `layout()` does not run.
    let model = Model::new(0);
    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: engine_word_layout,
        ctx: OptionRefAny::None,
    };
    let mut config = AppConfig::default();
    config.system_style.language = SystemLanguage::new("en-US", false);
    let mut window = HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(model.clone()))),
        SharedUndoManager::new(),
        config,
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed");
    window.regenerate_layout().expect("first layout");
    assert!(has(&laid_out_texts(&window), "Close"), "got {:?}", laid_out_texts(&window));
    let layout_calls_before = model.layout_calls.load(Ordering::SeqCst);

    let result = window.apply_user_change(&CallbackChange::SetLocale {
        locale: "de-DE".into(),
    });
    assert_ne!(result, ProcessEventResult::DoNothing, "the text changed: it must be laid out again");
    assert!(has(&laid_out_texts(&window), "Schlie\u{00DF}en"), "got {:?}", laid_out_texts(&window));
    assert_eq!(
        model.layout_calls.load(Ordering::SeqCst),
        layout_calls_before,
        "layout() must not run again for a locale its DOM does not depend on"
    );

    // The next rebuild builds the same keys: the kept DOM stands, in the language it was translated into.
    window.regenerate_layout().expect("rebuild");
    assert!(has(&laid_out_texts(&window), "Schlie\u{00DF}en"), "got {:?}", laid_out_texts(&window));
}

#[test]
fn the_chosen_locale_outlives_the_next_rebuild() {
    let model = Model::new(3);
    let mut window = make_window(model);
    window.regenerate_layout().expect("first layout");

    let _ = window.apply_user_change(&CallbackChange::SetLocale {
        locale: "de-DE".into(),
    });
    // An unrelated RefreshDom rebuilds the DOM from the app's keys again.
    window.regenerate_layout().expect("rebuild");

    let texts = laid_out_texts(&window);
    assert!(has(&texts, "Hallo"), "got {texts:?}");
}

#[derive(Clone)]
struct DirectionModel {
    rtl_seen: Arc<AtomicBool>,
}

/// A `layout()` whose DOM depends on the text direction - it asks.
extern "C" fn direction_aware_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let rtl = info.is_rtl();
    if let Some(model) = data.downcast_ref::<DirectionModel>() {
        model.rtl_seen.store(rtl, Ordering::SeqCst);
    }
    Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("greeting")))
}

#[test]
fn a_layout_that_read_is_rtl_is_rebuilt_when_the_locale_turns_rtl() {
    let model = DirectionModel {
        rtl_seen: Arc::new(AtomicBool::new(false)),
    };
    let mut window = make_window_with(RefAny::new(model.clone()), direction_aware_layout);
    window.regenerate_layout().expect("first layout");
    assert!(!model.rtl_seen.load(Ordering::SeqCst), "en-US is left-to-right");

    // `ar-EG` is right-to-left in `LocalizationConfig::default()`.
    let result = window.apply_user_change(&CallbackChange::SetLocale {
        locale: "ar-EG".into(),
    });
    assert_eq!(
        result,
        ProcessEventResult::ShouldRegenerateDomCurrentWindow,
        "layout() read is_rtl(), so its DOM depends on the direction"
    );

    window.regenerate_layout().expect("rebuild");
    assert!(
        model.rtl_seen.load(Ordering::SeqCst),
        "the rebuilt layout() must see the new direction"
    );
}

// Window localizer handed to layout callbacks

/// What the layout callback took of its window's localization.
#[derive(Clone, Default)]
struct Taken {
    localizer: Arc<Mutex<Option<FluentLocalizerHandle>>>,
    calls: Arc<AtomicI32>,
}

extern "C" fn taking_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    if let Some(taken) = data.downcast_ref::<Taken>() {
        taken.calls.fetch_add(1, Ordering::SeqCst);
        *taken.localizer.lock().expect("the lock") = fluent_localizer_of(&info).into_option();
    }
    Dom::create_body()
}

/// Layout callbacks receive the window's localizer so plain-text translation works
/// on any thread (e.g. Android runs app startup and the event loop on different threads).
#[test]
fn the_layout_callback_gets_the_windows_localizer_and_it_speaks_on_another_thread() {
    let taken = Taken::default();
    let mut window = make_window_with(RefAny::new(taken.clone()), taking_layout);
    window.regenerate_layout().expect("first layout");
    assert!(taken.calls.load(Ordering::SeqCst) >= 1);

    let localizer = taken
        .localizer
        .lock()
        .expect("the lock")
        .take()
        .expect("the window made a localizer of the app's resources and the callback got it");
    let (german, english, unknown) = std::thread::spawn(move || {
        let say = |locale: &str, key: &str| {
            localizer
                .translate(locale.into(), key.into(), FmtArgVec::new())
                .as_str()
                .to_string()
        };
        (say("de-DE", "greeting"), say("en-US", "greeting"), say("de-DE", "no-such-key"))
    })
    .join()
    .expect("another thread ends");

    assert_eq!(german, "Hallo", "the window's German, on a thread that never saw the app start");
    assert_eq!(english, "Hello");
    assert_eq!(unknown, "no-such-key", "a key without a message is told as the key");
}

#[test]
fn an_app_that_registered_no_translations_has_no_localizer_to_hand_over() {
    let taken = Taken::default();
    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: taking_layout,
        ctx: OptionRefAny::None,
    };
    let mut window = HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(taken.clone()))),
        SharedUndoManager::new(),
        AppConfig::default(),
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed");
    window.regenerate_layout().expect("first layout");

    assert!(taken.calls.load(Ordering::SeqCst) >= 1);
    assert!(taken.localizer.lock().expect("the lock").is_none());
}

// ---- the SYSTEM's language changing under a running window (the phone's Settings) ----
//
// The platform's shell reports the language (`PlatformWindow::adopt_reported_language`: the Android
// configuration, `NSLocale`, the user's locale name), or a scenario says it (`CallbackChange::
// SetSystemLanguageOverride`, the e2e op `set_system_language`); the window follows it without a
// restart: the laid-out text is translated again in place where the window has no translations of
// its own, or `layout()` runs again (a window with translations says words in its layout), and the
// app's own choice of language outranks the system's.

use azul_core::callbacks::SystemStyleDependency;
use azul_css::accessibility::AccessibilityPreferences;

fn german() -> SystemLanguage {
    SystemLanguage::new("de-DE", false)
}

/// A `layout()` that said what of the system's style it reads (the theme alone) and builds its words
/// as `tr` keys: the language alone is nothing it has to be run again for.
extern "C" fn declared_layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    info.depends_on_system_style(SystemStyleDependency::Theme);
    layout_cb(data, info)
}

/// What a `layout()` that reads the locale saw.
#[derive(Clone, Default)]
struct Seen {
    locale: Arc<Mutex<String>>,
    calls: Arc<AtomicI32>,
}

/// A `layout()` that builds its words for the locale itself, as the apps' `t()` does: it asks.
extern "C" fn locale_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let locale = info.get_locale().as_str().to_string();
    if let Some(seen) = data.downcast_ref::<Seen>() {
        seen.calls.fetch_add(1, Ordering::SeqCst);
        *seen.locale.lock().expect("the lock") = locale;
    }
    Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("greeting")))
}

#[test]
fn a_layout_that_declared_nothing_is_built_again_for_the_new_system_language() {
    // The conservative default (every app written before the declarations existed): any change of
    // the style may be baked into the DOM, so the window asks for it to be built again - and the
    // rebuilt DOM is in the new language.
    let model = Model::new(3);
    let mut window = make_window(model.clone());
    window.regenerate_layout().expect("first layout");
    assert!(has(&laid_out_texts(&window), "Hello"));
    let calls = model.layout_calls.load(Ordering::SeqCst);

    assert!(window.adopt_reported_language(german()), "the language moved: the style is adopted");
    assert!(window.common.regeneration_pending(), "the DOM is to be built again");
    window.regenerate_layout().expect("the rebuild");

    let texts = laid_out_texts(&window);
    assert!(has(&texts, "Hallo"), "got {texts:?}");
    assert!(has(&texts, "3 neue E-Mails"), "got {texts:?}");
    assert!(model.layout_calls.load(Ordering::SeqCst) > calls);
}

#[test]
fn a_layout_that_reads_the_theme_only_is_built_again_for_the_new_system_language_when_the_window_has_translations() {
    // The declaration says what of the STYLE `layout()` reads; the words it says are read from the
    // window's localizer, and a window with translations says them in the language it is in.
    let model = Model::new(3);
    let mut window = make_window_with(RefAny::new(model.clone()), declared_layout);
    window.regenerate_layout().expect("first layout");
    assert!(has(&laid_out_texts(&window), "Hello"));
    let calls = model.layout_calls.load(Ordering::SeqCst);

    assert!(window.adopt_reported_language(german()));
    assert!(window.common.regeneration_pending(), "the DOM is to be built again");
    window.regenerate_layout().expect("the rebuild");
    let texts = laid_out_texts(&window);
    assert!(has(&texts, "Hallo"), "got {texts:?}");
    assert!(has(&texts, "3 neue E-Mails"), "got {texts:?}");
    assert_eq!(
        model.layout_calls.load(Ordering::SeqCst),
        calls + 1,
        "layout() ran once more, for the new language"
    );

    // the same report again (every poll of a shell reports): nothing to adopt
    assert!(!window.adopt_reported_language(german()));
    assert_eq!(model.layout_calls.load(Ordering::SeqCst), calls + 1);
}

#[test]
fn a_layout_that_reads_the_locale_is_built_again_for_the_new_system_language() {
    let seen = Seen::default();
    let mut window = make_window_with(RefAny::new(seen.clone()), locale_layout);
    window.regenerate_layout().expect("first layout");
    assert_eq!(*seen.locale.lock().expect("the lock"), "en-US");
    let calls = seen.calls.load(Ordering::SeqCst);

    assert!(window.adopt_reported_language(german()));
    assert!(window.common.regeneration_pending(), "layout() read the locale: its DOM is stale");
    window.regenerate_layout().expect("the rebuild");

    assert_eq!(*seen.locale.lock().expect("the lock"), "de-DE", "layout() ran again, for the new language");
    assert!(seen.calls.load(Ordering::SeqCst) > calls);
    assert!(has(&laid_out_texts(&window), "Hallo"), "got {:?}", laid_out_texts(&window));
}

#[test]
fn the_override_of_the_systems_language_is_the_same_change_and_an_empty_one_puts_the_platforms_back() {
    let model = Model::new(3);
    let mut window = make_window_with(RefAny::new(model.clone()), declared_layout);
    window.regenerate_layout().expect("first layout");
    let calls = model.layout_calls.load(Ordering::SeqCst);

    let result = window.apply_user_change(&CallbackChange::SetSystemLanguageOverride {
        locale: "de_de.UTF-8".into(),
    });
    assert_eq!(
        result,
        ProcessEventResult::ShouldRegenerateDomCurrentWindow,
        "the window has translations: its DOM is built again"
    );
    assert_eq!(window.common.system_style.language.id.as_str(), "de-DE", "canonical, as the platforms say it");
    window.regenerate_layout().expect("the rebuild");
    assert!(has(&laid_out_texts(&window), "Hallo"), "got {:?}", laid_out_texts(&window));
    assert_eq!(model.layout_calls.load(Ordering::SeqCst), calls + 1, "built again, once");
    assert_eq!(window.common.detected_language.id.as_str(), "en-US", "the platform said nothing else");

    // the platform reports another language meanwhile: the override outranks it, the report is kept
    let french = SystemLanguage::new("fr-FR", false);
    let _ = window.adopt_reported_language(french.clone());
    assert_eq!(window.common.system_style.language.id.as_str(), "de-DE", "the override stands");
    assert_eq!(window.common.detected_language, french, "and the platform's report is remembered");

    // the override dropped: what the platform reports now
    let result = window.apply_user_change(&CallbackChange::SetSystemLanguageOverride { locale: "".into() });
    assert_ne!(result, ProcessEventResult::DoNothing);
    assert_eq!(window.common.system_style.language.id.as_str(), "fr-FR");

    // the same override twice: the second changes nothing
    let _ = window.apply_user_change(&CallbackChange::SetSystemLanguageOverride { locale: "de-DE".into() });
    let again = window.apply_user_change(&CallbackChange::SetSystemLanguageOverride { locale: "de-DE".into() });
    assert_eq!(again, ProcessEventResult::DoNothing);
}

#[test]
fn the_apps_own_language_outranks_the_systems_and_a_system_change_leaves_it() {
    let model = Model::new(3);
    let mut window = make_window_with(RefAny::new(model), declared_layout);
    window.regenerate_layout().expect("first layout");

    // the app chose German (its Language setting)
    let _ = window.apply_user_change(&CallbackChange::SetLocale { locale: "de-DE".into() });
    window.regenerate_layout().expect("the rebuild");
    assert!(has(&laid_out_texts(&window), "Hallo"));

    // the system's language moves to English-GB and back to French: the app's choice stays
    let _ = window.adopt_reported_language(SystemLanguage::new("en-GB", false));
    assert!(has(&laid_out_texts(&window), "Hallo"), "got {:?}", laid_out_texts(&window));
    let _ = window.adopt_reported_language(SystemLanguage::new("fr-FR", false));
    assert!(has(&laid_out_texts(&window), "Hallo"), "got {:?}", laid_out_texts(&window));

    // "System" in the app's setting (an empty locale): the system's language, which is French now -
    // the app has no French resource, so the lookup falls back to English
    let _ = window.apply_user_change(&CallbackChange::SetLocale { locale: "".into() });
    window.regenerate_layout().expect("the rebuild");
    assert!(has(&laid_out_texts(&window), "Hello"), "got {:?}", laid_out_texts(&window));
}

#[test]
fn a_system_language_change_does_not_make_the_overridden_preferences_the_platforms_own() {
    // A window told to take a text scale of 2.0, and the platform reporting a language meanwhile:
    // what the platform said of the accessibility settings is still what it said (nothing), so
    // dropping the override puts the default back instead of keeping the 2.0 for good.
    let mut window = make_window(Model::new(1));
    window.regenerate_layout().expect("first layout");

    let mut scaled = AccessibilityPreferences::default();
    scaled.set_from_text("text_scale", "2.0").expect("a text scale");
    let _ = window.apply_user_change(&CallbackChange::SetAccessibilityOverride {
        preferences: scaled,
        reset: true,
    });
    assert!((window.common.system_style.preferences.effective_text_scale() - 2.0).abs() < 0.001);

    let _ = window.adopt_reported_language(german());
    assert!(
        (window.common.system_style.preferences.effective_text_scale() - 2.0).abs() < 0.001,
        "the override still stands"
    );
    assert!(
        (window.common.detected_preferences.effective_text_scale() - 1.0).abs() < 0.001,
        "and the platform's own report is not the overridden one"
    );

    let _ = window.apply_user_change(&CallbackChange::SetAccessibilityOverride {
        preferences: AccessibilityPreferences::default(),
        reset: true,
    });
    assert!(
        (window.common.system_style.preferences.effective_text_scale() - 1.0).abs() < 0.001,
        "the override dropped: what the platform reports"
    );
    assert_eq!(window.common.system_style.language.id.as_str(), "de-DE", "and the language is the platform's new one");
}

#[test]
fn a_report_of_the_language_and_of_the_settings_together_is_one_change_and_one_event() {
    let mut window = make_window(Model::new(1));
    window.regenerate_layout().expect("first layout");

    let mut reported = AccessibilityPreferences::default();
    reported.set_from_text("text_scale", "1.5").expect("a text scale");
    let told = window.adopt_reported_and_tell(reported, Some(german()));
    assert!(told.is_some(), "something moved");
    assert_eq!(window.common.system_style.language.id.as_str(), "de-DE");
    assert!((window.common.system_style.preferences.effective_text_scale() - 1.5).abs() < 0.001);

    // nothing moved: no adoption, no pass
    assert!(window.adopt_reported_and_tell(reported, Some(german())).is_none());
    // a report that does not look at the language leaves it where it was
    let mut larger = reported;
    larger.set_from_text("text_scale", "2.0").expect("a text scale");
    assert!(window.adopt_reported_and_tell(larger, None).is_some());
    assert_eq!(window.common.system_style.language.id.as_str(), "de-DE");
}

// ---- what the app chose reaches its other windows ----

fn text_scale(window: &HeadlessWindow) -> f32 {
    window.common.system_style.preferences.effective_text_scale()
}

#[test]
fn the_language_and_the_text_size_that_a_person_chose_in_one_window_reach_the_others() {
    let app = Arc::new(AppShared::new(&AppConfig::default()));
    let mut settings = make_window_of(&app, RefAny::new(Model::new(1)), layout_cb);
    let mut other = make_window_of(&app, RefAny::new(Model::new(1)), layout_cb);
    for window in [&mut settings, &mut other] {
        window.regenerate_layout().expect("first layout");
    }
    assert!(!other.adopt_app_mode(), "nothing was chosen yet");

    let mut larger = AccessibilityPreferences::default();
    larger.set_from_text("text_scale", "1.3").expect("a text scale");
    let _ = settings.apply_user_change(&CallbackChange::SetLocale { locale: "de-DE".into() });
    let _ = settings.apply_user_change(&CallbackChange::SetAccessibilityOverride { preferences: larger, reset: true });
    // what the walk over the windows of a platform calls for each of them
    assert!(other.adopt_app_mode());
    other.regenerate_layout().expect("the rebuild");
    assert!(has(&laid_out_texts(&other), "Hallo"), "got {:?}", laid_out_texts(&other));
    assert!((text_scale(&other) - 1.3).abs() < 0.001);
    assert!(!other.adopt_app_mode(), "it shows it already");

    // a window that opens now starts with both
    let mut later = make_window_of(&app, RefAny::new(Model::new(1)), layout_cb);
    later.regenerate_layout().expect("first layout");
    assert!(has(&laid_out_texts(&later), "Hallo"), "got {:?}", laid_out_texts(&later));
    assert!((text_scale(&later) - 1.3).abs() < 0.001);

    // "System" for both: every window follows the system again, one that cannot run an event pass now too
    let _ = settings.apply_user_change(&CallbackChange::SetLocale { locale: "".into() });
    let _ = settings.apply_user_change(&CallbackChange::SetAccessibilityOverride { preferences: AccessibilityPreferences::default(), reset: true });
    assert!(other.adopt_app_mode() && later.adopt_app_mode_deferred());
    for window in [&mut other, &mut later] {
        window.regenerate_layout().expect("the rebuild");
        assert!(has(&laid_out_texts(window), "Hello"), "got {:?}", laid_out_texts(window));
        assert!((text_scale(window) - 1.0).abs() < 0.001);
    }
}

/// The window that was told of a new mode kept its large text as the word of the system: "System" did not bring the size back.
#[test]
fn a_change_of_the_mode_does_not_make_the_chosen_text_size_the_systems_own() {
    let app = Arc::new(AppShared::new(&AppConfig::default()));
    let mut settings = make_window_of(&app, RefAny::new(Model::new(1)), layout_cb);
    let mut other = make_window_of(&app, RefAny::new(Model::new(1)), layout_cb);
    for window in [&mut settings, &mut other] {
        window.regenerate_layout().expect("first layout");
    }
    let mut larger = AccessibilityPreferences::default();
    larger.set_from_text("text_scale", "1.3").expect("a text scale");
    let _ = settings.apply_user_change(&CallbackChange::SetAccessibilityOverride { preferences: larger, reset: true });
    assert!(other.adopt_app_mode());
    // both modes: one of them is another one than the window shows
    for mode in [DarkLightMode::Dark, DarkLightMode::Light] {
        let _ = settings.apply_user_change(&CallbackChange::SetMode { mode: OptionDarkLightMode::Some(mode) });
        let _ = other.adopt_app_mode();
        assert_eq!(other.common.current_window_state().mode, mode);
        assert!((text_scale(&other) - 1.3).abs() < 0.001);
    }
    let _ = settings.apply_user_change(&CallbackChange::SetAccessibilityOverride { preferences: AccessibilityPreferences::default(), reset: true });
    assert!(other.adopt_app_mode());
    assert!((text_scale(&other) - 1.0).abs() < 0.001, "the size of the system: {}", text_scale(&other));
}
