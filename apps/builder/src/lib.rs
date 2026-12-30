//! AzBuilder: the window is the CANVAS of azul's builder, whose UI is the
//! debug server's page (opened in the browser at start).
//!
//! The empty `<body>` is deliberate. The builder's first document is "what
//! the window shows right now" (`layout/src/e2e/builder.rs`,
//! `BuilderDocument::from_styled_dom`), and every edit rebuilds this window
//! from the document: a shell, a theme scope or body styles here would be
//! imported into every new design (a margin-less, full-height flex body the
//! user never asked for). The white canvas in dark mode is the design's own
//! page colour, not the app's chrome. Do not "fix" it with
//! `ShellThemeScope::body()` like the other apps (wave-6 LOOK, 2026-10-03).
//!
//! For the same reason the question before the window closes with a design that is in no file is not
//! asked here: the engine puts it beside the design (`layout/src/e2e/close_question.rs`).
//!
//! The download works with a double click: no environment variable, no flag, no terminal. The app
//! asks the engine for its debug server in its own config (`RemoteControlConfig`: a free port on
//! 127.0.0.1, a key made for this run), asks the system to open a link the engine makes
//! (`RemoteControlConfig::running_address`), and says what is missing in a window of its own
//! (`editor`) when the link cannot be opened or the library it links has no server. That
//! library is the static archive with the debug server that the demos pipeline builds for this one
//! app (scripts/demo_apps.toml, `[lib.desktop-debug]`), linked into the executable.

use azul::{prelude::*, widgets::Button};

mod editor;

use editor::{Link, LinkCopy, Notice, Offer};

/// What the app's windows share: the window that tells the user something shows this.
#[derive(Default)]
struct Builder {
    /// What the start has to say (`editor::Outcome::notice`); `None` while nothing does.
    notice: Option<Notice>,
    /// What became of the link that was copied last: the button says it.
    copied: LinkCopy,
}

/// The canvas: an empty body (see the module documentation).
extern "C" fn layout(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
}

/// A scripted run (`AZ_E2E`, `AZ_E2E_TEST`) of a TEST build has no debug server to open.
fn scripted() -> bool {
    #[cfg(feature = "test-hooks")]
    azlin_build_marker::weakened!("test-hooks", "variables-of-a-test-run-choose-what-it-shows");
    scripted_in(cfg!(feature = "test-hooks"), &|name| {
        std::env::var_os(name).is_some()
    })
}

/// [`scripted`] for a build that has the test hooks (`hooks`) or not, where `set` says whether a
/// variable is set. A shipped AzBuilder (RF38) takes no switch from its environment: it is the
/// builder, whatever a shell profile exports.
fn scripted_in(hooks: bool, set: &dyn Fn(&str) -> bool) -> bool {
    hooks && (set("AZ_E2E") || set("AZ_E2E_TEST"))
}

/// A headless run of a TEST build has nobody to show the builder page to. `AZ_BACKEND=headless`
/// stays a windowing choice in a shipped build, which still opens the page (the opener finds
/// no browser and does nothing).
fn headless_in(hooks: bool, backend: Option<&str>) -> bool {
    hooks && backend == Some("headless")
}

/// Whether this run is a TEST build run headless: only such a build looks at `AZ_BACKEND`, a shipped one never reads it.
fn headless() -> bool {
    cfg!(feature = "test-hooks")
        && headless_in(true, std::env::var("AZ_BACKEND").ok().as_deref())
}

/// The text on the clipboard: plain, a link that works once and for a minute, on this machine only.
fn plain_text(text: &str) -> azul::dom::ClipboardContent {
    azul::dom::ClipboardContent {
        plain_text: azul::str::String::from(text),
        styled_runs: azul::vec::StyledTextRunVec::create(),
        html: azul::option::OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    }
}

/// Asks the system's browser to show `address`; whether it could be launched.
fn open_in_browser(address: &str) -> bool {
    azul::url::Url::parse(address)
        .into_result()
        .map(|url| url.open())
        .unwrap_or(false)
}

/// A new link to the editor, from the engine: it works once, and for a minute.
fn new_link() -> Link {
    match azul::image::RemoteControlConfig::running_address().into_option() {
        Some(address) => Link::To(address.as_str().to_string()),
        None => Link::NoServer,
    }
}

/// The window that tells the user what the start found (`editor::Outcome::notice`): a few lines, and
/// the button that copies a link when there is an editor.
extern "C" fn notice_layout(mut data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let Some((notice, copied)) = data
        .downcast_ref::<Builder>()
        .and_then(|b| b.notice.clone().map(|notice| (notice, b.copied)))
    else {
        return Dom::create_body();
    };
    let body = Dom::create_body()
        .with_css("padding: 20px;")
        .with_child(Dom::create_p_with_text(notice.title).with_css("font-size: 18px; font-weight: bold; margin: 0 0 12px 0;"))
        .with_child(Dom::create_p_with_text(notice.text).with_css("margin: 0 0 12px 0;"));
    let mut buttons = Dom::create_div().with_css("display: flex; flex-direction: row;");
    if notice.offer == Offer::CopyLink {
        let mut copy = Button::create(copied.label());
        copy.set_on_click(data.clone(), on_copy);
        buttons = buttons.with_child(copy.dom().with_css("margin-right: 8px;"));
    }
    let mut close = Button::create("Close");
    close.set_on_click(data.clone(), on_close);
    body.with_child(buttons.with_child(close.dom()))
        .with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), data, on_copy_answer)
}

