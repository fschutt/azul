//! AzERP's DOM ids and classes, each name defined ONCE, every one carrying
//! the app's `__azerp_` prefix (user ruling 2026-10-02, like the widgets'
//! `__azul_`). A form field's id is made from its view field name by the
//! one helper [`field`] (`__azerp_field-acquisition_cost`): the views name
//! the fields, not this file.

use azul::str::String as AzString;

/// The prefix of every name.
pub const PREFIX: &str = "__azerp_";

macro_rules! names {
    ($($(#[$doc:meta])* $name:ident = $value:literal;)*) => {
        $($(#[$doc])* pub const $name: AzString = AzString::from_const_str(concat!("__azerp_", $value));)*
    };
}

names! {
    /// The window's frame (azul's `AppFrame`), its sidebar, its tab ribbon, its Preview and the
    /// status line.
    FRAME = "frame";
    SIDEBAR = "sidebar";
    RIBBON = "ribbon";
    PREVIEW = "preview";
    STATUS = "status";
    /// The Preview's "Open" button, its card and the card's status pill.
    PREVIEW_OPEN = "preview-open";
    PREVIEW_CARD = "preview-card";
    PREVIEW_TITLE = "preview-title";
    PREVIEW_STATUS = "preview-status";
    /// The designed empty state's buttons: a first record, the CSV import, the sample register.
    EMPTY_NEW = "empty-new";
    EMPTY_IMPORT = "empty-import";
    LOAD_SAMPLE = "load-sample";
    /// The settings page's container.
    SETTINGS = "settings";
    /// The section tabs (the RecordsShell's tab row: the views' menu).
    TABS = "tabs";
    /// The page's tool row (the view's actions).
    TOOLS = "tools";
    /// The page's title.
    PAGE_TITLE = "page-title";
    /// A table view's DataTable.
    TABLE = "table";
    /// The empty state while the records load, or of an empty table.
    EMPTY = "empty";
    /// The record form (the side pane, or the modal's content).
    FORM = "form";
    FORM_TITLE = "form-title";
    FORM_SAVE = "form-save";
    FORM_CANCEL = "form-cancel";
    /// The form's problems.
    FORM_PROBLEMS = "form-problems";
    /// A `form_modal` view's modal.
    MODAL = "modal";
    /// "Delete A-0001?": the question's modal.
    CONFIRM_DELETE = "confirm-delete";
    /// A detail view: its header, its title, its status pill, its tabs.
    DETAIL = "detail";
    DETAIL_TITLE = "detail-title";
    DETAIL_STATUS = "detail-status";
    DETAIL_TABS = "detail-tabs";
    /// The detail's Back button.
    BACK = "back";
    /// The named panels.
    OVERVIEW = "overview";
    SCHEDULE = "schedule";
    SCHEDULE_TABLE = "schedule-table";
    SCHEDULE_CHART = "schedule-chart";
    EMBEDDED = "embedded";
    REPORTS = "reports";
    REPORT_TOTALS = "report-totals";
    REPORT_CATEGORIES = "report-categories";
    REPORT_FORECAST = "report-forecast";
    REPORT_DUE = "report-due";
    REPORT_OVERDUE = "report-overdue";
    IMPORT = "import";
    IMPORT_CHOOSE = "import-choose";
    IMPORT_COMMIT = "import-commit";
    IMPORT_SUMMARY = "import-summary";
    RUN = "run";
    RUN_YEAR = "run-year";
    RUN_NEXT = "run-next";
    RUN_POST = "run-post";
    RUN_TOTAL = "run-total";
    /// The status bar's segments.
    STATUS_COUNT = "status-count";
    STATUS_NOTICE = "status-notice";
    STATUS_SYNC = "status-sync";
    STATUS_LOCAL = "status-local";
    /// A field row's class, a label's class, a pill's class.
    FIELD_ROW = "field-row";
    FIELD_LABEL = "field-label";
    PILL = "pill";
    /// The sidebar's filter box (in the sidebar's header).
    SIDEBAR_FILTER = "sidebar-filter";
    /// The first-run set-up: the screen, its heading, its fields, its button, its problem line.
    SETUP = "setup";
    SETUP_TITLE = "setup-title";
    SETUP_COMPANY = "setup-company";
    SETUP_LANGUAGE = "setup-language";
    SETUP_NAME = "setup-name";
    SETUP_EMAIL = "setup-email";
    SETUP_PASSWORD = "setup-password";
    SETUP_PASSWORD_AGAIN = "setup-password-again";
    SETUP_SUBMIT = "setup-submit";
    SETUP_PROBLEM = "setup-problem";
    /// The login: the screen, its heading, its two fields, its button, its problem line.
    LOGIN = "login";
    LOGIN_TITLE = "login-title";
    LOGIN_EMAIL = "login-email";
    LOGIN_PASSWORD = "login-password";
    LOGIN_SUBMIT = "login-submit";
    LOGIN_PROBLEM = "login-problem";
    /// The "Sign out" button (the sidebar's foot).
    SIGN_OUT = "sign-out";
}

/// The id of a button made from a view action (`__azerp_action-export_csv`,
/// `__azerp_action-/accounting/assets/new` is not a name: the action's id,
/// else its label's words joined by `-`).
#[must_use]
pub fn action(name: &str) -> AzString {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    AzString::from(format!("{PREFIX}action-{slug}"))
}

/// The id of a form field (`__azerp_field-acquisition_cost`).
#[must_use]
pub fn field(name: &str) -> AzString {
    AzString::from(format!("{PREFIX}field-{name}"))
}

/// The id of a section tab or a detail tab (`__azerp_tab-2`).
#[must_use]
pub fn tab(index: usize) -> AzString {
    AzString::from(format!("{PREFIX}tab-{index}"))
}

/// The id of a sidebar page row: the view's id (`__azerp_page-assets_category_list`).
#[must_use]
pub fn page(view_id: &str) -> AzString {
    AzString::from(format!("{PREFIX}page-{view_id}"))
}
