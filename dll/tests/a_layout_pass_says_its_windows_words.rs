//! A layout pass says the words of its own window, and code with no window can say a localizer's.
//!
//! The engine sets the language and the localizer of the window for the whole call of its layout
//! callback, as it does for any other callback. `FluentLocalizerHandle::locale_of_running_callback`
//! and `of_running_callback` read them, so an app's layout says its words with no call that copies
//! them in first. The layout depends on the language when the window has translations: a switch
//! builds it again. `FluentLocalizerHandle::enter_words` sets the same words for a start-up path, a
//! worker thread or a test, until its guard drops.
#![cfg(feature = "fluent")]

use std::{
    cell::RefCell,
    sync::{Arc, Mutex, PoisonError},
};

use azul::desktop::shell2::{
    common::{event::SharedUndoManager, PlatformWindow},
    headless::HeadlessWindow,
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::Dom,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::{AppConfig, AppTerminationBehavior},
    window::{AzStringPair, StringPairVec},
};
use azul_css::system::SystemLanguage;
use azul_layout::{
    fluent::FluentLocalizerHandle, fmt::FmtArgVec, window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

const EN: &str = "greeting = Hello\n";
const DE: &str = "greeting = Hallo\n";

/// What the layout passes saw: the language and `greeting` said with what the engine handed.
#[derive(Clone, Default)]
struct Model {
    seen: Arc<Mutex<Vec<(Option<String>, Option<String>)>>>,
}

impl Model {
    fn seen(&self) -> Vec<(Option<String>, Option<String>)> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// `greeting` said with the words of what runs on this thread: `None` without a language or without a localizer.
fn greeting_here() -> (Option<String>, Option<String>) {
    let locale = FluentLocalizerHandle::locale_of_running_callback()
        .into_option()
        .map(|locale| locale.as_str().to_string());
    let said = match (FluentLocalizerHandle::of_running_callback().into_option(), locale.as_deref()) {
        (Some(localizer), Some(locale)) => Some(
            localizer
                .translate(locale.into(), "greeting".into(), FmtArgVec::new())
                .as_str()
                .to_string(),
        ),
        _ => None,
    };
    (locale, said)
}

extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let seen = greeting_here();
    if let Some(model) = data.downcast_ref::<Model>() {
        model.seen.lock().unwrap_or_else(PoisonError::into_inner).push(seen);
    }
    Dom::create_body().with_child(Dom::create_p_with_text("a window"))
}

/// A window of the system language `language`, with the app's words or without.
fn make_window(model: &Model, language: &str, resources: bool) -> HeadlessWindow {
    let mut config = AppConfig::default();
    if resources {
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
    }
    // Hermetic: the window starts in `language` whatever the host desktop says.
    config.system_style.language = SystemLanguage::new(language, false);
    config.termination_behavior = AppTerminationBehavior::ReturnToMain;

    let mut options = WindowCreateOptions::default();
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = layout;
    options.window_state.layout_callback = LayoutCallback::create(cb);
    HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(model.clone()))),
        SharedUndoManager::new(),
        config,
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("a headless window")
}

fn said(locale: &str, word: &str) -> (Option<String>, Option<String>) {
    (Some(locale.to_string()), Some(word.to_string()))
}

#[test]
fn a_layout_pass_says_its_windows_language_and_words() {
    let model = Model::default();
    let mut window = make_window(&model, "de-DE", true);
    window.regenerate_layout().expect("the first layout pass");
    let seen = model.seen();
    assert!(!seen.is_empty(), "the layout callback ran");
    assert!(
        seen.iter().all(|s| *s == said("de-DE", "Hallo")),
        "every pass says its window's German with no help: {seen:?}"
    );
    assert_eq!(
        greeting_here(),
        (None, None),
        "the pass returned: this thread runs no callback"
    );
}

#[test]
fn a_layout_pass_says_the_words_of_its_own_window_not_of_the_one_that_laid_out_last() {
    let english = Model::default();
    let german = Model::default();
    let mut a = make_window(&english, "en-US", true);
    let mut b = make_window(&german, "de-DE", true);
    b.regenerate_layout().expect("the German window's pass");
    a.regenerate_layout().expect("the English window's pass: the last on this thread");
    b.regenerate_layout().expect("the German window again");
    assert!(english.seen().iter().all(|s| *s == said("en-US", "Hello")), "{:?}", english.seen());
    assert!(german.seen().iter().all(|s| *s == said("de-DE", "Hallo")), "{:?}", german.seen());
}

#[test]
fn a_window_with_no_translations_has_a_language_in_its_layout_and_no_localizer() {
    let model = Model::default();
    let mut window = make_window(&model, "en-US", false);
    window.regenerate_layout().expect("the first layout pass");
    let seen = model.seen();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|s| *s == (Some("en-US".to_string()), None)), "{seen:?}");
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    assert!(
        !lw.depends_on_locale,
        "a layout with no words to say does not depend on the language"
    );
}

#[test]
fn a_layout_of_a_window_with_translations_depends_on_the_language() {
    let model = Model::default();
    let mut window = make_window(&model, "de-DE", true);
    window.regenerate_layout().expect("the first layout pass");
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    assert!(
        lw.depends_on_locale,
        "it may say words, so a language switch has to build it again"
    );
}

/// A localizer of the two languages, as an app's `register` makes one.
fn localizer() -> FluentLocalizerHandle {
    let localizer = FluentLocalizerHandle::default();
    assert!(localizer.add_resource("en", EN));
    assert!(localizer.add_resource("de", DE));
    localizer
}

#[test]
fn code_with_no_window_says_a_localizers_words_until_the_guard_drops() {
    assert_eq!(greeting_here(), (None, None), "nothing is said before");
    let localizer = localizer();
    {
        let _words = localizer.enter_words("de-DE");
        assert_eq!(greeting_here(), said("de-DE", "Hallo"));
    }
    assert_eq!(greeting_here(), (None, None), "the guard put back what was there: nothing");
}

#[test]
fn guards_nest_and_each_puts_back_the_words_before_it() {
    let localizer = localizer();
    let outer = localizer.enter_words("de-DE");
    assert_eq!(greeting_here(), said("de-DE", "Hallo"));
    {
        let _inner = localizer.enter_words("en-US");
        assert_eq!(greeting_here(), said("en-US", "Hello"));
    }
    assert_eq!(greeting_here(), said("de-DE", "Hallo"), "the inner guard dropped: the outer words are back");
    drop(outer);
    assert_eq!(greeting_here(), (None, None));
}

#[test]
fn a_thread_that_enters_words_says_them_while_another_thread_says_none() {
    let localizer = localizer();
    let _words = localizer.enter_words("de-DE");
    let other = std::thread::spawn(greeting_here).join().expect("the other thread");
    assert_eq!(other, (None, None), "the words belong to the thread that entered them");
    assert_eq!(greeting_here(), said("de-DE", "Hallo"));
}
