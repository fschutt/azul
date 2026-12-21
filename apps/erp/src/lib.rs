//! AzERP: the ERP on azul. Its first section is asset management (the ERP
//! README calls it "the best first one": 4 views, 11 endpoints).
//!
//! The screens are INTERPRETED from the ERP's view JSON, the way its web
//! frontend does it (`../erp/json/ui/ui.*.json`, README s1 "the UI is
//! interpreted at run time, not generated"): [`views`] holds the serde
//! models of `table` / `form` / `detail` / `wizard` views and turns a view
//! into DataTable columns, form fields, detail tabs and wizard steps. The
//! asset views are a corrected copy of `ui.assets.json` (the required
//! columns the ERP's form left out, both depreciation methods, location and
//! serial number, the maintenance and check-out views no ERP view defines
//! yet). The named panels (`DepreciationSchedulePanel`, ...) are built by
//! hand, as the README says.
//!
//! The model is plain Rust:
//! - [`money`]: amounts in integer minor units (never floats), parsed and
//!   formatted.
//! - [`model`]: the records (asset, category, location, maintenance entry,
//!   check-out) and their files.
//! - [`depreciation`]: straight-line and declining-balance schedules,
//!   monthly pro rata, the book value on a day.
//! - [`store`]: the data tree (`erp/<kind>/<uuid>.json`, one file per
//!   record) and loading it.
//! - [`csv_io`]: CSV export of the register and the schedule, CSV import
//!   with a column mapping.
//! - [`reports`]: totals by category and location, depreciation per year,
//!   maintenance due, overdue check-outs.
//!
//! The window is azul's widget family (`AppFrame`), the same on a desktop and on a phone: the
//! sidebar lists the modules and their pages (Register, Categories, Locations, Maintenance,
//! Check-outs, Reports) with their counts, the tab ribbon (File is the location, then Home, Reports,
//! View) holds the commands the views name, the body is the record table (azul's DataTable,
//! virtualised) or the record's page or a form, the Preview shows the selected record (its details
//! behind (?) buttons), the status line says what is saved. The records are rows of the device's database,
//! read on an azul `Thread` after the sign-in; a change goes to the database first and then, through
//! azlin-pim's write queue, to the record file (azlin-appkit file jobs).

/// The app's state without a window: navigation, forms, what changes write.
pub mod app;
/// The five asset record kinds in the database of this device: what a change writes, the first
/// read (the old record files moved in, the sample), the book read back.
pub mod asset_db;
/// Who is at the window: the gate in front of the ERP, the session, the sign-in drafts.
pub mod access;
/// The first-run set-up, the sign-in, the lock (passwords only through azlin-crypto).
pub mod auth;
/// The 30 view files together: the sidebar's groups and pages, what each endpoint needs.
pub mod catalog;
/// CSV export of the register and a schedule; CSV import with a mapping.
pub mod csv_io;
/// Straight-line and declining-balance schedules, the book value on a day.
pub mod depreciation;
/// AzERP's ops for the scenario files: a first start, the form factor.
pub mod e2e_ops;
/// The files the registry is loaded from.
pub mod erp_data;
/// A database in memory for the tests of the sign-in and the lists.
#[cfg(test)]
#[path = "fake_db_test.rs"]
pub(crate) mod fake_db_test;
/// What the window's tests share: the sample register as a state, the app on it.
#[cfg(test)]
#[path = "fixtures_test.rs"]
pub(crate) mod fixtures_test;
/// The Preview and the selection follow the row at the table's top edge.
pub mod follow;
/// The DOM ids and classes (`__azerp_` prefix), each defined once.
pub mod ids;
/// AzERP's words in English and German.
mod l10n;
#[cfg(test)]
mod l10n_tests;
/// The room the window gives the table, as plain arithmetic.
pub mod metrics;
/// The records (asset, category, location, maintenance entry, check-out)
/// and their files.
pub mod model;
/// Amounts in integer minor units.
pub mod money;
/// What the sidebar, the rail's quick access, the sheet and a phone's table are made of.
pub mod nav;
/// Totals by category and location, the depreciation forecast,
/// maintenance due, overdue check-outs.
pub mod reports;
/// The app against the real registry and the database in memory.
#[cfg(test)]
#[path = "real_db_test.rs"]
mod real_db_test;
/// The generated register the tests of the flows work on (the `--sample` register is the
/// fixture's: `asset_db::fixture_book`).
#[cfg(test)]
pub mod sample;
/// The whole window as one JSON text: what the e2e scenarios and the website's pictures set.
pub mod scene;
/// The data tree (`erp/<kind>/<uuid>.json`) and the records in memory.
pub mod store;
/// The window: the widget family around the interpreted views.
pub mod ui;
/// The view-JSON interpreter (first slice): the ERP's view dialect, routing,
/// labels, view -> columns / fields / tabs / steps, records by field name.
pub mod views;

use azul::prelude::*;
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    shortcuts::Shortcut,
    ui as kit,
};
use chrono::NaiveDate;

// ==== The app's facts ====

/// The screens `--screen` opens, and the paths they are.
pub static SCREENS: [&str; 9] = [
    "register",
    "categories",
    "locations",
    "maintenance",
    "checkouts",
    "reports",
    "import",
    "run",
    "settings",
];

/// The path a `--screen` opens.
#[must_use]
pub fn screen_path(screen: &str) -> &'static str {
    match screen {
        "categories" => "/assets/categories",
        "locations" => "/assets/locations",
        "maintenance" => "/assets/maintenance",
        "checkouts" => "/assets/checkouts",
        "reports" => "/assets/reports",
        "import" => app::IMPORT,
        "run" => "/assets/depreciation-runs/new",
        _ => app::HOME,
    }
}

