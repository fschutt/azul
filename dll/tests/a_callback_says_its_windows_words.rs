//! A callback says the words of its own window.
//!
//! A callback is no layout pass. The engine sets the language and the localizer of its window for
//! the whole call (`<Wrapper>::invoke`, the one way it calls a callback), and
//! `FluentLocalizerHandle::locale_of_running_callback` and `of_running_callback` read them. They
//! hold on every thread, before the first layout pass (on a phone the answer of the first job
//! comes first), and in a second window that speaks another language.
#![cfg(feature = "fluent")]

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};

use azul::desktop::shell2::{
    common::{event::SharedUndoManager, PlatformWindow},
    headless::HeadlessWindow,
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, TimerCallbackReturn, Update},
    dom::Dom,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::{AppConfig, AppTerminationBehavior},
    task::{Duration as TimerDuration, TerminateTimer, ThreadId, ThreadReceiver},
    window::{AzStringPair, StringPairVec},
};
use azul_css::system::SystemLanguage;
use azul_layout::{
    callbacks::{Callback, CallbackInfo, ExternalSystemCallbacks},
    fluent::FluentLocalizerHandle,
    fmt::FmtArgVec,
    thread::{
        Thread, ThreadCallback, ThreadReceiveMsg, ThreadSender, ThreadWriteBackMsg,
        WriteBackCallback,
    },
    timer::{Timer, TimerCallbackInfo, TimerCallbackType},
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

const EN: &str = "greeting = Hello\n";
const DE: &str = "greeting = Hallo\n";

/// What one callback saw of its words.
#[derive(Debug, Clone)]
struct Entry {
    /// Which callback.
    what: &'static str,
    /// How many layout passes the window had run when it was called.
    layout_passes: usize,
    /// The language the engine said the callback runs in, `None` for none.
    locale: Option<String>,
    /// `greeting` said with the localizer the engine handed, in that language: `None` without both.
    said: Option<String>,
}

#[derive(Clone, Default)]
struct Model {
    entries: Arc<Mutex<Vec<Entry>>>,
    layouts: Arc<AtomicUsize>,
}

impl Model {
    fn entries(&self) -> Vec<Entry> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Which callback said what, in what language, in the order they ran.
    fn said(&self) -> Vec<(&'static str, Option<String>, Option<String>)> {
        self.entries()
            .into_iter()
            .map(|e| (e.what, e.locale, e.said))
            .collect()
    }
}

/// What a callback saw: its name, its window's language, `greeting` in it.
fn saw(what: &'static str, locale: &str, said: &str) -> (&'static str, Option<String>, Option<String>) {
    (what, Some(locale.to_string()), Some(said.to_string()))
}

/// What a callback does first: asks the engine for the words of its window.
fn record(data: &mut RefAny, what: &'static str) {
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
    if let Some(model) = data.downcast_ref::<Model>() {
        let entry = Entry {
            what,
            layout_passes: model.layouts.load(Ordering::SeqCst),
            locale,
            said,
        };
        model.entries.lock().unwrap_or_else(PoisonError::into_inner).push(entry);
    }
}

extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    if let Some(model) = data.downcast_ref::<Model>() {
        model.layouts.fetch_add(1, Ordering::SeqCst);
    }
    Dom::create_body().with_child(Dom::create_p_with_text("a window"))
}

/// The window's create callback: runs once, before the first layout pass.
extern "C" fn created(mut data: RefAny, _info: CallbackInfo) -> Update {
    record(&mut data, "create");
    Update::DoNothing
}

/// The create callback of an app that picks its language itself (`--language`, the Language setting).
extern "C" fn created_and_switches(mut data: RefAny, mut info: CallbackInfo) -> Update {
    record(&mut data, "create");
    info.set_locale("en-US".into());
    Update::DoNothing
}

extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    record(&mut data, "timer");
    info.callback_info.close_window();
    TimerCallbackReturn {
        should_update: Update::DoNothing,
        should_terminate: TerminateTimer::Terminate,
    }
}

/// The worker: the answer of a job, for the UI thread.
extern "C" fn worker(_init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
        WriteBackCallback::new(answered),
        RefAny::new(()),
    )));
}

/// The job's answer, on the UI thread (AzTasks' `on_job_done`).
extern "C" fn answered(mut data: RefAny, _answer: RefAny, mut info: CallbackInfo) -> Update {
    record(&mut data, "answer");
    info.close_window();
    Update::DoNothing
}

/// The window's create callback starts the job, as AzTasks' `startup` does.
extern "C" fn created_and_starts_a_job(mut data: RefAny, mut info: CallbackInfo) -> Update {
    record(&mut data, "create");
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(()), data.clone(), ThreadCallback::new(worker)),
    );
    Update::DoNothing
}

