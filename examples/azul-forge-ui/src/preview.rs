//! A window that shows the forge views on the stand-in GitHub (feature `preview`): the
//! repository `acme/payments-api` of the pictures in `design/forge`, with no network and no
//! account. It is what the screenshots and the end-to-end runs look at, and what a person can
//! click through: folders open, branches switch, "Up" goes up.
//!
//! The time is fixed (2026-12-09 12:00 UTC) so a picture taken today equals one taken later.
//! Switches: `--screen code`, `--size WxH`, `--theme`, `--mode`, `--language`, `--shot <png>`.

use std::sync::Arc;

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    l10n::t,
    ui as kit,
};
use azul_forge::{
    github::GithubProvider,
    http::Session,
    provider::RepoPath,
    standin::{StandIn, SIGNED_IN_AS},
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use crate::{
    action::{Action, Bound},
    code::{code_dom, parent_of, CodeView},
    loader::{load_code, CodeRequest},
    strip::Source,
    tabs::{self, RepoTab},
};

/// The screens `--screen` takes.
pub const SCREENS: [&str; 1] = ["code"];

/// What azul-appkit's switches know about the preview.
pub const SPEC: AppSpec = AppSpec {
    name: "AzForgePreview",
    binary: "azforge-preview",
    summary: "shows the forge views on a made-up GitHub (no network, no account)",
    screens: &SCREENS,
    files_help: "",
};

/// The About facts.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzForgePreview",
    version: env!("CARGO_PKG_VERSION"),
    summary: "The forge views of AzDrive and AzCode on made-up data.",
    license: "MIT",
    app_folder: "forgepreview",
};

/// The window is narrower than this: the phone's single column.
const WIDE_FROM: f32 = 700.0;

/// The made-up time everything is relative to (the load), and how long after it the window
/// is looked at ("Updated 12 s ago").
const LOADED_AT: &str = "2026-12-09T12:00:00Z";
const LOOKED_AT_AFTER_MS: i64 = 12_000;

/// Everything the window shows.
struct Preview {
    kit: RefAny,
    standin: Arc<StandIn>,
    loaded_ms: i64,
    rev: Option<String>,
    path: String,
    view: CodeView,
}

impl Preview {
    fn new(kit: RefAny) -> Preview {
        let loaded_ms = parse_iso8601_ms(LOADED_AT).unwrap_or(0);
        let mut preview = Preview {
            kit,
            standin: Arc::new(StandIn::payments_api(loaded_ms)),
            loaded_ms,
            rev: None,
            path: String::new(),
            view: empty_view(),
        };
        preview.reload();
        preview
    }

    /// Asks the stand-in again for the folder and branch shown.
    fn reload(&mut self) {
        let session = Session::new(Box::new(self.standin.clone()), ApiRoot::github_com());
        let mut provider = GithubProvider::new(session, "github.com");
        let request = CodeRequest {
            repo: RepoPath::new("acme", "payments-api"),
            rev: self.rev.clone(),
            path: self.path.clone(),
            source: Source::Live {
                host: String::from("github.com"),
                login: String::from(SIGNED_IN_AS),
                via_cli: false,
                loaded_ms: self.loaded_ms,
                quota: None,
            },
            now_ms: self.loaded_ms,
        };
        self.view = load_code(&mut provider, &request);
    }

    fn now_ms(&self) -> i64 {
        self.loaded_ms + LOOKED_AT_AFTER_MS
    }
}

fn empty_view() -> CodeView {
    CodeView {
        source: Source::Offline { host: String::from("github.com"), drained_ms: None },
        repo: azul_forge::model::Repo::default(),
        rev: String::new(),
        branches: Vec::new(),
        tags: Vec::new(),
        path: String::new(),
        rows: Vec::new(),
        latest: None,
        commit_total: None,
        readme: None,
        readme_open: false,
        languages: Vec::new(),
        release: None,
        release_total: None,
        loading: true,
        error: None,
    }
}

/// What a click does in the preview.
fn handle(app: &mut RefAny, action: Action, _info: &mut CallbackInfo) -> Update {
    let Some(mut preview) = app.downcast_mut::<Preview>() else {
        return Update::DoNothing;
    };
    match action {
        Action::OpenFolder(path) => preview.path = path,
        Action::GoUp => {
            let up = parent_of(&preview.path).to_string();
            preview.path = up;
        }
        Action::Switch(rev) => preview.rev = Some(rev),
        Action::Retry => {}
        _ => return Update::DoNothing,
    }
    preview.reload();
    Update::RefreshDom
}

/// The row of tabs under the title (the products draw them as pills on the leather strip).
fn tab_row(selected: RepoTab) -> Dom {
    let pills: Vec<Dom> = tabs::ALL
        .iter()
        .map(|tab| {
            let on = *tab == selected;
            let css = if on {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px; font-weight: bold; background: system:accent; color: system:selection-text;"
            } else {
                "padding: 6px 14px; margin-right: 6px; border-radius: 8px;"
            };
            azul_appkit::pieces::text(tab.label(None, false)).with_css(css)
        })
        .collect();
    azul_appkit::pieces::flex_row("padding: 8px 16px; flex-shrink: 0;", pills)
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let wide = !info.window_width_less_than(WIDE_FROM);
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<Preview>() else {
        return Dom::create_body();
    };
    let bound = Bound::new(&app, handle);
    let page = code_dom(&guard.view, guard.now_ms(), wide, &bound);
    let title = format!("{} / {}", guard.view.repo.owner, guard.view.repo.name);
    Dom::create_body()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::title_row(&title))
        .with_child(tab_row(RepoTab::Code))
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;")
                .with_child(page),
        )
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(preview) = data.downcast_ref::<Preview>() else {
        return Update::DoNothing;
    };
    let kit_ref = preview.kit.clone();
    drop(preview);
    kit::on_window_created(&kit_ref, &mut info);
    println!("AZFORGE_SCREEN code");
    Update::DoNothing
}

/// Opens the window.
pub fn start() {
    let args = match AppArgs::parse(&SPEC, std::env::args().skip(1)) {
        Ok(args) => args,
        Err(why) => {
            println!("{why}");
            std::process::exit(if why.contains("USAGE") { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &[], &[], args);
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let state = Preview::new(kit_ref.clone());
    let mut window = kit::window_options(&kit_ref, layout, (1100.0, 780.0), (360.0, 480.0), on_window_created);
    window.window_state.title = AzString::from(t("azforge-preview-title"));
    App::create(RefAny::new(state), config).run(window);
}
