//! azlin-appkit: the skeleton the Azlin apps share (build ledger F2, F6, F7).
//!
//! - [`args`]: the switches every app understands (`--screen`, `--size`,
//!   `--theme`, `--mode`, `--shot`, `--sample`, `--data-dir`).
//! - [`app_state`]: an app's state as JSON in a versioned envelope. It has the trait an app
//!   implements, the size cap and the check a state type's test runs. `app_state_ref_any`
//!   (feature `azul`) makes the root `RefAny` with the hooks.
//! - [`css`]: style sheets from outside the app (a book's, a mail's) read
//!   rule by rule, for the app's own policy of what to keep.
//! - [`csv`]: the one CSV reader (a header and its rows; the separator
//!   guessed from the header line).
//! - [`data`]: the per-user data layout - one folder per app under the data
//!   root, keyed as the user's S3 bucket will be.
//! - [`docs`]: the open documents of a document app (AzWriter, AzSheets, AzShow): the sidebar's rows, the
//!   sync pie (the local save state until the sync kit exists), the collaboration switch, the list rules.
//! - [`settings`]: `<app>/settings.json` (app theme, mode, the app's values).
//! - [`azlin_config`]: `~/.azlin/config.json`, the one config every Azlin app
//!   shares (`currentTheme`, `mode`): read at the start, written when the look
//!   changes, so a theme chosen in one app is every app's. Its `endpoints`
//!   section says where the Azlin services are (a profile's built-in
//!   addresses, overridden by the file, the environment, a flag; with where
//!   each value came from).
//! - [`anchors`]: where an app's trust comes from - the update root key compiled into the build
//!   (empty until the owner's key ceremony: "updates are not available in this build"), and the
//!   one function that turns an app's configuration into an update policy. A shipped build
//!   believes constants; the feature `test-hooks` also lets a test config spell a key.
//! - [`shared_endpoint`]: a service's address from the shared config's
//!   `endpoints` section (the meeting server, the tile server, S3), for an
//!   app to weigh under its own switch and variable.
//! - [`update`]: how an app and AzWorkspace talk about updates - the app's registration
//!   (`~/.azlin/apps/<key>/current.json`), the staged update, the "Update now" request, one
//!   app's background check-and-stage under the machine's rollout cohort, and the update
//!   engine's calls (azul's updater with the `azul` feature).
//! - [`shortcuts`]: the keyboard-shortcut table, `Mod` = Cmd / Ctrl.
//! - [`window_place`]: where the main window opens - at its own size in the middle of the screen on
//!   the first start, then where and as big as the user left it (per computer, in the data root's
//!   `.azlin` folder).
//! - [`about`]: the About facts.
//! - [`client_health`]: this device's client health, 0 to 100, for how much background work
//!   it takes on - computed locally from azul's device-state readings (power, battery,
//!   network); only the number may ever travel, never its parts.
//! - [`files`]: file jobs (put / get / get-all / delete) on an azlin-storage drive.
//! - [`history`]: undo / redo of whole-state snapshots ([`UndoHistory`]).
//! - [`job`]: background jobs of the document apps (open, calculate, save, export, import): a token with progress, a cancel flag and a
//!   time budget, the board of running jobs, and the one line that says "Opening ..."; `job_ui` (feature `azul`) runs them on an azul
//!   `Thread` and draws the line and its Cancel button in a status bar.
//! - [`arrive`]: what every app asks of a file that arrives (dropped, picked, sent by the system): is it a kind
//!   it means, is it there, small enough, text - and the words for a refusal (`kit-arrive-*`), plain data; and
//!   `arrive::opened` (feature `azul`), the one reading of the engine's open request as files, texts and links.
//! - `handover` (feature `azul`): a file handed to the system's share sheet (a phone's Export ends there) and what
//!   became of it - shown, no sheet on this platform, or why it could not be shown.
//! - [`follow`]: the top-edge rule of a list with a Preview (the selection and the Preview follow the row at
//!   the list's top edge while it scrolls; a tap holds them until it scrolls on), plain data.
//! - `flow` (feature `azul`): the FLOW editor the writing apps share (AzWriter, AzNotes): the page the
//!   text flows on, the formatting quick access of the sidebar's rail and what a tap on it runs.
//! - `form` (feature `azul`): whether a window is a phone's or a desktop's, how the sidebar starts, what a
//!   choice does to a phone's drawer, the tab strip's offsets.
//! - `list` (feature `azul`): the rows of an app's own scroll box that are in view.
//! - [`insets`]: the room a phone's system keeps for itself (status bar, cutout, home indicator,
//!   keyboard), as cleaned px for a layout.
//! - [`migrate`]: the one-time move of an app's folder from the data folders
//!   older builds used (`azul/`, `Azul/`, `AzNotes/`) into the data root.
//! - [`qr`]: QR codes for paper (byte mode, level M, versions 1 to 10): the
//!   recovery code on AzDrive's emergency kit, a trusted contact's share.
//! - [`phrase`]: words of an app's Fluent resources kept as a key and its arguments until
//!   they are shown ([`phrase::Phrase`], [`phrase::Text`]).
//! - [`l10n_check`]: the checks every app's localization test runs (every key in English and
//!   German, both resources parse).
//! - `l10n` (feature `look`, part of `azul`): an app's words through azul's localization -
//!   its resources registered with the engine, keys in the DOM (`AzString::tr`), the text that
//!   is no DOM text node in the window's language.
//! - [`options`]: the settings page's model - Outlook 2010's Options dialog
//!   (the categories, the header line over each, the ids, what Cancel puts
//!   back).
//! - `pieces` (feature `look`, part of `azul`): the small DOM pieces every
//!   app's screens are built from (text, block, flex column / row, buttons).
//! - `secret_clipboard` (feature `look`, part of `azul`): a secret on the clipboard - concealed,
//!   taken off again after a minute and when the program closes - for the recovery code and the
//!   Azlin Bridge's password in every app that copies one.
//! - `copying` (feature `look`, part of `azul`): what an app says about its copy, said when the clipboard has answered it.
//! - `look` (feature `look`, part of `azul`): the settings page's look -
//!   Outlook 2010's Options dialog in pieces (the category list, the header
//!   line, banded sections, rows, OK / Cancel) - for the kit's page and for an
//!   app that draws its settings itself and links azul its own way (AzMeet).
//! - `backstage` (feature `azul`): the content of the File pages in the
//!   Outlook 2010 look (a page's title, cards, command rows of a button, a
//!   heading and what it does, sections, facts).
//! - `docs_ui` (feature `azul`): the open documents as sidebar rows (sync pie, collaboration icon, the
//!   "New or open" row) and the decoding of what the sidebar reports about them.
//! - [`command_bar_rules`]: the rules of the one search and command bar (search by default, a leading `/` switches to commands,
//!   ranking, Escape order, caps), plain data.
//! - `command_bar` (feature `azul`): the bar itself, row 3 of every Home tab: the field, the popup of commands, the one shortcut
//!   (Ctrl or Cmd and F) and `BarHost`, which an app implements for its state.
//! - [`commands_rules`]: what can be done with one thing (a row, a card, a page) as one list, plain data; `commands` (feature `azul`)
//!   makes of it the main button, the "..." menu, the context menu and a phone's sheet, and draws one out of a few and on or off
//! - `command_line_rules`: what a search line's text asks for, a search or a `/command` the app registered
//! - `edit_line` (feature `azul`): a line of text that reads like text and edits like a field: no box, a pencil beside it that takes the
//!   keyboard, three sizes (the selection's address, a name, the thing a band is about)
//! - `home_band` (feature `azul`): the three rows of the Home tab, the same in every document app: where am I, the thing, the search bar
//! - [`notice_rules`]: how long a notice stands (three seconds and a little for each character, five to fifteen seconds), plain data; `notice`
//!   (feature `azul`) is the one timer per window that empties it, for every app that implements `NoticeHost`
//! - `flow` (feature `azul`): the FLOW editor the writing apps share (AzWriter, AzNotes): the page the
//!   text flows on, the formatting quick access of the sidebar's rail and what a tap on it runs.
//! - `shell` (feature `azul`): the window the document apps stand in, written once: the phone rule, the pads that keep the frame
//!   clear of the cutout, the gesture bar and the keyboard, the tab strip's room and the family's `AppFrame` around what the app built.
//! - [`sidebar_rules`]: the plan of a sidebar as plain data, the same for every app: sections of rows (a list, a tree, sub pages that all
//!   show), tools, the status slot, the account at the foot. `sidebar` (feature `azul`) is the one path from that plan to azul's
//!   `Sidebar`, and the part of its reports every app handles the same way.
//! - [`spelling_rules`]: which dictionaries are asked and when a typed word is judged, plain data; `spelling` (feature `azul`): the red wave under a
//!   misspelled word, the menu on it, the dictionaries a person downloads, the same in every writing app.
//! - `share` (feature `azul`): what happens to a file that goes out (an export: the sentence that says where it is, the share sheet
//!   when the platform has one) and the refusal of a file that comes in above a cap.
//! - `ribbon` (feature `azul`): the office apps' ribbon buttons, columns,
//!   rows and groups (one builder; the app's command type implements
//!   `RibbonCommand`).
//! - `passkey` (feature `azul`): a person confirms an order with a passkey. The line that says what she confirms, the dialog of the system, and the
//!   words for each way in which it can end.
//! - `phone` (feature `azul`): whether a window is a phone's (a touch platform, a narrow or short
//!   window), as every app asks it.
//! - `ui` (feature `azul`): the settings page in the shape of Outlook 2010's
//!   Options dialog (the app's own categories, then General, Data, Shortcuts,
//!   About; a header line, banded sections, OK / Cancel), the
//!   window's title row, the window options (`NoTitle`, `--size`), the app
//!   config (`--theme` / `--mode` over the settings file; with the `haiku-icons`
//!   feature also Haiku's icons for the flora theme, from azlin-icons-haiku), the
//!   `--shot` screenshot timer, and [`files`] jobs on an azul `Thread`.
//!
//! Everything but `pieces` and `ui` is plain Rust and tested without a window:
//! `cargo test -p azlin-appkit`.