pub static SPEC: AppSpec = AppSpec {
    name: "AzERP",
    binary: "AzERP",
    summary: "asset management: the register, depreciation, maintenance, check-out / check-in, CSV, reports",
    screens: &SCREENS,
    files_help: "a .csv file of assets to import",
};

pub static ABOUT: AboutInfo = AboutInfo {
    name: "AzERP",
    version: env!("CARGO_PKG_VERSION"),
    summary: "The ERP's asset management on azul: fixed assets with straight-line and declining-balance \
              depreciation, categories, locations, a maintenance log, check-out and check-in, CSV import \
              and export, and reports. The screens come from the ERP's view definitions; every record is \
              a file in your data folder. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: store::APP_FOLDER,
};

/// The keyboard shortcuts the settings page lists: the groups and what the keys do are keys of
/// AzERP's words.
pub static SHORTCUTS: [Shortcut; 6] = [
    Shortcut::new(
        "azerp-shortcuts-register",
        "Up  Down  Page Up  Page Down",
        "azerp-shortcut-move",
    ),
    Shortcut::new(
        "azerp-shortcuts-register",
        "Enter  Double-click",
        "azerp-shortcut-open",
    ),
    Shortcut::new(
        "azerp-shortcuts-register",
        "Click  Shift+Click",
        "azerp-shortcut-sort",
    ),
    Shortcut::new("azerp-shortcuts-register", "Mod+F", "azerp-shortcut-filter"),
    Shortcut::new(
        "azerp-shortcuts-form",
        "Escape",
        "azerp-shortcut-close-form",
    ),
    Shortcut::new("azerp-shortcuts-register", "Mod+C", "azerp-shortcut-copy"),
];

/// The settings page's own categories (none: the kit's are enough).
pub(crate) static APP_CATEGORIES: [&str; 0] = [];

/// The day the app works on: `AZERP_TODAY` (`YYYY-MM-DD`, for scripts that
/// need the same book values every run), else today.
#[must_use]
pub fn today() -> NaiveDate {
    std::env::var("AZERP_TODAY")
        .ok()
        .and_then(|d| model::parse_date(&d))
        .unwrap_or_else(|| chrono::Local::now().date_naive())
}

/// The app's start: switches, the kit (settings, data root), the window.
pub fn start() {
    let args = match AppArgs::from_env(&SPEC) {
        Ok(a) => a,
        Err(message) => {
            println!("{message}");
            std::process::exit(if message.contains("USAGE") { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &APP_CATEGORIES, args.clone());
    // The words first: everything from here is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = l10n::register(&mut config);
    e2e_ops::register_ops(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let mut state = app::State::new(today());
    match args.screen.as_deref() {
        Some("settings") => kit::open_settings(&kit_ref, None),
        Some(screen) => state.open(screen_path(screen)),
        None => {}
    }
    let window_size = args.size.unwrap_or((1280.0, 800.0));
    let mut erp = ui::Erp::new(kit_ref.clone(), state, args.sample, window_size);
    // A CSV file named on the command line: read now (it is outside the data
    // tree), imported once the records are in.
    if let Some(path) = args
        .files
        .iter()
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")))
    {
        // a file over the kit's cap is refused with the kit's sentence, unread
        if let Some(refusal) =
            azul_appkit::share::open_refusal_at(path, azul_appkit::docs::MAX_OPEN_BYTES)
        {
            eprintln!("[AzERP] {}: {refusal}", path.display());
        } else {
            match azul_appkit::files::read_outside(path) {
                Ok(bytes) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    erp.pending_import =
                        Some((name, String::from_utf8_lossy(&bytes).into_owned()));
                }
                Err(e) => eprintln!("[AzERP] {e}"),
            }
        }
    }
    // a phone's window draws under the system bars: the tab strip takes the status bar's place
    let window = azul_appkit::shell::for_the_phone(kit::window_options(
        &kit_ref,
        ui::layout,
        (1280.0, 800.0),
        (800.0, 520.0),
        on_window_created,
    ));
    azlin_app_identity::this_app!().create_app(azul_appkit::app_state_ref_any::state_ref_any(erp), config).run(window);
}

/// The Android entry: the loaded library's constructor starts the app (the other phone apps do the same).
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

/// The window is up: the `--shot` timer, then the records on the file thread.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some((kit_ref, root)) = data
        .downcast_ref::<ui::Erp>()
        .map(|s| (s.kit.clone(), s.data_root()))
    else {
        return Update::DoNothing;
    };
    kit::on_window_created(&kit_ref, &mut info);
    // what the system hands to the app ("Open with AzERP", a CSV shared to it): the import page shows the preview
    info.set_open_handler(app.clone(), ui::share::on_open);
    ui::spawn_load(&mut info, &app, &root);
    // the database opens on a thread (the window shows the wait), and the window locks when idle
    if let Some(mut s) = data.downcast_mut::<ui::Erp>() {
        ui::jobs::start(&mut s, &mut info, &app);
    }
    ui::login::watch_idle(&mut info, &app);
    Update::DoNothing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_opens_a_page_the_views_route() {
        let views = views::ViewFile::assets();
        for screen in SCREENS.iter().filter(|s| **s != "settings") {
            let path = screen_path(screen);
            assert!(
                views.route(path).is_some(),
                "--screen {screen} opens {path}"
            );
        }
        assert_eq!(ABOUT.app_folder, "erp");
    }
}