/// The copy button: a new link on the clipboard, at each press.
extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut builder) = data.downcast_mut::<Builder>() else {
        return Update::DoNothing;
    };
    match new_link() {
        Link::To(address) => {
            // the button says "Link copied" when the clipboard has taken it (`on_copy_answer`)
            builder.copied = LinkCopy::NotYet;
            info.set_clipboard_content(plain_text(&address));
        }
        Link::NoServer => builder.notice = Some(editor::no_editor()),
    }
    Update::RefreshDom
}

/// The clipboard has answered: the button says what became of the link.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(answer) = info.get_copy_answer().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut builder) = data.downcast_mut::<Builder>() else {
        return Update::DoNothing;
    };
    builder.copied = LinkCopy::of(answer);
    Update::RefreshDom
}

/// The close button: this window goes, the canvas stays.
extern "C" fn on_close(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.close_window();
    Update::DoNothing
}

/// The window of the notice: small, and above the canvas (which is itself always on top).
fn notice_window() -> WindowCreateOptions {
    let mut window = WindowCreateOptions::create(notice_layout);
    window.window_state.size.dimensions = LogicalSize::create(560.0, 260.0);
    window.window_state.title = azul::str::String::from("AzBuilder");
    window.window_state.flags.is_always_on_top = true;
    window
}

extern "C" fn on_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // A scripted or headless run of a test build has nobody to show the builder page to.
    if scripted() || headless() {
        return Update::DoNothing;
    }
    // The engine makes a link to the editor (a free port of this computer); the system's browser is asked for it.
    let outcome = editor::start(new_link(), &open_in_browser);
    // A link of its own for the terminal: the browser used the other one.
    if let Some(line) = editor::line(&new_link()) {
        eprintln!("{line}");
    }
    if let Some(notice) = outcome.notice() {
        if let Some(mut builder) = data.downcast_mut::<Builder>() {
            builder.notice = Some(notice);
        }
        info.create_window(notice_window());
    }
    Update::DoNothing
}

pub fn run_app() {
    // Every Az app starts in flora.
    let mut config = AppConfig::create().with_theme("flora");
    // Calmet UI, the typeface of every Azlin app.
    azul_fonts_calmet::use_as_default(&mut config);
    if !scripted() {
        // The editor's server, asked for here and not by the environment: a free port on this computer
        // (`AZ_DEBUG=<port>` still names one for a developer). The server answers only whoever has the key of
        // this run, so no other program or web page can drive the window. A test build run headless is driven
        // by a harness, which gives the key in `AZ_DEBUG_KEY`: there the tests are the developer's own.
        config.remote_control.debug_port = azul::option::OptionU16::Some(0);
        config.remote_control.require_key = !headless();
    }
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(Builder::default()), config);
    let mut options = WindowCreateOptions::create(layout);
    options.window_state.flags.is_always_on_top = true;
    options.create_callback = Some(Callback::create(on_start)).into();
    app.run(options);
}

// Android entry point: libazul provides `android_main` (the android-activity glue) and `App::run`
// on Android only stashes the window options for it to read, so the setup runs from a load-time
// constructor, before `ANativeActivity_onCreate` - as in the other demos (azul-maps, azul-paint, ...;
// doc/guide/en/deploying/mobile.md). The shim this replaces named `azul::dll::AndroidApp` and
// `azul::dll::android_main_glue`, which no azul version has had.
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    run_app();
}

#[cfg(test)]
mod tests {
    use super::{headless_in, scripted_in};

    /// RF38: a script variable makes a run "scripted" (no debug page, no `AZ_DEBUG`) in a TEST
    /// build only; a shipped AzBuilder is the builder whatever its environment holds.
    #[test]
    fn only_a_test_build_takes_a_script_for_a_scripted_run() {
        for name in ["AZ_E2E", "AZ_E2E_TEST"] {
            let set = |asked: &str| asked == name;
            assert!(scripted_in(true, &set), "{name}");
            assert!(!scripted_in(false, &set), "{name} scripted a shipped build");
        }
        assert!(!scripted_in(true, &|_| false));
        assert!(!scripted_in(false, &|_| false));
    }

    /// The headless backend is a stand-in switch only in a TEST build, and only for `headless`.
    #[test]
    fn only_a_test_build_takes_the_headless_backend_for_a_stand_in() {
        assert!(headless_in(true, Some("headless")));
        assert!(!headless_in(false, Some("headless")));
        assert!(!headless_in(true, Some("metal")));
        assert!(!headless_in(true, None));
    }

    /// A shipped build of this crate's own tests: the process-level answer follows the feature.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn this_shipped_process_is_never_scripted() {
        assert!(!super::scripted());
    }
}