pub mod about;
pub mod abuse;
pub mod app_state;
#[cfg(feature = "azul")]
pub mod app_state_ref_any;
#[cfg(test)]
mod app_state_test;
#[cfg(all(test, unix))]
mod private_state_test;
// The shared config, in a crate of its own so that libazul can contain the storage engine
// (see azlin-appkit-config's description). The modules keep their paths here.
pub use azul_storage::file_name::FileName;
pub use azul_appkit_config::{anchors, args, azlin_config, data, phrase};
pub mod arrive;
pub mod client_health;
pub mod command_bar_rules;
pub mod command_line_rules;
pub mod commands_rules;
pub mod css;
#[cfg(feature = "app")]
pub mod csv;
pub mod docs;
pub mod edit_line_rules;
#[cfg(feature = "azul")]
pub mod file_pages;
#[cfg(feature = "app")]
pub mod files;
pub mod find;
pub mod flow_rules;
pub mod follow;
pub mod headless;
pub mod history;
pub mod icons;
pub mod job;
pub mod insets;
#[cfg(feature = "app")]
pub mod l10n_check;
pub mod login_item;
pub mod mail_link;
pub mod migrate;
pub mod notice_rules;
pub mod oauth_clients;
pub mod one_program;
pub mod opened_from;
pub mod options;
pub mod qr;
pub mod said;
pub mod sample;
pub mod settings;
pub mod shared_endpoint;
pub mod shortcuts;
pub mod sidebar_rules;
pub mod spelling_rules;
pub mod this_computer;
pub mod size_class_rules;
pub mod tool_groups;
pub mod update;
pub mod websites;
pub mod window_place;
#[cfg(all(test, feature = "app"))]
mod l10n_tests;
#[cfg(all(test, feature = "app"))]
mod danger_ink_tests;
#[cfg(all(test, feature = "app"))]
mod icon_names_test;
#[cfg(all(test, feature = "azul"))]
mod l10n_switch_tests;
#[cfg(all(test, feature = "azul"))]
mod l10n_short_date_tests;
#[cfg(all(test, feature = "azul"))]
mod title_insets_tests;
#[cfg(all(test, feature = "azul"))]
mod clickable_tests;