/// A window of the system language `language`, with the app's words (`resources`) or without.
fn make_window(
    model: &Model,
    language: &str,
    resources: bool,
    create: extern "C" fn(RefAny, CallbackInfo) -> Update,
) -> HeadlessWindow {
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
    // The loop returns to the test instead of ending the process.
    config.termination_behavior = AppTerminationBehavior::ReturnToMain;

    let mut options = WindowCreateOptions::default();
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = layout;
    options.window_state.layout_callback = LayoutCallback::create(cb);
    options.create_callback = Some(Callback::from_ptr(create)).into();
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

/// Fails the test run, instead of hanging it, when an event loop does not end.
fn watchdog() -> Arc<std::sync::atomic::AtomicBool> {
    let returned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watched = returned.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        if !watched.load(Ordering::SeqCst) {
            eprintln!("the event loop did not return within 60 s");
            std::process::exit(101);
        }
    });
    returned
}

#[test]
fn the_create_callback_says_its_windows_words_before_the_first_layout_pass() {
    let model = Model::default();
    let mut window = make_window(&model, "de-DE", true, created);
    window.invoke_create_callback();

    assert_eq!(
        model.said(),
        vec![saw("create", "de-DE", "Hallo")],
        "no layout pass has run: the callback has its window's German and its localizer"
    );
    assert_eq!(model.entries()[0].layout_passes, 0, "the callback came before the first layout pass");
    assert_eq!(
        FluentLocalizerHandle::locale_of_running_callback().into_option(),
        None,
        "the call returned: this thread runs no callback"
    );
    assert!(FluentLocalizerHandle::of_running_callback().into_option().is_none());
    window.regenerate_layout().expect("the first layout pass");
    assert!(model.layouts.load(Ordering::SeqCst) >= 1);
}

#[test]
fn a_callback_says_the_language_of_its_own_window_not_of_the_window_that_laid_out_last() {
    let english = Model::default();
    let german = Model::default();
    let mut a = make_window(&english, "en-US", true, created);
    let mut b = make_window(&german, "de-DE", true, created);
    a.regenerate_layout().expect("the first window's layout pass");
    b.regenerate_layout().expect("the second window's layout pass: the last on this thread");

    a.invoke_create_callback();
    b.invoke_create_callback();
    assert_eq!(english.said(), vec![saw("create", "en-US", "Hello")]);
    assert_eq!(german.said(), vec![saw("create", "de-DE", "Hallo")]);
    assert!(english.entries()[0].layout_passes >= 1, "a layout pass ran in each window first");
}

#[test]
fn a_window_of_an_app_with_no_translations_has_a_language_and_no_localizer() {
    let model = Model::default();
    let mut window = make_window(&model, "en-US", false, created);
    window.invoke_create_callback();
    assert_eq!(model.said(), vec![("create", Some("en-US".to_string()), None)]);
}

#[test]
fn a_language_the_callback_switches_is_in_force_after_it_and_the_next_callback_says_it() {
    let returned = watchdog();
    let model = Model::default();
    let mut window = make_window(&model, "de-DE", true, created_and_switches);
    window.invoke_create_callback();
    let timer = Timer::create(
        RefAny::new(model.clone()),
        tick as TimerCallbackType,
        ExternalSystemCallbacks::rust_internal().get_system_time_fn,
    )
    .with_delay(TimerDuration::from_millis(20));
    window.start_timer(7, timer);
    window.run().expect("the event loop ends");
    returned.store(true, Ordering::SeqCst);

    let entries = model.entries();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(
        (entries[0].locale.as_deref(), entries[0].said.as_deref()),
        (Some("de-DE"), Some("Hallo")),
        "the call that switches still speaks the old language"
    );
    assert_eq!(
        (entries[1].what, entries[1].locale.as_deref(), entries[1].said.as_deref()),
        ("timer", Some("en-US"), Some("Hello")),
        "a timer's callback says the window's new language"
    );
}

#[test]
fn the_answer_of_a_job_says_its_windows_words() {
    let returned = watchdog();
    let model = Model::default();
    let mut window = make_window(&model, "de-DE", true, created_and_starts_a_job);
    window.invoke_create_callback();
    window.run().expect("the event loop ends: the answer closes the window");
    returned.store(true, Ordering::SeqCst);

    let entries = model.entries();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0].what, "create");
    assert_eq!(entries[1].what, "answer");
    assert_eq!(
        (entries[1].locale.as_deref(), entries[1].said.as_deref()),
        (Some("de-DE"), Some("Hallo")),
        "the write-back callback of a thread's answer, whatever the layout passes did"
    );
}