#[cfg(feature = "azul")]
pub mod at_login;
#[cfg(feature = "azul")]
pub mod background;
#[cfg(feature = "azul")]
pub mod backstage;
#[cfg(feature = "azul")]
pub mod command_bar;
#[cfg(feature = "azul")]
pub mod commands;
#[cfg(feature = "azul")]
pub mod docs_ui;
#[cfg(feature = "azul")]
pub mod drawer;
#[cfg(feature = "azul")]
pub mod edit_line;
#[cfg(feature = "azul")]
pub mod flow;
#[cfg(feature = "azul")]
pub mod form;
#[cfg(feature = "azul")]
pub mod frame;
#[cfg(feature = "azul")]
pub mod handover;
#[cfg(feature = "azul")]
pub mod home_band;
#[cfg(feature = "azul")]
pub mod ai_page;
#[cfg(feature = "azul")]
pub mod ai_remote;
#[cfg(feature = "azul")]
pub mod job_ui;
#[cfg(feature = "azul")]
pub mod list;
#[cfg(feature = "azul")]
pub mod notice;
#[cfg(feature = "azul")]
pub mod own_version;
#[cfg(feature = "azul")]
pub mod pages_view;
#[cfg(feature = "azul")]
pub mod passkey;
#[cfg(feature = "azul")]
pub mod phone;
/// Writes that never replace what another device wrote, and exports that never replace each other.
pub mod safe_write;
/// The scans and merging saves of an app's files in a folder other devices write into.
#[cfg(feature = "azul")]
pub mod shared_folder;
#[cfg(feature = "azul")]
pub mod scrub;
#[cfg(feature = "look")]
pub mod l10n;
#[cfg(feature = "look")]
pub mod help;
#[cfg(feature = "look")]
pub mod look;
#[cfg(feature = "look")]
pub mod office;
#[cfg(feature = "look")]
pub mod office_password;
#[cfg(feature = "azul")]
pub mod office_password_ui;
#[cfg(feature = "azul")]
pub mod picture;
#[cfg(feature = "look")]
pub mod pieces;
#[cfg(feature = "azul")]
pub mod ribbon;
#[cfg(feature = "azul")]
pub mod text_ribbon;
#[cfg(feature = "azul")]
pub mod picked;
#[cfg(feature = "azul")]
pub mod share;
#[cfg(feature = "azul")]
pub(crate) mod shared_look;
#[cfg(feature = "azul")]
pub mod shell;
#[cfg(feature = "azul")]
pub mod sidebar;
#[cfg(feature = "azul")]
pub mod spelling;
#[cfg(feature = "azul")]
pub mod size_class;
#[cfg(feature = "look")]
pub mod copying;
#[cfg(feature = "look")]
pub mod secret_clipboard;
/// The person is at another app for more than some seconds: what a signed-in session ends with.
#[cfg(feature = "azul")]
pub mod away;
#[cfg(feature = "azul")]
pub mod suspend;
#[cfg(feature = "azul")]
pub mod typeface;
#[cfg(feature = "azul")]
pub mod ui;

pub use about::AboutInfo;
pub use args::{AppArgs, AppSpec, ModePref, Theme};
pub use azlin_config::AzlinConfig;
#[cfg(feature = "app")]
pub use files::{FileJob, FileOutcome};
pub use history::UndoHistory;
pub use settings::AppSettings;
pub use shortcuts::Shortcut;
