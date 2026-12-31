//! AzMail: a mail client in the shape of Outlook 2010, on the public azul API.
//!
//! - **The window is always the real one**: with no account it is the same ribbon, folder pane,
//!   message list and reading pane, empty - the list says "No account yet" and offers Add
//!   Account, as File > Info does. No wizard stands in front of the window.
//! - **Writing needs no account**: New E-mail always opens a message window. Without an account
//!   its From line is typed, and the mail is sent from this computer straight to the
//!   recipients' mail servers (SEND's direct route); its draft, the sent mail and what waits in
//!   its Outbox are Local Folders (`<AzMail folder>/local/`, `account::LOCAL_ID`), a mailbox of
//!   the navigation pane after the accounts. Send / Receive sends what waits there.
//! - **Accounts**: File > Info > Add Account is a wizard (address and password, the incoming
//!   server, how mail is sent); the password or OAuth token goes to the OS keyring, never to a
//!   file. The account is `<AzMail folder>/<account id>/account.json`, its sending settings
//!   `sending.json` (SEND's `SendSettings`) next to it. An account speaks IMAP, POP3 or JMAP
//!   (`account::Protocol`); the wizard finds out which from the address (`autoconfig.rs`) unless
//!   the person chooses.
//! - **Send / Receive** syncs every folder on an azul `Thread` (`sync.rs`; `sources.rs` opens
//!   the server code of the account's protocol: `imap_client.rs`, `pop3_source.rs`,
//!   `jmap_source.rs`) to files (`mail/<folder>/<yyyy>/<mm>/<uid>.eml`, `index.jsonl`,
//!   `state.json`); the status bar shows the progress. A POP3 account has its Inbox from the
//!   server and every other folder on this computer (`local_actions.rs`).
//! - **The window** is the PIM shell (S4): the ribbon (File / Home / Send / Receive / Folder /
//!   View), the navigation pane (Favorites and every account's folder tree with unread counts;
//!   Mail / Calendar / Contacts / Tasks), the message list arranged by date, the reading pane
//!   (the mail on paper, pictures only after "download pictures"), the To-Do bar and the status
//!   bar (`ui_main.rs`).
//! - **File** is a tab whose pages are the body of the frame (`ui_backstage.rs`): the strip, the
//!   tab pills and the gold line stay on top, FILE is the selected tab and the band's search line
//!   searches the pages; Info (the accounts, Add Account, Account Settings, Send/Receive), Print
//!   (the open message to a PDF file, with a picture of its first page), Help (shortcuts,
//!   Options, About), Options, Exit.
//! - **File > Options** is the kit's settings page in a window of its own, as Outlook 2010's
//!   Options dialog (`ui_options.rs`); OK and Cancel close it, the main window stays as it was.
//! - **New / Reply / Reply All / Forward** open a second window (`ui_compose.rs`): From, To / Cc
//!   / Bcc, Subject, a formatting ribbon, azul's shared rich-text editor, attachments; Save writes
//!   a draft into the Drafts folder, Send hands the mail to `send::send_mail` on a `Thread` and
//!   closes the window once it is sent (it is then in Sent Items).
//! - **Azlin accounts** keep the mailbox as files in the user's Azlin drive (`AZLIN_MAIL.md`,
//!   `azlin.rs`, `azlin_sync.rs`): Send / Receive signs in at the token server when the drive's
//!   credentials run out - under the account's keyring lock every AzMail of this user takes
//!   turns at, the keyring re-read first and the rotated drive token written there before the
//!   lock is let go, so a second AzMail on the account never spends a spent token -, sends the
//!   Outbox, then syncs the drive's folders; Archive, Junk, Delete, Move and the read / flag
//!   marks are written into the drive on a `Thread`, a saved draft too.
//!
//! Environment:
//! - `AZMAIL_DATA`: the AzMail folder (default: `AzMail` in the user's data folder).
//! - `AZMAIL_TEST_PASSWORD`, `AZMAIL_TEST_CA`: in a TEST build (`--features test-hooks`) with
//!   `AZ_BACKEND=headless` only, the password to sign in with and a PEM certificate to trust (a
//!   test server's). A shipped AzMail reads neither, whatever its environment holds. A headless
//!   test run never touches the real keyring either: a libazul built with the test hooks serves
//!   it from memory. Such a run also downloads the pictures of a mail from this computer, where a
//!   shipped AzMail takes them from the public internet only.
//! - `AZLIN_TOKEN_URL`, `AZLIN_S3_URL` (over the shared Azlin config's `endpoints`; the switches
//!   `--azlin-token-url`, `--azlin-s3-url` win): where the Azlin services are.
//!
//! On stdout, for scripts: `AZMAIL_ACCOUNT_SAVED <file>`, `AZMAIL_SYNC_START <mail folder>`,
//! `AZMAIL_SYNC_DONE fetched=<n> reused=<n> folders=<n> pushed=<n> removed=<n>`,
//! `AZMAIL_SYNC_FAILED <why>`, `AZMAIL_RULES_DONE looked=<n> moved=<n> marked=<n> deleted=<n>` (the account's rules
//! looked at new mail of the Inbox),
//! `AZMAIL_KEYRING <outcome>`, `AZMAIL_OPEN <folder> <uid>`,
//! `AZMAIL_LIST_SCROLL <first row> <end row> follow|keep` (the list stopped scrolling: the Preview
//! follows the row at its top edge or keeps its message), `AZMAIL_COMPOSE_OPEN <window id>
//! <kind>`, `AZMAIL_DRAFT_SAVED <window id> <uid>`, `AZMAIL_SEND_START <window id>`,
//! `AZMAIL_SEND_DONE <window id> sent|queued|failed <message id or reason>`,
//! `AZMAIL_COMPOSE_CLOSED <window id>`, `AZMAIL_PRINT_PDF <folder> <uid> <bytes>`,
//! `AZMAIL_PRINT_PREVIEW pages=<n> shown=<bool>`, `AZMAIL_PRINTED <file>`,
//! `AZMAIL_OUTBOX_START local`, `AZMAIL_OUTBOX_DONE sent=<n> queued=<n> failed=<n>` (Send /
//! Receive of Local Folders' Outbox), `AZMAIL_SETTINGS_OPEN <window id>`,
//! `AZMAIL_SETTINGS_WINDOW_CLOSED <window id>` (File > Options' window; the kit prints
//! `AZMAIL_SETTINGS_CLOSED ok|cancel`); for Azlin accounts `AZMAIL_AZLIN_SIGNED_IN <drive id>`
//! (the token server gave new credentials), `AZMAIL_AZLIN_DRIVE_CREATED <drive id>`,
//! `AZMAIL_AZLIN_DONE <action> <n>` / `AZMAIL_AZLIN_FAILED <action> <why>` (move, delete, marks,
//! fetch), `AZMAIL_DRAFT_UPLOADED <window id> <key>` / `AZMAIL_DRAFT_UPLOAD_FAILED <window id>
//! <why>`; for an account on Azlin servers `AZMAIL_AZLIN_JOINED <account>` (another computer let this one in). The secret is
//! never printed.

// The mail logic without azul types lives in azlin-mail-core, so a headless process (the Azlin
// Bridge) runs the same code; it keeps its module names here (`azmail::send`, `crate::folders`).
pub use azmail_core::{
    account, args, auth, azlin, categories, dkim, emlheader, folders, head, jmap, jmap_submit, kept, mail_drive, managesieve,
    message, mutf7, oauth, pending_code, phish, pop3, relay, rules, search, send, server_settings, spam, store, submit,
    thread, vouch,
};

pub mod ai_run;
pub mod azlin_sync;
pub mod categorize;
pub mod compose;
pub mod event_stream;
pub mod fraud_run;
pub mod html;
pub mod ids;
pub mod imap_actions;
pub mod imap_client;
pub mod imap_watch;
pub mod jmap_source;
pub mod listing;
pub mod migrate;
pub mod local_actions;
mod mail_commands;
pub mod pop3_source;
pub mod chips;
pub mod rules_run;
pub mod sieve_run;
mod sources;
pub mod spam_run;
pub mod vouch_run;
mod ui_bar;
pub mod pictures;
pub mod sample;
mod sample_de;
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) mod sample_crypt;
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) mod sample_fraud;
pub(crate) mod sample_showcase;
pub mod sending;
pub mod sync;
pub mod told;
pub mod todo;
mod l10n;
#[cfg(test)]
mod l10n_tests;
#[cfg(test)]
mod ai_local_test;
#[cfg(test)]
mod real_pop3_test;
#[cfg(test)]
mod real_server_test;
#[cfg(test)]
mod real_stalwart_test;
#[cfg(test)]
mod sync_cancel_tests;
#[cfg(test)]
mod compose_address_tests;
#[cfg(test)]
mod test_switch_tests;
#[cfg(test)]
mod marks_tests;
#[cfg(test)]
mod sync_drive_tests;
#[cfg(test)]
mod server_mode_test;
mod announce;
mod azlin_gone;
mod crypt;
mod held;
mod ui_contacts;
mod ui_vouch;
mod ui_crypt;
mod ui_fraud;
mod ui_held;
mod mailto;
mod nav;
mod recovery;
#[cfg(feature = "encryption")]
mod space_mail;
#[cfg(not(feature = "encryption"))]
#[path = "space_mail_absent.rs"]
mod space_mail;
mod ui_account;
mod ui_ask;
mod ui_backstage;
mod ui_bridge;
mod ui_compose;
mod ui_frame;
mod ui_home;
mod ui_location;
mod ui_main;
mod ui_migrate;
mod ui_open;
mod ui_options;
mod ui_preview;
mod ui_chips;
mod ui_ai_rules;
mod ui_rules;
mod ui_space;
mod ui_spam;
mod ui_sheet;
mod ui_share;
mod ui_sidebar;
mod ui_tick;
mod ui_watch;
mod writes;

// The tests' helpers (a temporary folder, the SMTP sink) are azlin-mail-core's `testing` ones.
#[cfg(test)]
use azmail_core::testutil;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use account::{Account, Secret};
use args::Screen;
use azul::{
    error::KeyringResult,
    file::FilePath,
    option::OptionThreadSendMsg,
    prelude::*,
    str::String as AzString,
    widgets::ListSelection,
};
use azul_appkit::{
    l10n::{t, t_args, t_text, Arg, Phrase, Text},
    ui as kit,
};
use azul_storage::Drive;
use azul_storage_azul::{azul_keyring::AppKeyrings, azul_transport::AzulTransport, keyring_call};
use listing::{FolderInfo, ListRow, LocalFlags};
use message::MessageView;
use store::{DriveFolder, FolderState, IndexEntry, MailStore};
use sync::{Progress, SyncError, SyncOptions, SyncReport};

pub(crate) use imap_actions::ImapAction;

/// What the item is called that starts AzMail at login (Settings, General).
pub(crate) const LOGIN_ITEM: azul_appkit::login_item::Names =
    azul_appkit::login_item::Names { label: "io.azlin.mail", entry: "io.azlin.mail", script: "AzMail" };
/// The main window's id (the debug server addresses a window by it).
pub(crate) const MAIN_WINDOW_ID: &str = "azmail-main";

/// What AzMail's requests to the Azlin services say they are.
pub(crate) const USER_AGENT: &str = "AzMail";

/// Every window's body: a column as tall as the window (`height: 100%` of the viewport - a
/// flex body without it is only as tall as its content, and the shell's status bar floated
/// in the middle of the window).
pub(crate) const WINDOW_BODY_CSS: &str =
    "display: flex; flex-direction: column; height: 100%; margin: 0px;";

// ==== State ====

/// The app: one per process, shared by the main window and every compose window.
pub(crate) struct MailApp {
    /// The AzMail folder (`AZMAIL_DATA`, else `mail` in the data root): a folder of the data
    /// tree's one drive, which every file of AzMail is written through.
    pub(crate) root: DriveFolder,
    /// The app kit (azlin-appkit): settings.json, the data root, the settings page, the shortcut
    /// table.
    pub(crate) kit: RefAny,
    /// The On-device AI page's state (azlin-appkit `ai_page`): the models, their downloads, the setting.
    pub(crate) ai: RefAny,
    /// The model that sorts mail on this computer, kept between two passes for the idle time of the settings.
    pub(crate) kept_kev: KeptKev,
    /// The spelling of the message windows (azlin-appkit `spelling`): the dictionaries, the marks.
    pub(crate) spelling: RefAny,
    /// The screen `--screen` asked for.
    pub(crate) screen: Screen,
    pub(crate) accounts: Vec<Account>,
    /// The key exchange group each mail host took in its last connection: one memory for the
    /// life of the app, handed to every sync, watch and send, so a second connection to a host
    /// without the first hybrid group does not pay the retry again.
    pub(crate) tls_memory: azmail_core::tls::TlsMemory,
    /// The mailbox shown: an index into `accounts`, or [`MailApp::local_index`] for Local
    /// Folders (the mail written without an account).
    pub(crate) current: Option<usize>,
    /// Local Folders hold mail (a draft, a sent mail, mail in their Outbox): the navigation pane
    /// shows them beside the accounts too.
    pub(crate) local_used: bool,
    /// Secrets in memory for this run, by account id: typed in the wizard, read from the
    /// keyring, or the headless test password.
    pub(crate) secrets: HashMap<String, Secret>,
    /// The keyring operation whose answer is awaited (one at a time: azul keeps only the last
    /// answer).
    pub(crate) keyring: Option<KeyringOp>,
    /// The app's keyrings behind its gate: the start reads nothing, and the person's first action that
    /// needs a secret opens the gate ([`ask_keyring`], the workers' person keyring).
    pub(crate) keyrings: AppKeyrings,
    /// Keyring calls waiting for the one in flight ([`ask_keyring`]).
    pub(crate) keyring_queue: std::collections::VecDeque<KeyringCall>,
    /// DKIM private keys in memory for this run, by account id: made under Account Settings,
    /// Sending, or read from the keyring at Send / Receive; `None`: the keyring has none.
    pub(crate) dkim_keys: HashMap<String, Option<Secret>>,
    /// The key of an account's relay service, as `dkim_keys` has the DKIM key: typed under
    /// Account Settings, Sending, or read from the keyring at Send / Receive; `None`: the keyring
    /// has none.
    pub(crate) relay_keys: HashMap<String, Option<Secret>>,
    /// Where the Azlin services are for this run (the shared Azlin config, the environment,
    /// the switches): the token server a new Azlin account signs in at, an S3 override.
    pub(crate) endpoints: azlin::Endpoints,
    /// The keyring as the sync thread reads and writes it (azul's blocking keyring calls),
    /// with the locks every AzMail of this user takes turns at (`<data root>/.azlin/locks`,
    /// which never leaves the computer): an Azlin account's session is refreshed and written
    /// there only ([`azlin::refresh_shared`]).
    pub(crate) shared_keyring: azcloud_kit::SharedKeyring,
    /// Azlin accounts whose session the user just gave (a typed drive token, a new drive's
    /// session): the next Send / Receive's thread writes it into the keyring under the
    /// account's lock before anything spends its token (never the UI thread: its write could
    /// land after the first refresh and put the spent token back).
    pub(crate) sessions_to_store: std::collections::HashSet<String>,
    /// The open mailboxes of the accounts on Azlin servers.
    pub(crate) mailboxes: space_mail::Mailboxes,

    // -- the navigation pane --
    /// Every mailbox's folders with their unread counts, by mailbox index (the accounts, then
    /// Local Folders); a mailbox's Outbox is one of them while mail waits in it.
    pub(crate) folders: Vec<Vec<FolderInfo>>,
    /// The folder shown (its key, in the current mailbox).
    pub(crate) folder: Option<String>,
    /// Which mailbox trees are open in the navigation pane: slot 0 (Favorites' once) unused,
    /// then one per account, then Local Folders'.
    pub(crate) groups_open: Vec<bool>,
    /// The sidebar was left collapsed to its rail on a desktop (the View tab's Navigation Pane
    /// and the sidebar's own toggle remember it across restarts).
    pub(crate) nav_collapsed: bool,
    /// Mail, Calendar, Contacts, Tasks.
    pub(crate) module: usize,
    /// Folders whose children the sidebar hides: (mailbox, folder key). All open by default.
    pub(crate) closed_folders: std::collections::BTreeSet<(usize, String)>,

    // -- the frame (azul's sidebar family) --
    /// Desktop or phone: `AZMAIL_FORM`, else asked of the window.
    pub(crate) form: azul::widgets::FormFactor,
    /// The sidebar's state: the 18 px rail, the expanded sidebar (a phone's drawer), or the 16 px
    /// handle.
    pub(crate) sidebar: azul::widgets::SidebarState,
    /// Whether the last layout was a phone's (the engine's rule, or `AZMAIL_FORM`): what an event
    /// handler asks (`ui_frame::phone_now`).
    pub(crate) phone: bool,
    /// The form the sidebar's state was last decided for (`ui_frame::follow_form`); `None` before
    /// the first layout.
    pub(crate) form_seen: Option<bool>,
    /// Whether a message has been shown in the reading pane yet. A phone starts with the first one
    /// (`ui_main::on_start_peek`) unless a message was shown before.
    pub(crate) peeked: bool,
    /// Whether the timer of that start peek is running.
    pub(crate) peek_armed: bool,
    /// The Preview's size as a drag left it (0: the widget's default).
    pub(crate) preview_size: f32,
    /// The list's scroll: the rows in view as the list last reported them, the choice that holds
    /// the selection, whether the next scroll report is the selection's own (`nav::ListScroll`).
    /// The selection and the Preview follow the message at the top edge while the list is
    /// scrolled; a click, a tap or a key holds them until it is scrolled on.
    pub(crate) scroll: nav::ListScroll,
    /// The message a phone's action sheet is open for (its uid); `None`: the sheet is closed.
    pub(crate) sheet: Option<u32>,
    /// Whether the platform has a share sheet to offer (WP-F; asked of the engine whenever the
    /// list reports): the phone's sheet shows its Share row and the attachments their buttons
    /// only where it does.
    pub(crate) can_share: bool,

    // -- the message list --
    /// The shown folder's index, as it is on disk.
    pub(crate) entries: Vec<IndexEntry>,
    /// AzMail's own read / flag marks for the shown folder.
    pub(crate) flags: LocalFlags,
    /// `entries` searched, scoped and sorted: what the list shows.
    pub(crate) view: Vec<IndexEntry>,
    /// While the Outbox is shown: each mail's state by its path.
    pub(crate) outbox_waiting: BTreeMap<String, send::OutboxEntry>,
    /// The list's rows (group headers and messages) over `view`.
    pub(crate) rows: Vec<ListRow>,
    /// The first row rendered (the list is virtualised).
    pub(crate) first_row: usize,
    pub(crate) selection: ListSelection,
    pub(crate) search: String,
    /// 0: all mail, 1: unread.
    pub(crate) scope: usize,
    pub(crate) newest_first: bool,

    // -- the reading pane --
    pub(crate) open: Option<OpenMessage>,
    pub(crate) show_reading: bool,
    pub(crate) show_todo: bool,
    pub(crate) plain_text: bool,
    /// The reading pane's zoom in percent (the status bar's zoom, remembered across restarts).
    pub(crate) zoom: f32,
    /// File > About is open (the standard About dialog).
    pub(crate) about_open: bool,

    // -- the ribbon and the backstage --
    /// The ribbon's tab: 0 File (the location), 1 Home, 2 Send / Receive, 3 Folder, 4 View.
    pub(crate) ribbon_tab: usize,
    /// The backstage page shown (`ui_backstage::PAGE_*`); `None` is the mail view.
    pub(crate) backstage: Option<usize>,
    /// File > Print: the open message as a PDF and its preview.
    pub(crate) print: Option<ui_backstage::PrintJob>,
    /// The account being added (the wizard) or edited (Account Settings).
    pub(crate) editor: Option<ui_account::AccountEditor>,
    /// File > Info > Move Mail: the accounts chosen and the copy's run; it stays while the page is closed.
    pub(crate) migration: Option<ui_migrate::Page>,
    /// How mail is moved to a new account (File > Options > Mail; Pull unless the settings say another).
    pub(crate) migration_method: migrate::Method,
    /// File > Info > Rules: the rules of the account being looked at, and the writes of the rules files.
    pub(crate) rules_page: Option<ui_rules::Page>,
    pub(crate) rules_writes: writes::Writes,
    /// File > Options > On-device AI: the sorting rules (the same for every account) and the writes of their files.
    pub(crate) ai_rules_page: Option<ui_ai_rules::Page>,
    pub(crate) ai_rules_writes: writes::Writes,
    /// File > Info > Spam check: the suggestions of the account being looked at, and the writes of its list of senders.
    pub(crate) spam_page: Option<ui_spam::Page>,
    pub(crate) spam_writes: writes::Writes,
    /// File > Info > Restore Mail: what is held of an account.
    pub(crate) held_page: ui_held::Page,
    /// End-to-end encryption: the keys of the accounts, File > Info > Encryption.
    pub(crate) crypt: crypt::Crypt,
    /// The Contacts place: the address book AzContacts keeps.
    pub(crate) contacts: ui_contacts::Book,
    /// What the look at an opened mail knows of the person (`ui_fraud.rs`).
    pub(crate) eyes: Option<ui_fraud::Eyes>,
    /// How the last pass over the bank accounts of each account ended, since the start.
    pub(crate) bank_pass: BTreeMap<String, fraud_run::Pass>,
    /// The category chips over the Inbox are shown (File > Options > Mail, beta; the setting `show_categories`).
    pub(crate) show_chips: bool,
    /// The chip that is selected: only the messages of its category are listed.
    pub(crate) category: Option<categories::Category>,
    /// The category of each message of the shown folder (`categorize::Cache`), read with the folder.
    pub(crate) categories: categorize::Cache,
    /// The corrections of a category: one runs at a time.
    pub(crate) corrections: ui_chips::Corrections,

    // -- Send / Receive --
    pub(crate) sync: SyncState,
    /// What the last pass of each account left undone, by the account's id.
    pub(crate) undone: BTreeMap<String, told::Undone>,
    /// A line for the user in the status bar (a saved setting, a refused action).
    pub(crate) notice: String,
    /// The shared search and command bar of the Home band (`ui_bar`): what it holds as typed, its
    /// popup and its history. `search` is the part of the text that filters the list.
    pub(crate) bar: azul_appkit::command_bar::BarState,
    /// The Azlin accounts on a banned drive (ban contract v1), by account id: the banner over
    /// the account, and no sending from it.
    pub(crate) azlin_bans: HashMap<String, azcloud_kit::Ban>,
    /// The window's clock: marks made here set on the server soon after, Send / Receive by itself.
    pub(crate) clock: ui_tick::Clock,
    /// The Inboxes as they were, so that new mail is announced (`announce`).
    pub(crate) announcer: announce::Announcer,
    /// The IDLE watch of the shown folder (`ui_watch`).
    pub(crate) watching: ui_watch::Watching,
    /// The question over the main window (a confirmation, a folder's name), `ui_ask`.
    pub(crate) ask: Option<ui_ask::Ask>,
    /// How much of a folder its first Send/Receive downloads (the Mail options); `None`: all of it.
    pub(crate) window: Option<sync::Window>,
    /// The OAuth app IDs the person pasted (File > Info > Move Mail).
    pub(crate) app_ids: migrate::AppIds,
    /// The app IDs on their way into the drives of Azlin accounts, for everybody of the drive.
    pub(crate) apps_for_team: Vec<migrate::ForTeam>,
    /// When the drive of an Azlin account last answered what app IDs it has.
    pub(crate) apps_read: HashMap<String, std::time::Instant>,
    /// Ask Mozilla's database of mail providers for a domain nothing else knows (Mail options; off until the
    /// owner decides: the request tells that service the domain).
    pub(crate) isp_database: bool,
    /// How many messages the shown folder has on the server that are not downloaded (its state file).
    pub(crate) not_downloaded: u64,
    /// Group the messages of a folder by conversation: one row each, the newest message (`thread.rs`).
    pub(crate) threads: bool,
    /// The conversation shown open, by its oldest message's UID: all its messages have a row.
    pub(crate) thread_open: Option<u32>,
    /// For each collapsed conversation's row (its newest message's UID), how many messages it holds.
    pub(crate) thread_counts: HashMap<u32, usize>,

    // -- compose windows --
    pub(crate) composes: Vec<ui_compose::Compose>,
    pub(crate) next_compose: u64,
    /// This run's name in the copies a crash leaves of what was being written ([`recovery`]).
    pub(crate) run_id: String,
    /// Held while AzMail runs: a second AzMail leaves those copies alone ([`recovery::claim`]).
    _running: Option<std::fs::File>,
    /// File > Exit was chosen while message windows were open: each closes through its own
    /// guard ("Save changes?", a send's answer), then the main window
    /// (`ui_compose::quit_after_messages`). A Cancel on one of the questions clears it.
    pub(crate) quitting: bool,

    // -- the To-Do bar --
    /// The Azlin data root (the kit's): the shared task store is under it.
    pub(crate) data_root: PathBuf,
    /// The shared task store's tasks (`todo.rs`), open ones first.
    pub(crate) tasks: Vec<azul_pim::task::Task>,
    /// The list a task typed into the To-Do bar goes to.
    pub(crate) task_list: String,
    pub(crate) task_text: String,
    /// The month the calendar shows (year, month, day picked).
    pub(crate) calendar: (u32, u32, u32),
    /// Today (year, month, day), local.
    pub(crate) today: (u32, u32, u32),
}

/// The message shown in the reading pane.
pub(crate) struct OpenMessage {
    pub(crate) folder: String,
    pub(crate) entry: IndexEntry,
    pub(crate) view: Option<MessageView>,
    pub(crate) error: String,
    /// The sanitized HTML part (made when it is first shown).
    pub(crate) sanitized: Option<html::Sanitized>,
    /// "Download pictures" was clicked for this message.
    pub(crate) pictures: bool,
    /// The pictures the mail carries itself (`cid:` parts): shown without asking.
    pub(crate) inline: Vec<message::InlinePicture>,
    /// An Azlin account's message that is in the drive but not here yet (Send/Receive fetched
    /// its header block only): it is being downloaded, and shown once it is.
    pub(crate) fetching: bool,
    /// The Thread downloading this mail's web pictures ("Download pictures"), while it runs.
    pub(crate) pictures_thread: Option<ThreadId>,
    /// What this mail's web pictures have downloaded so far.
    pub(crate) budget: pictures::Budget,
    /// Its remote style sheets downloaded so far, by their place in the mail's list.
    pub(crate) sheets: Vec<(usize, String)>,
    /// The addresses of the web fonts asked for (a sheet that arrives later may declare more).
    pub(crate) fonts_asked: Vec<String>,
    /// A signed or encrypted message: what holds for it, and its documents once it is open.
    pub(crate) crypt: Option<crypt::Shown>,
    /// Whether it is a fraud, by what stands in it; `None` for the person's own mail.
    pub(crate) look: Option<phish::Look>,
    /// What the look could not compare.
    pub(crate) unchecked: Vec<ui_fraud::NotChecked>,
    /// What the QR codes in its own pictures say, as far as they are decoded.
    pub(crate) codes: Vec<String>,
}

pub(crate) enum SyncState {
    Idle,
    Running {
        thread: ThreadId,
        status: String,
        percent: f32,
    },
    /// All of it was done: what the last one came to.
    Done(String),
    /// It came to its end, and a part of it did not do its work: the folders are not all up to date.
    Partly {
        /// What it came to, all of it.
        text: String,
        /// The first thing that was not done, for the line at the foot.
        problem: String,
    },
    /// Send / Receive waits for the system keyring (the password, the drive token, the DKIM
    /// key) before its thread starts; the status bar says what it waits for.
    Waiting(String),
    /// Cancel stopped the last Send / Receive: the folders hold what arrived until then, so the
    /// status bar says that instead of "All folders are up to date.".
    Stopped(String),
    Failed(String),
}

impl SyncState {
    /// Whether a report of the sync running on `thread` is the window's Send / Receive. A
    /// stopped sync still reports (it writes what it has, then says so) and must not touch a
    /// Send / Receive started after it.
    pub(crate) fn runs_on(&self, thread: ThreadId) -> bool {
        matches!(self, SyncState::Running { thread: running, .. } if *running == thread)
    }

    /// Cancel: Send / Receive is free again at once, and the thread it ran on is returned to be
    /// stopped. Waiting for that thread's last word would leave Send / Receive dead while it
    /// hangs in a server's answer.
    pub(crate) fn cancel(&mut self) -> Option<ThreadId> {
        let SyncState::Running { thread, .. } = self else {
            return None;
        };
        let thread = *thread;
        *self = SyncState::Stopped(t("azmail-send-receive-stopped"));
        Some(thread)
    }
}

/// A keyring operation of the UI thread. An Azlin account's refreshed session is never stored
/// from here: the sync thread writes it under the account's lock ([`azlin::refresh_shared`]),
/// where a later write of the UI thread could put a spent drive token back over another AzMail's
/// newer one.
pub(crate) enum KeyringOp {
    Store,
    /// A secret read to sync this account.
    Get { account: String },
    /// A DKIM private key stored.
    StoreDkim,
    /// The DKIM private key read to sign this account's mail.
    GetDkim { account: String },
    /// The key of a relay service stored.
    StoreRelay,
    /// The key of the account's relay service read to send its mail.
    GetRelay { account: String },
    /// A password read for File > Info > Move Mail.
    GetMigrate { account: String },
    /// The Azlin Bridge's password, read into the clipboard (Account Settings, Other programs).
    GetBridge,
}

impl KeyringOp {
    /// The person's action this operation serves, for the gate's record of what opened it.
    fn why(&self) -> &'static str {
        match self {
            KeyringOp::Store => "keep a password",
            KeyringOp::Get { .. } => "read a password",
            KeyringOp::StoreDkim => "keep a signing key",
            KeyringOp::GetDkim { .. } => "read a signing key",
            KeyringOp::StoreRelay => "keep a relay key",
            KeyringOp::GetRelay { .. } => "read a relay key",
            KeyringOp::GetMigrate { .. } => "move mail",
            KeyringOp::GetBridge => "copy the bridge password",
        }
    }
}

/// A keyring call: store `secret` under `key`, or (`secret` is `None`) read `key`.
pub(crate) struct KeyringCall {
    pub(crate) op: KeyringOp,
    pub(crate) key: String,
    pub(crate) secret: Option<Secret>,
}

/// What the start says of a new drive whose recovery code may not have been shown
/// ([`pending_code`]: the marker is written before the wrap is published and taken away once the page
/// has the code): the drive and what is true of it. The marker goes once it is said, so that it is said
/// once; one that cannot be read is said too - never taken for "nothing pending". `None`: no marker.
fn pending_code_notice(root: &DriveFolder) -> Option<String> {
    match pending_code::read(&root.path()) {
        Ok(None) => None,
        Ok(Some(pending)) => {
            // collapse-ok: a marker that stays costs the same notice at the next start.
            let _ = pending_code::clear(&root.path());
            // What is true depends on whether the page had the code: a code that was shown and not
            // confirmed is no code that was "never shown", and its drive is no empty one to replace
            // (X-DELTA-APPS3-5).
            let key = if pending.shown {
                "azmail-pending-code-shown"
            } else {
                "azmail-pending-code"
            };
            Some(t_args(
                key,
                &[("drive", Arg::from(pending.drive_id.as_str()))],
            ))
        }
        Err(why) => Some(t_args(
            "azmail-pending-code-unreadable",
            &[("why", Arg::from(why.as_str()))],
        )),
    }
}

impl MailApp {
    /// The Send / Receive of `account` ended as `sync` says.
    fn pass_ended(&mut self, account: String) {
        match told::undone(&self.sync) {
            Some(undone) => self.undone.insert(account, undone),
            None => self.undone.remove(&account),
        };
    }

    fn create(
        root: DriveFolder,
        kit: RefAny,
        screen: Screen,
        accounts: Vec<Account>,
        endpoints: azlin::Endpoints,
    ) -> MailApp {
        let today = local_today();
        let n = accounts.len();
        let data_root = kit_data_root(&kit);
        // The drive index keeps this computer's copies of encrypted drives in the user's
        // cache folder between runs, as AzDrive does.
        mail_drive::set_index_cache_root(
            user_cache_dir().map(|dir| dir.join("AzMail").join("drive-index")),
        );
        // The poison pill of the analysis of a file and of the decode of a stored transform: a
        // crafted stream that ended the program three times is stored as it is from then on
        // (X-DELTA-AZDRIVE-KEYS-44; AzDrive names its folder the same way).
        #[cfg(feature = "encryption")]
        azul_storage::crypto::codec::set_analysis_marker_dir(
            user_cache_dir().map(|dir| dir.join("AzMail").join("analysis")),
        );
        // The account sessions' locks are the keyring's: every AzMail and Azlin app of this
        // user that reaches the same entries takes turns there.
        let keyrings = AppKeyrings::closed("a mail action");
        let shared_keyring = azcloud_kit::SharedKeyring::new(
            keyrings.user(),
            azul_storage::keyring::KeyringNamespace::azlin_shared(),
        );
        // A drive "Create drive" made whose recovery code may not have been shown: said once
        // (X-DELTA-KEYS2-4).
        let pending_notice = pending_code_notice(&root);
        // Read once, before the window (as the kit reads settings.json).
        let todo = todo::load(&data_root);
        let settings = {
            let mut kit = kit.clone();
            let settings = kit
                .downcast_ref::<kit::Kit>()
                .map(|k| k.settings.clone())
                .unwrap_or_default();
            settings
        };
        let ai = {
            let mut handle = kit.clone();
            let models = handle
                .downcast_ref::<kit::Kit>()
                .map_or_else(std::path::PathBuf::new, |k| azul_appkit::ai_page::models_root(&k));
            azul_appkit::ai_page::AiPanel::create(&kit, models, keyrings.clone())
        };
        let kept_kev = KeptKev::default();
        azul_appkit::ai_page::AiPanel::on_delete(&ai, {
            let kept = kept_kev.clone();
            std::sync::Arc::new(move || kept.let_go())
        });
        let run_id = new_id();
        let spelling = azul_appkit::spelling::create(&kit);
        let mut app = MailApp {
            _running: recovery::claim(&root, &run_id),
            spelling,
            root,
            kit,
            ai,
            kept_kev,
            screen,
            accounts,
            tls_memory: azmail_core::tls::TlsMemory::new(),
            current: None,
            local_used: false,
            secrets: HashMap::new(),
            keyring: None,
            keyrings,
            keyring_queue: std::collections::VecDeque::new(),
            dkim_keys: HashMap::new(),
            relay_keys: HashMap::new(),
            endpoints,
            shared_keyring,
            sessions_to_store: std::collections::HashSet::new(),
            mailboxes: space_mail::Mailboxes::default(),
            // The accounts, then Local Folders.
            folders: vec![Vec::new(); n + 1],
            folder: None,
            groups_open: vec![true; n + 2],
            nav_collapsed: false,
            module: 0,
            closed_folders: std::collections::BTreeSet::new(),
            form: azul_appkit::form::form_from_env(ui_frame::FORM_VAR),
            sidebar: azul::widgets::SidebarState::Rail,
            phone: false,
            form_seen: None,
            peeked: false,
            peek_armed: false,
            preview_size: 0.0,
            scroll: nav::ListScroll::new(),
            sheet: None,
            can_share: false,
            entries: Vec::new(),
            flags: LocalFlags::create(),
            view: Vec::new(),
            outbox_waiting: BTreeMap::new(),
            rows: Vec::new(),
            first_row: 0,
            selection: ListSelection::create(),
            search: String::new(),
            scope: 0,
            newest_first: true,
            open: None,
            show_reading: true,
            show_todo: true,
            about_open: false,
            plain_text: false,
            zoom: 100.0,
            // Home: the commands are the mail view's first need (tab 0 is File, the location)
            ribbon_tab: 1,
            backstage: None,
            print: None,
            editor: None,
            migration: None,
            migration_method: migrate::Method::default(),
            rules_page: None,
            rules_writes: writes::Writes::default(),
            ai_rules_page: None,
            ai_rules_writes: writes::Writes::default(),
            spam_page: None,
            spam_writes: writes::Writes::default(),
            held_page: ui_held::Page::default(),
            crypt: crypt::Crypt::default(),
            contacts: ui_contacts::Book::default(),
            eyes: None,
            bank_pass: BTreeMap::new(),
            show_chips: false,
            category: None,
            categories: categorize::Cache::default(),
            corrections: ui_chips::Corrections::default(),
            sync: SyncState::Idle,
            undone: BTreeMap::new(),
            notice: pending_notice.unwrap_or_default(),
            bar: azul_appkit::command_bar::BarState::default(),
            azlin_bans: HashMap::new(),
            clock: ui_tick::Clock::new(std::time::Instant::now(), false),
            announcer: announce::Announcer::default(),
            watching: ui_watch::Watching::default(),
            ask: None,
            window: Some(sync::Window::RECENT),
            app_ids: migrate::AppIds::default(),
            apps_for_team: Vec::new(),
            apps_read: HashMap::new(),
            isp_database: false,
            not_downloaded: 0,
            threads: true,
            thread_open: None,
            thread_counts: HashMap::new(),
            composes: Vec::new(),
            quitting: false,
            next_compose: 1,
            run_id,
            data_root,
            tasks: todo.tasks,
            task_list: todo.new_task_list,
            task_text: String::new(),
            calendar: today,
            today,
        };
        // The view as it was left: the View tab's switches and the zoom, in the kit's
        // settings.json (File > Options' Cancel reads them again the same way).
        ui_main::read_view_settings(&mut app, &settings);
        // a phone starts with the drawer shut (the rail); a desktop as it was left
        app.sidebar = azul_appkit::form::initial_sidebar(app.form, azul_appkit::form::touch_platform(), app.nav_collapsed);
        if n > nav::MAX_MAILBOXES {
            eprintln!(
                "[azmail] the sidebar lists {} mailboxes: {} more are left out",
                nav::MAX_MAILBOXES,
                n - nav::MAX_MAILBOXES
            );
        }
        app
    }

    /// The account shown; `None` with Local Folders shown, or nothing.
    pub(crate) fn current_account(&self) -> Option<&Account> {
        self.current.and_then(|i| self.accounts.get(i))
    }

    /// Why the account `account_id` sends nothing (its Azlin drive is banned), if it does not.
    pub(crate) fn sending_refused(&self, account_id: &str) -> Option<Text> {
        let now = u64::try_from(now_unix()).unwrap_or(0);
        azlin_sync::sending_refused(self.azlin_bans.get(account_id), now)
    }

    /// Local Folders' place among the mailboxes: after the accounts.
    pub(crate) fn local_index(&self) -> usize {
        self.accounts.len()
    }

    /// Local Folders are the mailbox shown.
    pub(crate) fn shows_local(&self) -> bool {
        self.current == Some(self.local_index())
    }

    /// The navigation pane shows Local Folders: always without an account (where mail written
    /// without one goes), else while they hold mail.
    pub(crate) fn local_visible(&self) -> bool {
        self.accounts.is_empty() || self.local_used
    }

    /// The folders of the Azlin accounts here, where the OAuth app IDs of their drives are.
    pub(crate) fn app_folders(&self) -> Vec<PathBuf> {
        self.accounts
            .iter()
            .filter(|account| account.is_azlin())
            .map(|account| account::account_dir(&self.root, &account.id).path())
            .collect()
    }

    /// The id of mailbox `index`: an account's, or Local Folders' (`account::LOCAL_ID`).
    pub(crate) fn mailbox_id(&self, index: usize) -> Option<String> {
        if index == self.local_index() {
            return Some(String::from(account::LOCAL_ID));
        }
        self.accounts.get(index).map(|a| a.id.clone())
    }

    /// The mail files of mailbox `index`: an account's synced files, or Local Folders'.
    pub(crate) fn store_of(&self, index: usize) -> Option<MailStore> {
        if index == self.local_index() {
            return Some(MailStore::new(account::account_dir(&self.root, account::LOCAL_ID)));
        }
        self.accounts
            .get(index)
            .map(|a| MailStore::new(account::mail_root(&self.root, a)))
    }

    /// The current mailbox's mail files.
    pub(crate) fn store(&self) -> Option<MailStore> {
        self.current.and_then(|i| self.store_of(i))
    }

    /// Where the messages of the current mailbox's folder `folder` are read from: the Outbox's
    /// are in the mailbox's own folder (`<id>/outbox/<entry>.eml`), every other folder's in its
    /// mail folder.
    pub(crate) fn message_store(&self, folder: &str) -> Option<MailStore> {
        if folder == listing::OUTBOX_KEY {
            let id = self.mailbox_id(self.current?)?;
            return Some(MailStore::new(account::account_dir(&self.root, &id)));
        }
        self.store()
    }

    /// The current mailbox's Outbox as list entries, with each mail's state by its path (what
    /// its row says: `listing::outbox_line`).
    fn outbox_list(&self) -> (Vec<IndexEntry>, BTreeMap<String, send::OutboxEntry>) {
        let waiting = self
            .current
            .and_then(|i| self.mailbox_id(i))
            .map(|id| send::outbox_entries(&self.root, &id))
            .unwrap_or_default();
        let index = send::outbox_index(&waiting);
        let states = index
            .iter()
            .zip(&waiting)
            .map(|(row, entry)| (row.path.clone(), entry.clone()))
            .collect();
        (index, states)
    }

    /// Reads every mailbox's folders and their unread counts (from the index and flag files):
    /// each account's synced folders, Local Folders' Drafts and Sent Items, and every Outbox
    /// with mail in it (Local Folders' always).
    pub(crate) fn reload_folders(&mut self) {
        let local = self.local_index();
        let mut folders = Vec::with_capacity(local + 1);
        let mut local_used = false;
        for i in 0..=local {
            let mut list = self.store_of(i).map(|s| folder_infos(&s)).unwrap_or_default();
            let waiting = self
                .mailbox_id(i)
                .map_or(0, |id| send::outbox_entries(&self.root, &id).len());
            if i == local {
                local_used = !list.is_empty() || waiting > 0;
                listing::with_local_folders(&mut list);
            }
            if waiting > 0 || i == local {
                list.push(listing::outbox_folder(waiting));
            }
            let dropped = nav::cap_folders(&mut list);
            if dropped > 0 {
                eprintln!(
                    "[azmail] the sidebar lists {} folders of a mailbox: {dropped} more are left out",
                    nav::MAX_FOLDERS
                );
            }
            folders.push(list);
        }
        self.folders = folders;
        self.local_used = local_used;
        if self.groups_open.len() != local + 2 {
            self.groups_open.resize(local + 2, true);
        }
        let current = self.current.and_then(|i| self.folders.get(i));
        let still_there = self
            .folder
            .as_ref()
            .is_some_and(|f| current.is_some_and(|list| list.iter().any(|row| &row.key == f)));
        if !still_there {
            // The Inbox first, as Outlook opens.
            self.folder = current.and_then(|list| {
                list.iter()
                    .find(|f| f.role == folders::Role::Inbox)
                    .or_else(|| list.first())
                    .map(|f| f.key.clone())
            });
            self.first_row = 0;
            self.selection = ListSelection::create();
        }
    }

    /// Reads the shown folder's index and flags (the Outbox: what waits in it), and rebuilds
    /// the list.
    pub(crate) fn reload_messages(&mut self) {
        let outbox = self.folder.as_deref() == Some(listing::OUTBOX_KEY);
        self.outbox_waiting.clear();
        let (entries, flags) = match (self.store(), self.folder.as_ref()) {
            (Some(_), Some(_)) if outbox => {
                let (index, states) = self.outbox_list();
                self.outbox_waiting = states;
                (index, LocalFlags::create())
            }
            (Some(store), Some(folder)) => {
                let flags = match read_flags(&store, folder) {
                    Ok(flags) => flags,
                    // The marks of this folder cannot be READ: they are not "none". The list shows
                    // everything unread, the file stays as it is, and a mark made now is merged
                    // into it only once it can be read again (X-DELTA-APPS3-6).
                    Err(why) => {
                        self.notice = t_args(
                            "azmail-error-read-marks",
                            &[("why", Arg::from(why.as_str()))],
                        );
                        LocalFlags::create()
                    }
                };
                (read_index(&store, folder), flags)
            }
            _ => (Vec::new(), LocalFlags::create()),
        };
        self.entries = entries;
        self.flags = flags;
        // The categories the chips count (a small file; nothing is read while the chips are off).
        self.categories = match (self.store(), self.folder.as_ref()) {
            (Some(store), Some(folder)) if self.show_chips && !outbox => categorize::Cache::read(&store, folder),
            _ => categorize::Cache::default(),
        };
        // What the folder's first Send/Receive left on the server (its state file says).
        self.not_downloaded = match (self.store(), self.folder.as_ref()) {
            (Some(store), Some(folder)) if !outbox => store
                .get(&store::state_key(folder))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| FolderState::from_json(&text))
                .map_or(0, |state| state.not_downloaded),
            _ => 0,
        };
        self.rebuild_view();
        if let Some(open) = self.open.as_mut().filter(|_| outbox) {
            // The Outbox numbers its rows anew each time: its open mail is found by its file.
            match self.entries.iter().find(|entry| entry.path == open.entry.path) {
                Some(entry) => open.entry = entry.clone(),
                None => self.open = None,
            }
        }
        let open_uid = self.open.as_ref().map(|o| (o.folder.clone(), o.entry.uid));
        if let Some((folder, uid)) = open_uid {
            let here = self.folder.as_deref() == Some(folder.as_str())
                && self.entries.iter().any(|e| e.uid == uid);
            if !here {
                self.open = None;
            }
        }
    }

    /// Searches, scopes, sorts and groups the shown folder's messages into the list's rows.
    pub(crate) fn rebuild_view(&mut self) {
        let unread_only = self.scope == 1;
        // A chip filters while it is shown; a chip left over from another folder lets everything through.
        let category = self.category.filter(|_| ui_chips::shown(self));
        let mut view: Vec<IndexEntry> = self
            .entries
            .iter()
            .filter(|e| listing::matches_search(e, &self.search))
            .filter(|e| !unread_only || !self.flags.is_read(e))
            .filter(|e| category.is_none_or(|c| chips::category_of(e, &self.categories) == c))
            .cloned()
            .collect();
        // Conversations: one row each, until the user opens one. A search, the unread filter and the Outbox
        // list messages, not conversations.
        self.thread_counts.clear();
        if self.threads && self.search.is_empty() && !unread_only && category.is_none() && self.folder.as_deref() != Some(listing::OUTBOX_KEY) {
            view = self.collapse_conversations(view);
        }
        listing::sort_by_date(&mut view, self.newest_first);
        // The selection is by row, and new mail moves the rows: it stays on its MESSAGES, or Delete
        // would take the mail that stands where the chosen one stood.
        let selected = ui_main::selected_uids(self);
        let selected = if self.folder.as_deref() == Some(listing::OUTBOX_KEY) {
            listing::same_files(&self.view, &selected, &view)
        } else {
            selected
        };
        let today = chrono::NaiveDate::from_ymd_opt(
            self.today.0 as i32,
            self.today.1,
            self.today.2,
        )
        .unwrap_or_default();
        self.rows = listing::grouped_rows(&view, today, &chrono::Local);
        self.view = view;
        if !self.selection.is_empty() {
            let rows = listing::rows_of(&self.rows, &selected);
            self.selection = ListSelection::create();
            self.selection.select_keys(rows);
        }
        if self.first_row >= self.rows.len() {
            self.first_row = 0;
        }
    }

    /// `view` with each conversation of more than one message cut to its newest, except the open one; the sizes
    /// of the cut ones are noted in `thread_counts`.
    fn collapse_conversations(&mut self, view: Vec<IndexEntry>) -> Vec<IndexEntry> {
        let mut keep: std::collections::HashSet<u32> = std::collections::HashSet::with_capacity(view.len());
        for group in thread::conversations(&view) {
            match group.as_slice() {
                [first, ..] if Some(*first) == self.thread_open => keep.extend(group.iter().copied()),
                [_] => keep.extend(group.iter().copied()),
                [_, .., newest] => {
                    keep.insert(*newest);
                    self.thread_counts.insert(*newest, group.len());
                }
                [] => {}
            }
        }
        view.into_iter().filter(|entry| keep.contains(&entry.uid)).collect()
    }

    /// The oldest message's UID of the conversation that has the message `uid` (its key for `thread_open`).
    pub(crate) fn conversation_of(&self, uid: u32) -> Option<u32> {
        thread::conversations(&self.entries)
            .into_iter()
            .find(|group| group.contains(&uid))
            .and_then(|group| group.first().copied())
    }

    /// The message of list row `index`, if it is a message.
    pub(crate) fn entry_of_row(&self, index: usize) -> Option<&IndexEntry> {
        match self.rows.get(index) {
            Some(ListRow::Message(uid)) => self.view.iter().find(|e| e.uid == *uid),
            _ => None,
        }
    }

    /// Shows mailbox `index` (an account's Inbox, Local Folders' Drafts).
    pub(crate) fn show_account(&mut self, index: usize) {
        // A question names a folder and messages of the mailbox it was asked over: its answer must not
        // act on another one.
        self.ask = None;
        self.current = Some(index);
        self.folder = None;
        self.open = None;
        self.reload_folders();
        self.reload_messages();
    }

    /// Shows folder `key` of the current account.
    pub(crate) fn show_folder(&mut self, key: &str) {
        if self.folder.as_deref() == Some(key) {
            return;
        }
        self.ask = None;
        self.folder = Some(key.to_string());
        self.first_row = 0;
        self.selection = ListSelection::create();
        self.open = None;
        self.category = None;
        self.reload_messages();
    }

    /// Opens message `uid` of the shown folder in the reading pane, and marks it read here.
    /// Returns the flags to save when the mark changed them.
    pub(crate) fn open_message(&mut self, uid: u32) -> Option<LocalFlags> {
        self.open_message_as(uid, true)
    }

    /// Shows message `uid` of the shown folder in the reading pane WITHOUT marking it read: what
    /// the phone's Preview does while the list scrolls under it (a message is read by a tap).
    pub(crate) fn peek_message(&mut self, uid: u32) {
        let _ = self.open_message_as(uid, false);
    }

    /// [`Self::open_message`] / [`Self::peek_message`]: `mark_read` says whether the message is
    /// marked read.
    fn open_message_as(&mut self, uid: u32, mark_read: bool) -> Option<LocalFlags> {
        self.peeked = true;
        let folder = self.folder.clone()?;
        let entry = self.entries.iter().find(|e| e.uid == uid).cloned()?;
        let store = self.message_store(&folder);
        // An Azlin account's big message Send/Receive left in the drive: downloaded first
        // (`fetch_if_needed`), shown once it is here.
        let fetching = store
            .as_ref()
            .is_some_and(|store| azlin_sync::needs_fetch(store, &entry));
        let bytes = match &store {
            _ if fetching => Err(String::new()),
            Some(store) => store.get(&entry.path).map_err(|e| e.to_string()),
            None => Err(t("azmail-error-no-account")),
        };
        let (view, error, inline) = match &bytes {
            Ok(bytes) => match message::parse_view(bytes) {
                Some(view) => (Some(view.settled(entry.vouch.as_ref())), String::new(), message::inline_pictures(bytes)),
                None => (None, t("azmail-error-not-mail"), Vec::new()),
            },
            Err(_) if fetching => (
                None,
                t_args(
                    "azmail-downloading",
                    &[(
                        "size",
                        Arg::from(azul_appkit::l10n::decimal(
                            azul::file::DiskSpace::format_bytes(entry.size).as_str(),
                        )),
                    )],
                ),
                Vec::new(),
            ),
            Err(e) => (
                None,
                t_args(
                    "azmail-error-read",
                    &[("path", Arg::from(entry.path.as_str())), ("why", Arg::from(e.as_str()))],
                ),
                Vec::new(),
            ),
        };
        println!("AZMAIL_OPEN {folder} {uid}");
        let was_read = self.flags.is_read(&entry);
        // The HTML part on its paper: the mail's own pictures shown, its web pictures off
        // until the reader asks for them.
        let options = html::PictureOptions {
            web: false,
            inline: pictures::content_ids(&inline),
            sheets: Vec::new(),
        };
        let sanitized = view
            .as_ref()
            .and_then(|v| v.html.as_deref())
            .map(|part| html::sanitize_mail(part, &options));
        // the page as it is shown is looked at too: no trick hides a link in it
        let pages: Vec<&str> = sanitized.iter().map(|page| page.xhtml.as_str()).collect();
        let look = bytes.as_ref().ok().and_then(|bytes| ui_fraud::look(self, &folder, bytes, phish::Shown { pages: &pages, ..Default::default() }));
        let unchecked = bytes.as_ref().map(|bytes| ui_fraud::unchecked(self, &folder, uid, bytes, ui_fraud::Inside::Nothing, look.as_ref())).unwrap_or_default();
        self.open = Some(OpenMessage {
            folder,
            entry,
            view,
            error,
            sanitized,
            pictures: false,
            inline,
            fetching,
            pictures_thread: None,
            budget: pictures::Budget::default(),
            sheets: Vec::new(),
            fonts_asked: Vec::new(),
            crypt: None,
            look,
            unchecked,
            codes: Vec::new(),
        });
        if was_read || !mark_read {
            return None;
        }
        self.flags.read.insert(uid, true);
        self.refresh_unread_count();
        Some(self.flags.clone())
    }

    /// The shown folder's unread count in the navigation pane, after a mark changed it (the
    /// Outbox's count is how many wait in it, not marks).
    pub(crate) fn refresh_unread_count(&mut self) {
        let unread = listing::unread_count(&self.entries, &self.flags);
        let (Some(index), Some(folder)) = (self.current, self.folder.clone()) else {
            return;
        };
        if folder == listing::OUTBOX_KEY {
            return;
        }
        if let Some(info) = self
            .folders
            .get_mut(index)
            .and_then(|list| list.iter_mut().find(|f| f.key == folder))
        {
            info.unread = unread;
        }
        if self.scope == 1 {
            self.rebuild_view();
        }
    }
}

/// A folder's index, by UID, as the window shows it; empty when there is none. A message another
/// program marked deleted and has not expunged is not in it while the mark is there
/// ([`azlin_sync::HIDDEN_FLAG`]: the line stays in the file, so the mark going brings the same line
/// back).
pub(crate) fn read_index(store: &MailStore, folder: &str) -> Vec<IndexEntry> {
    store
        .get(&store::index_key(folder))
        .map(|bytes| {
            store::index_from_jsonl(&String::from_utf8_lossy(&bytes))
                .into_iter()
                .filter(|entry| {
                    !entry
                        .flags
                        .iter()
                        .any(|flag| flag == azlin_sync::HIDDEN_FLAG)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A folder's local flags: none when there is no file - and ONLY then. A file that cannot be read,
/// or is none this AzMail reads, is an error: the marks it holds are not "no marks", and a save of
/// one mark made on that reading would replace them all (X-DELTA-APPS3-6; `azlin_sync` reads the
/// same file the same way).
pub(crate) fn read_flags(store: &MailStore, folder: &str) -> Result<LocalFlags, String> {
    let key = listing::flags_key(folder);
    match store.get(&key) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| LocalFlags::from_json(&text))
            .ok_or_else(|| format!("{key} is no marks file this AzMail reads")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LocalFlags::create()),
        Err(e) => Err(format!("{key}: {e}")),
    }
}

/// Writes the marks `flags` of the folder `folder` into its flags.json - MERGED into what the file
/// holds now, never over it: the file may hold marks made since the window read it (a thread's), and
/// a file that cannot be read stops the write (X-DELTA-APPS3-6).
///
/// # Errors
///
/// The sentence for a file that cannot be read, or written.
pub(crate) fn save_marks(
    store: &MailStore,
    folder: &str,
    flags: &LocalFlags,
) -> Result<(), String> {
    let mut current = read_flags(store, folder)?;
    current
        .read
        .extend(flags.read.iter().map(|(uid, on)| (*uid, *on)));
    current
        .flagged
        .extend(flags.flagged.iter().map(|(uid, on)| (*uid, *on)));
    store
        .put(&listing::flags_key(folder), current.to_json().as_bytes())
        .map_err(|e| e.to_string())
}

/// The synced folders of `store` with their unread counts.
fn folder_infos(store: &MailStore) -> Vec<FolderInfo> {
    store
        .folders()
        .into_iter()
        .map(|key| {
            let state = store
                .get(&store::state_key(&key))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| FolderState::from_json(&text));
            let entries = read_index(store, &key);
            // collapse-ok: an unread count to show; nothing is written on it (a window that cannot read
            // the marks says so when the folder is opened).
            let flags = read_flags(store, &key).unwrap_or_else(|_| LocalFlags::create());
            FolderInfo {
                display: state
                    .map(|s| s.display)
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| key.clone()),
                role: folders::Role::of_key(&key),
                unread: listing::unread_count(&entries, &flags),
                key,
            }
        })
        .collect()
}

/// Today in the local zone, as (year, month, day).
fn local_today() -> (u32, u32, u32) {
    use chrono::Datelike;
    let now = chrono::Local::now().date_naive();
    (now.year().max(0) as u32, now.month(), now.day())
}

/// The name servers this run asks instead of the usual ones: what `--dns-servers` says and no variable. They decide whether a mail
/// counts as signed by its sender's domain, so a server that somebody else named could make a forged mail look genuine.
fn dns_servers_of(args: &args::MailArgs) -> Option<String> {
    args.dns_servers.clone().filter(|servers| !servers.trim().is_empty())
}

/// The headless test password, if this is a headless run of a TEST build that has one.
pub(crate) fn test_secret() -> Option<Secret> {
    test_secret_in(cfg!(feature = "test-hooks"), &|name| {
        std::env::var(name).ok()
    })
}

/// [`test_secret`] for a build that has the test hooks (`hooks`) or not, in the environment `var`
/// reads. A shipped build (RF38: no test hooks) takes no password from the environment - not for
/// `AZ_BACKEND=headless`, a windowing choice, and not at all: it does not even read the variable.
fn test_secret_in(hooks: bool, var: &dyn Fn(&str) -> Option<String>) -> Option<Secret> {
    if !hooks {
        return None;
    }
    account::test_secret(
        var("AZ_BACKEND").as_deref(),
        var(account::TEST_PASSWORD_VAR).as_deref(),
    )
}

/// The headless test server's certificate, if this is a headless run of a TEST build that has one.
fn test_ca() -> Option<PathBuf> {
    test_ca_in(cfg!(feature = "test-hooks"), &|name| {
        std::env::var(name).ok()
    })
}

/// [`test_ca`] for a build that has the test hooks (`hooks`) or not, in the environment `var`
/// reads. A shipped build trusts no certificate named by its environment: that would let a
/// variable make the IMAP connection of a user's mail accept a stranger's server.
fn test_ca_in(hooks: bool, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if !hooks || var("AZ_BACKEND").as_deref() != Some("headless") {
        return None;
    }
    var(account::TEST_CA_VAR)
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
}

/// Which servers the pictures, fonts and style sheets of a mail are fetched from: those of the public internet. The sender wrote the
/// addresses, and `http://192.168.1.1/restart` would send the reader's computer to the router in the reader's home.
pub(crate) fn picture_reach() -> azul::http::HttpReach {
    picture_reach_in(cfg!(feature = "test-hooks"), azul_appkit::headless::is_headless())
}

/// [`picture_reach`] for a build that has the test hooks (`hooks`) or not, and a run without a window (`headless`) or with one: a
/// headless run of a TEST build also takes pictures from this computer, where the web server of the test stands.
fn picture_reach_in(hooks: bool, headless: bool) -> azul::http::HttpReach {
    use azul::http::HttpReach;
    if hooks && headless {
        HttpReach::Anywhere
    } else {
        HttpReach::PublicInternet
    }
}

/// A new id for what leaves the process (a file name in the data tree, the S3 bucket later):
/// azul's mint seeded from the OS (`Uuid::v4` is the same sequence in every run).
pub(crate) fn new_id() -> String {
    azul::uuid::Uuid::from_seed(azul_storage::ids::random_seed())
        .as_str()
        .to_string()
}

pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Runs `f` on the app's state with a clone of the app's `RefAny` (for threads and callback
/// data); `None` when `data` is not the app.
pub(crate) fn with_app<R>(data: &mut RefAny, f: impl FnOnce(&mut MailApp, RefAny) -> R) -> Option<R> {
    let app = data.clone();
    let mut guard = data.downcast_mut::<MailApp>()?;
    Some(f(&mut guard, app))
}

// ==== The keyring ====

/// A keyring answer, by name (never with the secret).
fn keyring_outcome(result: &KeyringResult) -> &'static str {
    match result {
        KeyringResult::Stored => "stored",
        KeyringResult::Retrieved(_) => "retrieved",
        KeyringResult::Deleted => "deleted",
        KeyringResult::NotFound => "not found",
        KeyringResult::Denied => "denied",
        KeyringResult::Unavailable => "unavailable",
        KeyringResult::Error => "error",
        KeyringResult::Cancelled => "cancelled",
        KeyringResult::Failed => "failed",
        KeyringResult::LockedOut => "locked out",
        KeyringResult::NotEnrolled => "not enrolled",
        KeyringResult::Invalidated => "invalidated",
        KeyringResult::WouldPrompt => "needs the user",
    }
}

/// A keyring answer in the window's language ("not found": "nicht gefunden").
fn outcome_text(outcome: &str) -> String {
    azul_appkit::l10n::app_word("AzMail", &format!("keyring-{}", outcome.replace(' ', "-")), outcome)
}

/// The answer to the awaited keyring operation. It comes to a window that is open: the engine hands the threads of a
/// window that closes to one that stays.
extern "C" fn on_keyring_answer(mut data: RefAny, mut answer: RefAny, mut info: CallbackInfo) -> Update {
    let Some(result) = answer.downcast_ref::<keyring_call::Answer>().map(|answer| answer.0.clone()) else {
        return Update::DoNothing;
    };
    let outcome = keyring_outcome(&result);
    println!("AZMAIL_KEYRING {outcome}");
    with_app(&mut data, |s, app| {
        match (s.keyring.take(), result) {
            (None, _) => return Update::DoNothing,
            (Some(KeyringOp::Store), KeyringResult::Stored) => {
                s.notice = t("azmail-keyring-password-saved");
            }
            (Some(KeyringOp::Store), _) => {
                s.notice = t_args(
                    "azmail-keyring-password-not-saved",
                    &[("outcome", Arg::from(outcome_text(outcome)))],
                );
            }
            (Some(KeyringOp::Get { account }), KeyringResult::Retrieved(secret)) => {
                s.secrets
                    .insert(account.clone(), Secret::new(secret.as_str().to_string()));
                s.notice.clear();
                start_sync_for(s, &mut info, app.clone(), &account);
            }
            (Some(KeyringOp::Get { account }), _) => {
                let key = if s.accounts.iter().any(|a| a.id == account && a.is_azlin()) {
                    "azmail-keyring-enter-token"
                } else {
                    "azmail-keyring-enter-password"
                };
                let why = t_args(key, &[("outcome", Arg::from(outcome_text(outcome)))]);
                s.sync = SyncState::Failed(why.clone());
                s.pass_ended(account.clone());
                ui_account::open_settings_with_error(s, &account, why);
            }
            (Some(KeyringOp::StoreDkim), KeyringResult::Stored) => {
                s.notice = t("azmail-keyring-dkim-saved");
            }
            (Some(KeyringOp::StoreDkim), _) => {
                s.notice = t_args(
                    "azmail-keyring-dkim-not-saved",
                    &[("outcome", Arg::from(outcome_text(outcome)))],
                );
            }
            (Some(KeyringOp::GetDkim { account }), KeyringResult::Retrieved(secret)) => {
                s.dkim_keys
                    .insert(account.clone(), Some(Secret::new(secret.as_str().to_string())));
                start_sync_for(s, &mut info, app.clone(), &account);
            }
            (Some(KeyringOp::StoreRelay), KeyringResult::Stored) => {
                s.notice = t("azmail-keyring-relay-saved");
            }
            (Some(KeyringOp::StoreRelay), _) => {
                s.notice = t_args(
                    "azmail-keyring-relay-not-saved",
                    &[("outcome", Arg::from(outcome_text(outcome)))],
                );
            }
            (Some(KeyringOp::GetRelay { account }), KeyringResult::Retrieved(secret)) => {
                s.relay_keys
                    .insert(account.clone(), Some(Secret::new(secret.as_str().to_string())));
                start_sync_for(s, &mut info, app.clone(), &account);
            }
            (Some(KeyringOp::GetRelay { account }), _) => {
                // Asked once per run: mail waits in the Outbox until a key is typed under Account Settings.
                s.relay_keys.insert(account.clone(), None);
                let server = send::SendSettings::load(&s.root, &account).azlin_submission;
                s.notice = t_args(
                    if server { "azmail-keyring-no-server-password" } else { "azmail-keyring-no-relay" },
                    &[("outcome", Arg::from(outcome_text(outcome)))],
                );
                start_sync_for(s, &mut info, app.clone(), &account);
            }
            (Some(KeyringOp::GetMigrate { account }), KeyringResult::Retrieved(secret)) => {
                s.secrets
                    .insert(account.clone(), Secret::new(secret.as_str().to_string()));
                ui_migrate::key_arrived(s, &mut info, app.clone());
            }
            (Some(KeyringOp::GetMigrate { account }), _) => {
                ui_migrate::key_missing(s, &account, &outcome_text(outcome));
            }
            (Some(KeyringOp::GetBridge), KeyringResult::Retrieved(secret)) => {
                ui_bridge::copy_password(s, &mut info, secret.as_str());
            }
            (Some(KeyringOp::GetBridge), _) => {
                ui_bridge::password_missing(s, &outcome_text(outcome));
            }
            (Some(KeyringOp::GetDkim { account }), _) => {
                // Asked once per run: signed mail waits in the Outbox until a new key is made.
                s.dkim_keys.insert(account.clone(), None);
                s.notice = t_args(
                    "azmail-keyring-no-dkim",
                    &[("outcome", Arg::from(outcome_text(outcome)))],
                );
                start_sync_for(s, &mut info, app.clone(), &account);
            }
        }
        keyring_next(s, &mut info, &app);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// Whether Send / Receive of `account` has to read the keyring before it can start: the account has no
/// secret in memory yet (typed, read before, or the headless test password). The window's own timer
/// leaves such an account alone until the person opened the keyring. An account on Azlin servers has no secret here: its
/// device reads its keys out of the keyring itself.
pub(crate) fn needs_keyring_read(s: &MailApp, account: &Account) -> bool {
    if account.is_on_servers() {
        return !s.keyrings.gate().is_open();
    }
    !s.secrets.contains_key(&account.id) && (account.is_azlin() || test_secret().is_none())
}

/// Whether a mail of `account_id` cannot leave before the keyring is read: a secret its way out needs is
/// not in memory (the start reads none). Send / Receive reads them.
pub(crate) fn send_needs_keyring(s: &MailApp, account_id: &str) -> bool {
    let Some(account) = s.accounts.iter().find(|a| a.id == account_id) else {
        return false;
    };
    let sending = send::SendSettings::load(&s.root, account_id);
    let signs = sending.dkim.as_ref().is_some_and(|dkim| dkim.key_file.is_none());
    let relays = matches!(sending.route, send::SendRoute::Relay { .. }) || sending.azlin_submission;
    needs_keyring_read(s, account)
        || (signs && !s.dkim_keys.contains_key(account_id))
        || (relays && !s.relay_keys.contains_key(account_id))
}

/// Whether the keychain has not been asked yet and an account waits for it: the status bar says so until the
/// first Send / Receive (the start asks the keychain nothing). The sample account has no password to wait for.
pub(crate) fn keys_waiting(s: &MailApp) -> bool {
    let waits = |account: &Account| account.id != sample::SAMPLE_EMAIL && needs_keyring_read(s, account);
    !s.keyrings.gate().is_open() && s.accounts.iter().any(waits)
}

/// Asks the keyring now, or after the call in flight (azul keeps only the last answer, so
/// the calls go one at a time; [`on_keyring_answer`] starts the next).
pub(crate) fn ask_keyring(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, call: KeyringCall) {
    s.keyring_queue.push_back(call);
    keyring_next(s, info, app);
}

/// Starts the next queued keyring call when none is in flight.
fn keyring_next(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) {
    if s.keyring.is_some() {
        return;
    }
    let Some(call) = s.keyring_queue.pop_front() else {
        return;
    };
    // Every call of the window is the person's: it opens the gate. The drive token the sync thread's keyring
    // rotates is the one read here.
    s.keyrings.gate().open(call.op.why());
    let op = call.secret.map_or(keyring_call::Op::Get, |secret| keyring_call::Op::Store(azul_storage::secret::SecretText::new(secret.expose().to_string())));
    keyring_call::call(info, app.clone(), s.keyrings.user(), &call.key, op, on_keyring_answer);
    s.keyring = Some(call.op);
}

/// Which secret of an account a keyring read is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// The sign-in secret.
    SignIn,
    /// The DKIM private key.
    Dkim,
    /// The key of the relay service.
    Relay,
}

/// Whether a keyring read of the `wanted` secret of `account` is in flight or queued.
fn keyring_reading(s: &MailApp, account: &str, wanted: Wanted) -> bool {
    let reads = |op: &KeyringOp| match op {
        KeyringOp::Get { account: a } => wanted == Wanted::SignIn && a == account,
        KeyringOp::GetDkim { account: a } => wanted == Wanted::Dkim && a == account,
        KeyringOp::GetRelay { account: a } => wanted == Wanted::Relay && a == account,
        _ => false,
    };
    s.keyring.as_ref().is_some_and(&reads) || s.keyring_queue.iter().any(|c| reads(&c.op))
}

/// Puts `secret` for `account` into the OS keyring (an IMAP account's password or token) and
/// keeps it in memory for this run. An Azlin account's session goes into the keyring from the
/// next Send / Receive's thread, under the account's lock (`sessions_to_store`).
pub(crate) fn remember_secret(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, account: &Account, secret: Secret) {
    if account.is_azlin() {
        s.sessions_to_store.insert(account.id.clone());
        s.secrets.insert(account.id.clone(), secret);
        return;
    }
    ask_keyring(
        s,
        info,
        app,
        KeyringCall {
            op: KeyringOp::Store,
            key: account::secret_keyring_key(account),
            secret: Some(secret.clone()),
        },
    );
    s.secrets.insert(account.id.clone(), secret);
}

/// Puts a new DKIM private key for `account_id` into the OS keyring and keeps it in memory for
/// this run.
pub(crate) fn remember_dkim_key(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, account_id: &str, key: Secret) {
    ask_keyring(
        s,
        info,
        app,
        KeyringCall {
            op: KeyringOp::StoreDkim,
            key: send::dkim_keyring_key(account_id),
            secret: Some(key.clone()),
        },
    );
    s.dkim_keys.insert(account_id.to_string(), Some(key));
}

/// Puts the key of `account_id`'s relay service into the OS keyring and keeps it in memory for this run.
pub(crate) fn remember_relay_key(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, account_id: &str, key: Secret) {
    ask_keyring(
        s,
        info,
        app,
        KeyringCall {
            op: KeyringOp::StoreRelay,
            key: send::relay_keyring_key(account_id),
            secret: Some(key.clone()),
        },
    );
    s.relay_keys.insert(account_id.to_string(), Some(key));
}

// ==== Send / Receive: on an azul Thread, progress back through write-backs ====

/// Starts Send / Receive for the current account: with its secret the sync thread; without one
/// a keyring read whose answer starts it (`on_keyring_answer`).
pub(crate) fn start_sync(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if let Some(id) = s.current_account().map(|account| account.id.clone()) {
        start_sync_for(s, info, app, &id);
    }
}

/// Starts Send / Receive for the account `account_id` (the clock's turn of an account, or the
/// keyring's answer for the account that asked): [`start_sync`] for any account, not the shown one.
pub(crate) fn start_sync_for(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, account_id: &str) {
    if matches!(s.sync, SyncState::Running { .. }) {
        return;
    }
    // A copy of mail from one account into another owns their folders until it ends.
    if ui_migrate::busy(s) {
        s.sync = SyncState::Waiting(t("azmail-migrate-busy"));
        return;
    }
    let Some(account) = s.accounts.iter().find(|a| a.id == account_id).cloned() else {
        return;
    };
    // It has no secret that is read here, and the thread of the sync opens its device with the person's keyring.
    if account.is_on_servers() {
        s.keyrings.gate().open("open the mailbox of an account");
        s.secrets.entry(account.id.clone()).or_insert_with(|| Secret::new(String::new()));
    }
    // The headless test password is an IMAP account's: an Azlin account's secret is its
    // session (the rotating drive token), never a fixed one.
    let secret = s
        .secrets
        .get(&account.id)
        .cloned()
        .or_else(|| (!account.is_azlin()).then(test_secret).flatten());
    let Some(secret) = secret else {
        if !keyring_reading(s, &account.id, Wanted::SignIn) {
            ask_keyring(
                s,
                info,
                &app,
                KeyringCall {
                    op: KeyringOp::Get {
                        account: account.id.clone(),
                    },
                    key: account::secret_keyring_key(&account),
                    secret: None,
                },
            );
        }
        s.sync = SyncState::Waiting(t(if account.is_azlin() {
            "azmail-reading-token"
        } else {
            "azmail-reading-password"
        }));
        return;
    };
    // An account that signs its mail (client-side DKIM) needs its key for the Outbox: read
    // once per run, after the password.
    let sending = send::SendSettings::load(&s.root, &account.id);
    let signs_from_keyring = sending.dkim.as_ref().is_some_and(|dkim| dkim.key_file.is_none());
    if signs_from_keyring && !s.dkim_keys.contains_key(&account.id) {
        if !keyring_reading(s, &account.id, Wanted::Dkim) {
            ask_keyring(
                s,
                info,
                &app,
                KeyringCall {
                    op: KeyringOp::GetDkim {
                        account: account.id.clone(),
                    },
                    key: send::dkim_keyring_key(&account.id),
                    secret: None,
                },
            );
        }
        s.sync = SyncState::Waiting(t("azmail-reading-dkim"));
        return;
    }
    // An account that sends through a relay service needs the service's key: read once per run too.
    // An Azlin account that sends through its mail server (mode B) needs the mailbox password, kept the same way.
    let needs_relay_key = matches!(sending.route, send::SendRoute::Relay { .. }) || sending.azlin_submission;
    if needs_relay_key && !s.relay_keys.contains_key(&account.id) {
        if !keyring_reading(s, &account.id, Wanted::Relay) {
            ask_keyring(
                s,
                info,
                &app,
                KeyringCall {
                    op: KeyringOp::GetRelay {
                        account: account.id.clone(),
                    },
                    key: send::relay_keyring_key(&account.id),
                    secret: None,
                },
            );
        }
        s.sync = SyncState::Waiting(t(if sending.azlin_submission {
            "azmail-reading-server-password"
        } else {
            "azmail-reading-relay"
        }));
        return;
    }
    let dkim_key = s.dkim_keys.get(&account.id).cloned().flatten();
    let relay_key = s.relay_keys.get(&account.id).cloned().flatten();
    // A session the user just gave: this thread keeps it before it spends its token.
    let store_first = s.sessions_to_store.remove(&account.id);
    let read_apps = s.apps_read.get(&account.id).is_none_or(|at| at.elapsed() >= APPS_EVERY);
    let mail_root = account::mail_root(&s.root, &account);
    println!("AZMAIL_SYNC_START {}", mail_root.path().display());
    let thread = ThreadId::unique();
    s.sync = SyncState::Running {
        thread,
        status: if account.is_azlin() {
            t("azmail-connecting-azlin")
        } else {
            t_args("azmail-connecting", &[("server", Arg::from(account.imap.host.as_str()))])
        },
        percent: 0.0,
    };
    // The provider the person allowed for sorting mail, if any: read here, the worker uses it.
    let ai = azul_appkit::ai_remote::chosen_of(&s.kit, azul_localai::remote_settings::Use::Mail);
    // The models folder of this computer, read here too: the worker loads the model it finds there when no provider is allowed.
    let models = azul_appkit::ai_page::models_root_of(&s.kit);
    let ai_power = azul_appkit::ai_page::settings_of_ref(&s.kit);
    // They wait in the window until the report says what became of them: a pass that fails loses none.
    let apps_for_team: Vec<_> = s.apps_for_team.iter().filter(|app| app.account == account.id && app.goes()).cloned().collect();
    let init = SyncInit {
        thread,
        account,
        secret,
        mail_root,
        azmail_root: s.root.clone(),
        extra_ca: test_ca(),
        dkim_key,
        relay_key,
        endpoints: s.endpoints.clone(),
        keyring: s.shared_keyring.clone(),
        mailboxes: s.mailboxes.clone(),
        background: s.keyrings.background(),
        store_first,
        window: s.window,
        categorize: s.show_chips,
        // one that could not be read is no contact that is gone
        contacts: s.contacts.complete.then(|| ui_fraud::contacts(s).into_iter().map(|(_, address)| address).collect()),
        tls_memory: s.tls_memory.clone(),
        app_folders: s.app_folders(),
        app_ids: s.app_ids.clone(),
        read_apps: read_apps || !apps_for_team.is_empty(),
        apps_for_team,
    };
    info.add_thread(thread, Thread::create(RefAny::new(SyncJob { init, ai, models, ai_power, kept: s.kept_kev.clone() }), app, sync_thread));
}

/// Stops a running Send / Receive: the thread sees TerminateThread between batches, writes what
/// it has and stops. Send / Receive is free at once; the stopped thread's last report only
/// shows what it wrote (`on_sync_event`).
pub(crate) fn stop_sync(s: &mut MailApp, info: &mut CallbackInfo) {
    if let Some(thread) = s.sync.cancel() {
        info.stop_thread(thread);
        println!("AZMAIL_SYNC_STOPPED");
    }
}

/// What the sync thread is handed: the job, the provider the person allowed for sorting mail (`None`: the models on this device), and
/// the models folder of this computer (where the models on this device are).
struct SyncJob {
    init: SyncInit,
    ai: Option<azul_localai::remote::Remote>,
    models: PathBuf,
    /// Whether the model waits for the charger.
    ai_power: azul_localai::page::Settings,
    kept: KeptKev,
}

/// The place of the model that sorts mail.
pub(crate) type KeptKev = azul_localai::keep::Kept<azul_localai::local::LocalKev>;

/// How often the drive of an Azlin account is asked for the app IDs the admin set.
const APPS_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

/// What the sync thread starts with.
#[derive(Clone)]
struct SyncInit {
    /// The Thread this sync runs on: every report names it, so the window knows a stopped
    /// sync's late report from the running one's.
    thread: ThreadId,
    account: Account,
    secret: Secret,
    mail_root: DriveFolder,
    /// The AzMail folder (for the outbox).
    azmail_root: DriveFolder,
    extra_ca: Option<PathBuf>,
    /// The DKIM private key the Outbox's mail is signed with, when the account signs.
    dkim_key: Option<Secret>,
    /// The key of the account's relay service, when it sends through one.
    relay_key: Option<Secret>,
    /// Where the Azlin services are (an Azlin account's token server and S3 override).
    endpoints: azlin::Endpoints,
    /// The keyring and the locks an Azlin account's session is refreshed under.
    keyring: azcloud_kit::SharedKeyring,
    /// The open mailboxes of the accounts on Azlin servers.
    mailboxes: space_mail::Mailboxes,
    /// The keyring of what the pass does by itself (the sorting with a provider's key): it never asks.
    background: std::sync::Arc<dyn azul_storage::keyring::KeyringStore>,
    /// An Azlin account's `secret` is new (typed, a new drive's): kept in the keyring first.
    store_first: bool,
    /// How much of a folder the first Send/Receive downloads.
    window: Option<sync::Window>,
    /// The Inbox is given its categories after the sync (the chips are on).
    categorize: bool,
    /// The addresses of the contacts, for the memory of bank accounts; `None` when they were not read.
    contacts: Option<Vec<String>>,
    /// The key exchange memory of the app's mail connections.
    tls_memory: azmail_core::tls::TlsMemory,
    /// Where the OAuth app IDs are: the folders of the Azlin accounts, and what the person pasted.
    app_folders: Vec<PathBuf>,
    app_ids: migrate::AppIds,
    /// The app IDs of the account's drive are read again ([`APPS_EVERY`]).
    read_apps: bool,
    /// An app ID for everybody of the account's drive.
    apps_for_team: Vec<migrate::ForTeam>,
}

/// What the thread reports.
#[derive(Clone)]
enum SyncEvent {
    Progress(Progress),
    /// An Azlin account switched sessions: signed in at its token server (the rotated drive
    /// token, the new credentials - in the keyring already, written under the account's lock,
    /// unless `unsaved` says why not) or read another AzMail's newer one from the keyring. For
    /// memory, before anything else happens.
    Session {
        secret: Secret,
        unsaved: Option<String>,
    },
    /// The sync's result, and what the outbox retry did (sent, still queued, failed).
    /// The report is boxed: it is large, and the other events are small.
    Finished(Result<Box<SyncReport>, SyncError>, (usize, usize, usize)),
    /// An Azlin account's drive status said a ban (ban contract v1), or none: before the
    /// outbox and the folders.
    Ban(Option<azcloud_kit::Ban>),
    /// The drive names a mail server for this mailbox, and the account now reads its mail from the drive and sends through
    /// the server's submission (mode B, `server_settings`). The account is saved already: this is for memory.
    Server(Box<account::Account>),
    /// The drive's file gives this mailbox a login that is not its address: the account keeps sending from this computer.
    ServerLogin(String),
    /// The drive's file names a server outside the account's domain: the account keeps sending from this computer.
    ServerElsewhere(String),
    /// The pass over the bank accounts in the new mail ended: before the last word.
    BankAccounts(fraud_run::Pass),
    /// The drive names a mail server for this mailbox, and the account could not be saved with it; why.
    ServerNotSaved(String),
}

struct SyncMessage {
    /// The Thread the report comes from (`SyncState::runs_on`).
    thread: ThreadId,
    account: String,
    event: SyncEvent,
}

/// Runs Send / Receive: the IMAP sync, then the outbox's queued mail - or, for an Azlin
/// account, the outbox first (the copies it files in Sent go into the drive with this
/// Send/Receive), then the drive's folders. The connections block here, never in a callback.
extern "C" fn sync_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some((job, ai, models, ai_power, kept)) = init
        .downcast_ref::<SyncJob>()
        .map(|job| (SyncInit::clone(&job.init), job.ai.clone(), job.models.clone(), job.ai_power, job.kept.clone()))
    else {
        return;
    };
    // A panic in Send / Receive (a build that unwinds) is a plain failure, not a Send / Receive that never
    // ends: the window waits for this thread's last word.
    let (outcome, results) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| if job.account.is_azlin() {
        // The local copy is this Thread's until the folders are synced.
        let _cache = azlin_sync::lock_cache();
        // A banned drive (ban contract v1) sends nothing: its Outbox waits, the window says why.
        let ban = azlin_ban(&job);
        let banned = ban.is_some();
        post(&mut sender, job.thread, &job.account.id, SyncEvent::Ban(ban));
        let results = if banned {
            Vec::new()
        } else {
            retry_outboxes(&job)
        };
        (run_azlin_sync(&job, &mut sender, &mut receiver), results)
    } else {
        // An OAuth account's access token that runs out is renewed before the sign-in.
        match renew_oauth(&job, &mut sender) {
            Ok(job) => {
                let outcome = run_sync(&job, ai.as_ref(), &models, (ai_power, &kept), &mut sender, &mut receiver);
                (outcome, retry_outboxes(&job))
            }
            Err(why) => (Err(why), Vec::new()),
        }
    }))
    .unwrap_or_else(|_| {
        (
            Err(SyncError::Protocol(String::from("AzMail stopped Send/Receive unexpectedly; run it again"))),
            Vec::new(),
        )
    });
    let outbox = outbox_counts(&results, &outboxes_left(&job.azmail_root, &job.account.id));
    if job.categorize && outcome.is_ok() {
        // The chips count what the pass writes. A panic in it must not keep the window waiting for the last word.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| categorize_inbox(&job))).is_err() {
            eprintln!("[azmail] the pass over the categories of {} stopped unexpectedly", job.account.id);
        }
    }
    if outcome.is_ok() && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look_at_senders(&job))).is_err() {
        eprintln!("[azmail] the look at the senders of {} stopped unexpectedly", job.account.id);
    }
    if outcome.is_ok() {
        let pass = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look_at_bank_accounts(&job)))
            .unwrap_or_else(|_| fraud_run::Pass::NotRun(fraud_run::NotRun::Failed(t("azmail-fraud-stopped"))));
        match &pass {
            fraud_run::Pass::Done(passed) => println!("AZMAIL_BANK_ACCOUNTS_DONE read={} marked={}", passed.read, passed.marked),
            fraud_run::Pass::NotRun(why) => eprintln!("[azmail] the bank accounts in the mail of {} could not be looked at: {why}", job.account.id),
        }
        post(&mut sender, job.thread, &job.account.id, SyncEvent::BankAccounts(pass));
    }
    if let Ok(report) = &outcome {
        if let Some(file) = report.server.as_ref().filter(|_| job.account.is_azlin()) {
            adopt_server_settings(&job, file, &mut sender);
        }
    }
    post(
        &mut sender,
        job.thread,
        &job.account.id,
        SyncEvent::Finished(outcome.map(Box::new), outbox),
    );
}

/// Mode B: the drive names a mail server for this Azlin account's mailbox. The account's files say from now on that the mail
/// leaves through the server's submission ([`server_settings::adopt`]), and the window is told. Nothing is written when the
/// account is set up so already, when the file lists no such mailbox, or when the file says the mail is read from the server.
fn adopt_server_settings(job: &SyncInit, file: &server_settings::ServerSettings, sender: &mut ThreadSender) {
    let current = send::SendSettings::load(&job.azmail_root, &job.account.id);
    if current.unreadable.is_some() {
        // A sending file that cannot be read is never written over.
        return;
    }
    match server_settings::adopt(&job.account, &current, file) {
        server_settings::Adopted::Unchanged => {}
        server_settings::Adopted::LoginDiffers(login) => {
            post(sender, job.thread, &job.account.id, SyncEvent::ServerLogin(login));
        }
        server_settings::Adopted::ServerElsewhere(host) => {
            post(sender, job.thread, &job.account.id, SyncEvent::ServerElsewhere(host));
        }
        server_settings::Adopted::Changed(changed) => {
            let (account, settings) = *changed;
            if let Err(why) = forget_other_password(job.keyring.store_arc().as_ref(), &job.account, &account) {
                post(sender, job.thread, &job.account.id, SyncEvent::ServerNotSaved(why.to_string()));
                return;
            }
            let saved = account::save(&job.azmail_root, &account)
                .and_then(|_| settings.save(&job.azmail_root, &account.id));
            match saved {
                Ok(_) => {
                    post(sender, job.thread, &job.account.id, SyncEvent::Server(Box::new(account)));
                }
                Err(e) => {
                    post(sender, job.thread, &job.account.id, SyncEvent::ServerNotSaved(e.to_string()));
                }
            }
        }
    }
}

/// Whether the mail of `now` leaves through another server than that of `before`. A password that was typed for one server goes to no other one:
/// the window names the new server, and the person types the password when she knows it.
fn is_other_server(before: &Account, now: &Account) -> bool {
    !before.smtp.host.eq_ignore_ascii_case(&now.smtp.host)
}

/// Deletes the password for sending when the account has another server from now on. The Bridge reads the same one.
///
/// # Errors
///
/// The keychain does not delete it. Then the account keeps the server that it has.
fn forget_other_password(
    keyring: &dyn azul_storage::keyring::KeyringStore,
    before: &Account,
    now: &Account,
) -> Result<(), azul_storage::keyring::KeyringError> {
    if is_other_server(before, now) {
        keyring.delete(&send::relay_keyring_key(&now.id))?;
    }
    Ok(())
}

/// The network Android is on, for a question to the system's DNS; the other systems need none.
pub(crate) fn network_in_use() -> Option<vouch::Network> {
    vouch::Network::from_handle(azul::sensor::NetworkState::android_handle())
}

/// After a Send / Receive: whether the domains of the new mails' senders stand behind them ([`vouch_run`]).
fn look_at_senders(job: &SyncInit) {
    let store = MailStore::new(job.mail_root.clone());
    match vouch_run::after_sync(&job.azmail_root, &job.account, &store, now_unix(), &mut vouch::Dns::new(network_in_use())) {
        Ok(looked) => println!("AZMAIL_SENDERS_DONE {looked}"),
        Err(e) => eprintln!("[azmail] the senders of {} could not be looked at: {e}", job.account.id),
    }
}

/// After a Send / Receive: which bank accounts the senders of the new mail wrote, and whether one is new ([`fraud_run`]). The
/// keyring is the one of work that runs by itself: it never asks.
fn look_at_bank_accounts(job: &SyncInit) -> fraud_run::Pass {
    let store = MailStore::new(job.mail_root.clone());
    fraud_run::after_sync(&job.azmail_root, &job.account.id, &store, job.contacts.as_deref(), &*job.background, now_unix())
}

/// After a Send / Receive: every message of the Inbox that has no category gets one ([`categorize::categorize_folder`]).
/// What cannot be done is said on the console; the chips count what is there.
fn categorize_inbox(job: &SyncInit) {
    let learned = match categorize::read_learned(&job.azmail_root, &job.account.id) {
        Ok(learned) => learned,
        Err(why) => {
            eprintln!("[azmail] the senders' categories of {} cannot be used: {why}", job.account.id);
            return;
        }
    };
    match categorize::categorize_folder(&MailStore::new(job.mail_root.clone()), chips::FOLDER, &learned) {
        Ok(report) => println!(
            "AZMAIL_CATEGORIZE_DONE written={} known={} failed={}",
            report.written.len(),
            report.known,
            report.failed.len()
        ),
        Err(e) => eprintln!("[azmail] the categories of {} could not be written: {e}", job.account.id),
    }
}

/// An OAuth account whose access token runs out (`oauth::Grant::needs_refresh`): a new one from
/// its provider, renewed under the account's keyring lock (another AzMail's newer one is taken
/// instead) and handed to the window - the keyring has it already. Every other account, and a
/// pasted token, as it is.
fn renew_oauth(job: &SyncInit, sender: &mut ThreadSender) -> Result<SyncInit, SyncError> {
    if job.account.auth != account::AuthKind::Xoauth2 {
        return Ok(job.clone());
    }
    let Some(mut grant) = oauth::Grant::parse(job.secret.expose()) else {
        return Ok(job.clone());
    };
    let now = now_unix();
    match migrate::with_app_id(&grant, &job.app_folders, &job.app_ids) {
        Ok(Some(full)) => grant = full,
        Ok(None) => {}
        // The access token still opens the mailbox: said once it does not.
        Err(missing) => {
            eprintln!("[azmail] the sign-in of {} cannot be renewed: {missing:?}", job.account.id);
            if grant.expires_at != 0 && now >= grant.expires_at {
                return Err(SyncError::Refused(
                    azul_appkit::l10n::Phrase::new("azmail-app-id-missing").arg("provider", missing.provider.name()),
                ));
            }
        }
    }
    if !grant.needs_refresh(now) {
        return Ok(job.clone());
    }
    let transport = AzulTransport::foreign(USER_AGENT);
    let key = account::secret_keyring_key(&job.account);
    let (fresh, adopted) =
        oauth::refresh_shared(&transport, &job.keyring, &key, &grant, now).map_err(SyncError::Auth)?;
    let secret = Secret::new(fresh.to_secret());
    post(
        sender,
        job.thread,
        &job.account.id,
        SyncEvent::Session {
            secret: secret.clone(),
            unsaved: None,
        },
    );
    if !adopted {
        println!("AZMAIL_OAUTH_RENEWED {}", job.account.id);
    }
    let mut renewed = job.clone();
    renewed.secret = secret;
    Ok(renewed)
}

/// An Azlin account's ban, as its token server says it now (asked with the newest drive token,
/// under the account's lock); `None` for a drive in good standing - or when it could not be
/// asked (the drive's own refusals tell then).
fn azlin_ban(job: &SyncInit) -> Option<azcloud_kit::Ban> {
    // An account on Azlin servers has no token server. Its servers refuse the calls themselves.
    let link = job.account.azlin.as_ref().filter(|_| !job.account.is_on_servers())?;
    let url = job.endpoints.token_url_for(&link.token_url)?;
    let transport = AzulTransport::azlin(USER_AGENT);
    let server = azlin::TokenServer::new(&url, &transport).ok()?;
    let session = azlin::AzlinSession::from_secret(job.secret.expose(), &link.drive_id);
    let key = account::azlin_keyring_key(&job.account.id);
    azlin::status_shared(&server, &job.keyring, &key, &session)
        .ok()?
        .ban
}

/// "Send" of Send / Receive: whatever waits in the account's Outbox gets another try, and the
/// mail written before there was an account (Local Folders' Outbox) goes out with every
/// Send / Receive too.
fn retry_outboxes(job: &SyncInit) -> Vec<(String, send::SendStatus)> {
    let mut settings = send::SendSettings::load(&job.azmail_root, &job.account.id);
    settings.dkim_key = job.dkim_key.clone();
    settings.relay_secret = job.relay_key.clone();
    // Submission signs in with the secret the sync signed in with - an IMAP account's: an
    // Azlin account's secret opens its drive, it is no password of a mail server.
    // Mode B signs in with the mailbox password (kept like a relay's key): never with the drive's session.
    settings.sign_in = if settings.azlin_submission {
        job.relay_key.clone()
    } else {
        (!job.account.is_azlin()).then(|| job.secret.clone())
    };
    settings.trusted_roots = Some(azul_appkit::ui::trusted_roots_pem());
    settings.tls_memory = job.tls_memory.clone();
    settings.network = network_in_use();
    settings.jmap = Some(sources::jmap_link());
    let mut results = send::retry_outbox(&job.azmail_root, &job.account.id, &settings, false);
    results.extend(retry_local_outbox(&job.azmail_root, &job.tls_memory));
    results
}

/// Tells the window how the sync goes; `false` when the window asked the Thread to stop.
fn report_progress(
    sender: &mut ThreadSender,
    receiver: &mut ThreadReceiver,
    thread: ThreadId,
    account: &str,
    progress: Progress,
) -> bool {
    let delivered = post(sender, thread, account, SyncEvent::Progress(progress));
    let mut stop = false;
    while let OptionThreadSendMsg::Some(message) = receiver.recv() {
        if matches!(message, ThreadSendMsg::TerminateThread) {
            stop = true;
        }
    }
    delivered && !stop
}

/// The token server's refusal as the sync's: a refused drive token (or a token server nobody
/// named) opens Account Settings with why.
fn azlin_error(e: azlin::TokenError) -> SyncError {
    match e {
        azlin::TokenError::Connect(why) => SyncError::Connect(why),
        azlin::TokenError::Protocol(why) => SyncError::Protocol(why),
        e @ (azlin::TokenError::Refused { .. } | azlin::TokenError::Busy { .. }) => {
            SyncError::Protocol(e.to_string())
        }
        e @ (azlin::TokenError::SignIn(_) | azlin::TokenError::Config(_)) => {
            SyncError::Auth(e.to_string())
        }
    }
}

/// New credentials at the account's token server - under the account's lock, spending only the
/// newest drive token ([`azlin::refresh_shared`]: another AzMail on this account may have
/// refreshed, and its session is taken from the keyring then; `refused` is the access key the
/// drive refused). The new session is in the keyring already (written before the lock was let
/// go); it goes to the window at once, for memory.
fn refresh_session(
    job: &SyncInit,
    link: &account::AzlinLink,
    session: &azlin::AzlinSession,
    refused: Option<&str>,
    transport: &AzulTransport,
    sender: &mut ThreadSender,
) -> Result<azlin::AzlinSession, SyncError> {
    let url = job.endpoints.token_url_for(&link.token_url).ok_or_else(|| {
        SyncError::Auth(account::FormError::NoTokenServer.to_string())
    })?;
    let server = azlin::TokenServer::new(&url, transport).map_err(azlin_error)?;
    let now = u64::try_from(now_unix()).unwrap_or(0);
    let refreshed = azlin::refresh_shared(
        &server,
        &job.keyring,
        &account::azlin_keyring_key(&job.account.id),
        session,
        refused,
        now,
    )
    .map_err(azlin_error)?;
    post(
        sender,
        job.thread,
        &job.account.id,
        SyncEvent::Session {
            secret: Secret::new(refreshed.session.to_secret()),
            unsaved: refreshed.saved.err(),
        },
    );
    if !refreshed.adopted {
        println!("AZMAIL_AZLIN_SIGNED_IN {}", refreshed.session.drive_id);
    }
    Ok(refreshed.session)
}

/// What the token server says NOW of the drive's newest restore announcement (the session's own
/// is the last sign-in's, hours old): asked, once per Send/Receive and only when some folder has
/// mail the drive no longer lists, before that mail is let go of (X-DELTA-APPS3-2). An error is
/// an unknown: that mail stays.
fn azlin_restore_now(
    job: &SyncInit,
    session: &azlin::AzlinSession,
    transport: &dyn azul_storage::Transport,
) -> Result<Option<azul_storage::restore::RestoreNotice>, SyncError> {
    let link = job
        .account
        .azlin
        .as_ref()
        .ok_or_else(|| SyncError::Protocol(String::from("not an Azlin account")))?;
    let url = job
        .endpoints
        .token_url_for(&link.token_url)
        .ok_or_else(|| SyncError::Auth(account::FormError::NoTokenServer.to_string()))?;
    let server = azlin::TokenServer::new(&url, transport).map_err(azlin_error)?;
    azlin::restore_shared(
        &server,
        &job.keyring,
        &account::azlin_keyring_key(&job.account.id),
        session,
    )
    .map_err(azlin_error)
}

/// One sync of the drive with `session`'s credentials at `now`: the two things that need the network - the
/// drive's incoming mail filed, the drive opened - handed to [`sync_drive_over`], which is the sync.
fn sync_drive(
    job: &SyncInit,
    session: &azlin::AzlinSession,
    transport: &AzulTransport,
    now: i64,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let mut report = sync_drive_over(
        job,
        session,
        transport,
        now,
        progress,
        || {
            mail_drive::receive_drops(
                session,
                job.endpoints.s3_url.as_deref(),
                Box::new(transport.clone()),
                job.keyring.store(),
            )
        },
        || {
            mail_drive::open(
                session,
                job.endpoints.s3_url.as_deref(),
                Box::new(transport.clone()),
                job.keyring.store_arc(),
            )
        },
    )?;
    for app in &job.apps_for_team {
        let there = std::cell::RefCell::new(None);
        let put = migrate::app_file(app.provider, &app.id).and_then(|bytes| {
            let (endpoint, transport) = (job.endpoints.s3_url.as_deref(), Box::new(transport.clone()));
            // The same ID stays too: the file can say more than the ID.
            let keep = |file: &[u8]| {
                there.replace(migrate::app_id_in(file, app.provider));
                !app.replace && there.borrow().is_some()
            };
            mail_drive::write_settings_file(session, endpoint, transport, &app.provider.file(), &bytes, &keep).map_err(|e| e.to_string())
        });
        let shared = match (put, there.take()) {
            (Err(why), _) => migrate::Shared::Failed(why),
            (Ok(mail_drive::SettingsPut::Kept), Some(id)) if id != app.id => migrate::Shared::Other(id),
            (Ok(_), _) => migrate::Shared::There,
        };
        report.apps_shared.push((app.clone(), shared));
    }
    // The team's OAuth app IDs, for every account on this computer. A drive that cannot be asked keeps the copy.
    let folder = account::account_dir(&job.azmail_root, &job.account.id);
    let providers = [migrate::Provider::Google, migrate::Provider::Microsoft];
    report.apps_read = job.read_apps;
    for provider in providers.into_iter().filter(|_| job.read_apps) {
        let read = mail_drive::read_settings_file(
            session,
            job.endpoints.s3_url.as_deref(),
            Box::new(transport.clone()),
            &provider.file(),
        );
        let kept = read.and_then(|file| {
            migrate::mirror_app(&folder.path(), provider, file.as_deref()).map_err(|e| e.to_string())
        });
        if let Err(why) = kept {
            eprintln!("[azmail] the app ID of {} was not read: {why}", provider.word());
            report.apps_read = false;
        }
    }
    // The mail server the drive names, when it names one (mode B): what the account does with it is decided at the end of the pass.
    azlin_sync::note_server_file(
        &mut report,
        mail_drive::read_server_settings(session, job.endpoints.s3_url.as_deref(), Box::new(transport.clone())),
    );
    Ok(report)
}

/// The sync of an Azlin account's drive over what files its incoming mail (`receive`) and what opens it
/// (`open`): the part of [`sync_drive`] that decides, so that a test enters it with a drive of its own - and
/// with the drops of a drive whose drop key this computer's key does not open (X-DELTA-KEYS5-4: the line that
/// joins the wait of the drops to the report was entered by no test, and without it the user is never told that
/// mail waits). An encrypted drive's incoming mail comes first: its drops into the folders the sync reads. A drop
/// key this computer's key does not open (a key change of its own that stopped, a key that is an old one, a
/// damaged file) is no error of the drive: the mail waits where it is, the sync goes on and says so
/// ([`mail_drive::DropsWait`]).
fn sync_drive_over(
    job: &SyncInit,
    session: &azlin::AzlinSession,
    transport: &dyn azul_storage::Transport,
    now: i64,
    progress: &mut dyn FnMut(Progress) -> bool,
    receive: impl FnOnce() -> Result<mail_drive::Filed, azul_storage::DriveError>,
    open: impl FnOnce() -> Result<std::sync::Arc<dyn Drive>, azul_storage::DriveError>,
) -> Result<SyncReport, SyncError> {
    let filed = receive().map_err(azlin_sync::drive_error)?;
    let drive = open().map_err(azlin_sync::drive_error)?;
    let mut report = sync_opened(job, session, drive.as_ref(), transport, now, progress)?;
    report.drops_waiting = filed.waiting;
    Ok(report)
}

/// The sync of the folders of an Azlin account's mailbox against the drive that is open - the one place
/// [`azlin_sync::sync_session`] is called from, so that a test enters the sync of the app with a drive of its own
/// and a token server of its own. The token server is asked what it says NOW about a restore when mail the drive no
/// longer lists is about to go ([`azlin_restore_now`]), and no test reached the line that hands the sync that
/// asker: an asker that said "none" (`&|| Ok(None)`), or a failed ask taken for "none", left every other test green
/// while the sync decided by the snapshot of the last sign-in alone (X-DELTA-APPS4-2 of X-DELTA-APPS3-2).
fn sync_opened(
    job: &SyncInit,
    session: &azlin::AzlinSession,
    drive: &dyn Drive,
    transport: &dyn azul_storage::Transport,
    now: i64,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    // The drive's restore announcement is the session's (a re-sign-in may bring a newer one); the
    // token server is asked again when mail the drive no longer lists is about to go.
    azlin_sync::sync_session(
        drive,
        &MailStore::new(job.mail_root.clone()),
        session,
        now,
        &|| azlin_restore_now(job, session, transport),
        progress,
    )
}

/// An Azlin account's Receive: signs in at the token server when the drive's credentials run
/// out, then syncs the drive's folders (`azlin_sync`); a drive that refuses credentials that
/// looked good (a clock off, keys revoked) gets one fresh sign-in.
fn run_azlin_sync(
    job: &SyncInit,
    sender: &mut ThreadSender,
    receiver: &mut ThreadReceiver,
) -> Result<SyncReport, SyncError> {
    let Some(link) = job.account.azlin.as_ref() else {
        return Err(SyncError::Protocol(String::from("not an Azlin account")));
    };
    if job.account.is_on_servers() {
        let place = space_mail::Place::of(&job.azmail_root, &job.account.id, job.keyring.store_arc());
        let store = MailStore::new(job.mail_root.clone());
        return space_mail::sync(&job.mailboxes, &place, &job.account.email, &store, now_unix(), &mut |p| {
            report_progress(sender, receiver, job.thread, &job.account.id, p)
        });
    }
    let transport = AzulTransport::azlin(USER_AGENT);
    let now = now_unix();
    let mut session = azlin::AzlinSession::from_secret(job.secret.expose(), &link.drive_id);
    if job.store_first {
        // What the user just gave replaces what the keyring had, before its token is spent.
        let key = account::azlin_keyring_key(&job.account.id);
        if let Err(why) = azlin::store_shared(&job.keyring, &key, &session) {
            post(
                sender,
                job.thread,
                &job.account.id,
                SyncEvent::Session {
                    secret: job.secret.clone(),
                    unsaved: Some(why),
                },
            );
        }
    }
    let mut refreshed = false;
    if session.needs_refresh(u64::try_from(now).unwrap_or(0)) {
        session = refresh_session(job, link, &session, None, &transport, sender)?;
        refreshed = true;
    }
    let account = job.account.id.clone();
    let first = sync_drive(job, &session, &transport, now, &mut |p| {
        report_progress(sender, receiver, job.thread, &account, p)
    });
    match first {
        Err(SyncError::Auth(_)) if !refreshed => {
            let refused = session.access_key_id.clone();
            session = refresh_session(job, link, &session, Some(&refused), &transport, sender)?;
            sync_drive(job, &session, &transport, now, &mut |p| {
                report_progress(sender, receiver, job.thread, &account, p)
            })
        }
        other => other,
    }
}

fn run_sync(
    job: &SyncInit,
    ai: Option<&azul_localai::remote::Remote>,
    models: &Path,
    (ai_power, kept): (azul_localai::page::Settings, &KeptKev),
    sender: &mut ThreadSender,
    receiver: &mut ThreadReceiver,
) -> Result<SyncReport, SyncError> {
    let store = MailStore::new(job.mail_root.clone());
    let now = now_unix();
    let mut source = sources::open(
        &job.account,
        &job.secret,
        Some(&azul_appkit::ui::trusted_roots_pem()),
        job.extra_ca.as_deref(),
        store.clone(),
        now,
        &job.tls_memory,
    )?;
    let options = SyncOptions {
        now,
        window: job.window,
        ..SyncOptions::default()
    };
    let account = job.account.id.clone();
    let mut on_progress = |progress: Progress| -> bool {
        let delivered = post(sender, job.thread, &account, SyncEvent::Progress(progress));
        let mut stop = false;
        while let OptionThreadSendMsg::Some(message) = receiver.recv() {
            if matches!(message, ThreadSendMsg::TerminateThread) {
                stop = true;
            }
        }
        delivered && !stop
    };
    let rules = rules_run::read_rules(&job.azmail_root, &job.account.id);
    let mut report = sources::sync(&mut *source, &job.account, &store, &options, &rules, &mut on_progress)?;
    // The rules go to the server as a Sieve script, so that it files new mail itself from now on.
    if let Ok(set) = &rules {
        let roots = azul_appkit::ui::trusted_roots_pem();
        let target = sieve_run::Target {
            account: &job.account,
            secret: &job.secret,
            roots: Some(&roots),
            extra_ca: job.extra_ca.as_deref(),
            port: sieve_run::PORT,
            transport: sources::jmap_transport(),
        };
        match sieve_run::after_sync(&target, &store, set) {
            Ok(outcome) => report.sieve = Some(outcome),
            Err(why) => report.sieve_problem = Some(why),
        }
    }
    // The sorting (File > Options > On-device AI, `ai-rules.json`): the words decide at once, and a model only for what the words
    // cannot decide. The model is the provider the person allowed for sorting mail (their own key; the text of a mail goes there),
    // else the Kev model on this device, loaded when the first question reaches it. Without one, a rule that needs a model makes no
    // verdict and the mail stays where it is.
    match ai_run::read_rules(&job.azmail_root, &job.account.id) {
        Ok((ai_rules, _notes)) if !ai_rules.is_empty() => {
            let limits = azul_localai::limits::Limits::DEFAULT;
            if let Some(remote) = ai {
                sort_with_provider(&mut report, &store, &ai_rules, remote, job.background.as_ref(), &limits);
            } else {
                let power = azul::sensor::BatteryState::query();
                sort_with_local(&mut report, &store, &ai_rules, models, &limits, ai_power.waits(power.present, power.charging), kept);
            }
        }
        Ok(_) => {}
        Err(why) => report.ai_problem = Some(why),
    }
    Ok(report)
}

/// The sorting pass with the Kev model of this device (`models` is the models folder): the words decide first, and the model answers
/// what they cannot, loaded when the first question reaches it and kept for the next pass (`kept`, the idle time of the settings). With
/// no Kev model installed only the words decide. With `waits` (the battery) the pass stops at the first mail that needs the model and says
/// nothing: what the words decided before it is kept, and the next pass goes on at that mail. A model or a runtime that cannot be loaded
/// stops the pass the same way, and its sentence is kept in `report.ai_problem`.
fn sort_with_local(
    report: &mut SyncReport,
    store: &MailStore,
    rules: &[azul_localai::sorter::Rule],
    models: &Path,
    limits: &azul_localai::limits::Limits,
    waits: bool,
    kept: &KeptKev,
) {
    let models = azul_localai::store::ModelStore::at(models);
    if waits && azul_localai::local::LocalKev::of(&models).is_some() {
        // (Stopped is the stop that was asked for; anything else is a fault of the mail folder)
        match ai_run::after_sync(store, rules, Some(&mut NotNow), limits, &|| false) {
            Ok(outcome) => report.ai = Some(outcome),
            Err(SyncError::Stopped) => {}
            Err(why) => report.ai_problem = Some(why.to_string()),
        }
        return;
    }
    if kept.is_busy() {
        // the pass of a Send / Receive that was stopped still sorts: this one's mail is new to the next
        return;
    }
    kept.with(
        &azul_localai::keep::now_ms,
        |kev| kev.fits(&models),
        || azul_localai::local::LocalKev::of(&models),
        |kev| sort_with_kev(report, store, rules, kev, limits),
        azul_localai::local::LocalKev::is_good,
    );
    // The only Kev file here is the ONNX one of the catalog: say why the words decide alone.
    if report.ai_problem.is_none() {
        report.ai_problem = azul_localai::local::kev_onnx_only(&models).map(str::to_string);
    }
}

/// [`sort_with_local`] with the model in hand, or with none.
fn sort_with_kev(
    report: &mut SyncReport,
    store: &MailStore,
    rules: &[azul_localai::sorter::Rule],
    mut kev: Option<&mut azul_localai::local::LocalKev>,
    limits: &azul_localai::limits::Limits,
) {
    let classifier = kev.as_deref_mut().map(|kev| kev as &mut dyn azul_localai::ask::Classifier);
    match ai_run::after_sync(store, rules, classifier, limits, &|| false) {
        Ok(outcome) => report.ai = Some(outcome),
        Err(why) => {
            report.ai_problem = Some(kev.as_ref().and_then(|k| k.problem()).map_or_else(|| why.to_string(), str::to_string));
            report.ai_problem_said = kev.as_ref().and_then(|k| k.said()).cloned();
        }
    }
}

/// In the place of the model while the device runs on its battery: no question is answered now.
struct NotNow;

impl azul_localai::ask::Classifier for NotNow {
    fn version(&self) -> &str {
        azul_localai::catalog::KEV_0_6B_GGUF.version
    }

    fn ask(&mut self, _text: &str, _questions: &[&str], _cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, azul_localai::ask::AiError> {
        Err(azul_localai::ask::AiError::Cancelled)
    }
}

/// The sorting pass with the provider the person allowed. The key is read from the keyring here, in the background (the system never
/// asks the person in a sync). What went wrong is kept in `report.ai_remote` as an error, which the window says in its language.
fn sort_with_provider(
    report: &mut SyncReport,
    store: &MailStore,
    rules: &[azul_localai::sorter::Rule],
    remote: &azul_localai::remote::Remote,
    keyring: &dyn azul_storage::keyring::KeyringStore,
    limits: &azul_localai::limits::Limits,
) {
    // the question about a fraud is answered on this computer or not at all
    let rules: Vec<azul_localai::sorter::Rule> = rules.iter().filter(|rule| rule.builtin != Some(azul_localai::sorter::Builtin::Fraud)).cloned().collect();
    let run = azul_appkit::ai_remote::with_engine(remote, keyring, |mut engine| {
        let result = ai_run::after_sync(store, &rules, Some(&mut engine), limits, &|| false);
        (result, engine.requests_sent(), engine.last_error())
    });
    let mut said = ai_run::AiRemote { provider: remote.name.clone(), ..ai_run::AiRemote::default() };
    match run {
        Ok((result, sent, last_error)) => {
            said.sent = sent;
            match result {
                Ok(outcome) => report.ai = Some(outcome),
                // The provider stopped the pass: its error is said in the person's language; any other reason is the console's.
                Err(why) => match last_error {
                    Some(error) => said.problem = Some(error),
                    None => report.ai_problem = Some(why.to_string()),
                },
            }
        }
        Err(error) => said.problem = Some(error),
    }
    report.ai_remote = Some(said);
}

fn post(sender: &mut ThreadSender, thread: ThreadId, account: &str, event: SyncEvent) -> bool {
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(SyncMessage {
            thread,
            account: account.to_string(),
            event,
        }),
        callback: WriteBackCallback {
            cb: on_sync_event,
            ctx: OptionRefAny::None,
        },
    }))
}

/// A report from the sync thread, on the UI thread.
extern "C" fn on_sync_event(mut app: RefAny, mut payload: RefAny, mut info: CallbackInfo) -> Update {
    let Some((thread, account, event)) = payload
        .downcast_ref::<SyncMessage>()
        .map(|m| (m.thread, m.account.clone(), m.event.clone()))
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<MailApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let running_this = s.sync.runs_on(thread);
    match event {
        SyncEvent::Finished(..) if !running_this => {
            // A cancelled sync's last report: the folders show what it wrote before it
            // stopped, the status bar keeps what the window's Send / Receive says now.
            println!("AZMAIL_SYNC_STOPPED_DONE");
            s.reload_folders();
            s.reload_messages();
        }
        SyncEvent::Session { secret, unsaved } => {
            // The old drive token is dead: the new session replaces it in memory. The keyring
            // has it already - the sync thread wrote it under the account's lock; a write from
            // here could put it back over another AzMail's newer one.
            s.secrets.insert(account, secret);
            let Some(why) = unsaved else {
                return Update::DoNothing;
            };
            s.notice = t_args("azmail-token-not-saved", &[("why", Arg::from(why))]);
        }
        SyncEvent::Progress(progress) => {
            if !running_this {
                return Update::DoNothing;
            }
            if let SyncState::Running {
                status, percent, ..
            } = &mut s.sync
            {
                match progress {
                    Progress::Folder {
                        index,
                        count,
                        display,
                    } => {
                        *status = t_args(
                            "azmail-receiving-folder",
                            &[
                                ("folder", Arg::from(display.as_str())),
                                ("index", Arg::from(index + 1)),
                                ("count", Arg::from(count)),
                            ],
                        );
                        *percent = 0.0;
                    }
                    Progress::Messages {
                        display,
                        done,
                        total,
                    } => {
                        *status = t_args(
                            "azmail-receiving-messages",
                            &[
                                ("folder", Arg::from(display.as_str())),
                                ("done", Arg::from(done)),
                                ("total", Arg::from(total)),
                            ],
                        );
                        *percent = if total == 0 {
                            100.0
                        } else {
                            done as f32 * 100.0 / total as f32
                        };
                    }
                }
            }
        }
        SyncEvent::Finished(Ok(report), counts) => {
            // new mail was sent, new marks were made
            ui_fraud::forget(s);
            ui_fraud::look_again(s);
            println!(
                "AZMAIL_SYNC_DONE fetched={} reused={} folders={} pushed={} removed={}",
                report.fetched(),
                report.reused(),
                report.folders.len(),
                report.pushed(),
                report.removed()
            );
            for (app, shared) in &report.apps_shared {
                migrate::answered(&mut s.apps_for_team, app, shared);
                let provider = Arg::from(app.provider.name());
                s.notice = match shared {
                    migrate::Shared::There => t_args("azmail-app-id-shared", &[("provider", provider)]),
                    migrate::Shared::Other(id) => t_args("azmail-app-id-other", &[("provider", provider), ("id", Arg::from(id.as_str()))]),
                    migrate::Shared::Failed(why) => t_args("azmail-app-id-not-shared", &[("why", Arg::from(why.as_str()))]),
                };
            }
            if report.apps_read {
                s.apps_read.insert(account.clone(), std::time::Instant::now());
            }
            eprintln!(
                "[azmail] synced {} folder(s): {} new message(s)",
                report.folders.len(),
                report.fetched()
            );
            if let Some(rules) = report.rules.as_ref().filter(|r| r.looked_at > 0) {
                println!(
                    "AZMAIL_RULES_DONE looked={} moved={} marked={} deleted={}",
                    rules.looked_at, rules.moved, rules.marked, rules.deleted
                );
                for note in &rules.notes {
                    eprintln!("[azmail] rules: {note}");
                }
            }
            if let Some(ai) = report.ai.as_ref().filter(|a| a.looked_at > 0) {
                println!(
                    "AZMAIL_AI_DONE looked={} labelled={} categorised={} suggested={}",
                    ai.looked_at, ai.labelled, ai.categorised, ai.suggested
                );
            }
            // Mail the drive no longer lists that stays here (a restored drive lacks it, or the
            // token server could not be asked whether it was restored): the user is told.
            let imap = s.accounts.iter().any(|a| a.id == account && !a.is_azlin());
            let mut sentences = if imap {
                imap_actions::imap_sentences(&report)
            } else {
                azlin_sync::drive_sentences(&report)
            };
            sentences.extend(told::outbox(counts));
            let first = told::received(report.fetched(), &sentences);
            sentences.splice(0..0, first);
            s.sync = told::ended(&sentences);
            s.pass_ended(account.clone());
            s.reload_folders();
            s.reload_messages();
            announce::announce(s, &mut info, &handle, &account);
            ui_contacts::read_once(s, &mut info, handle.clone());
        }
        SyncEvent::Server(changed) => {
            let host = changed.smtp.host.clone();
            println!("AZMAIL_SERVER_MODE {} {host}", changed.id);
            if let Some(slot) = s.accounts.iter_mut().find(|a| a.id == changed.id) {
                if is_other_server(slot, &changed) {
                    // The keychain has it no more either ([`forget_other_password`]).
                    s.relay_keys.insert(changed.id.clone(), None);
                }
                *slot = Account::clone(&changed);
            }
            let has_password = s.relay_keys.get(&changed.id).is_some_and(Option::is_some);
            s.notice = t_args(
                if has_password { "azmail-server-mode-on" } else { "azmail-server-mode-password" },
                &[("host", Arg::from(host))],
            );
        }
        SyncEvent::ServerLogin(login) => {
            s.notice = t_args("azmail-server-login-differs", &[("login", Arg::from(login))]);
        }
        SyncEvent::ServerElsewhere(host) => {
            s.notice = t_args("azmail-server-elsewhere", &[("server", Arg::from(host))]);
        }
        SyncEvent::BankAccounts(pass) => {
            // the last word follows at once and looks at the open mail again
            s.bank_pass.insert(account, pass);
        }
        SyncEvent::ServerNotSaved(why) => {
            s.notice = t_args("azmail-server-not-saved", &[("why", Arg::from(why))]);
        }
        SyncEvent::Ban(ban) => {
            let now = u64::try_from(now_unix()).unwrap_or(0);
            match ban {
                Some(ban) => {
                    if ban.is_closed(now) {
                        println!("AZMAIL_CLOSED {account}");
                    } else {
                        println!("AZMAIL_BANNED {account} {}", ban.hours_left(now));
                    }
                    s.azlin_bans.insert(account, ban);
                }
                None => {
                    s.azlin_bans.remove(&account);
                }
            }
        }
        SyncEvent::Finished(Err(e), _) => {
            println!("AZMAIL_SYNC_FAILED {e}");
            eprintln!("[azmail] sync failed: {e}");
            if matches!(e, SyncError::Auth(_)) {
                // A wrong password in memory (or the keyring) would fail again: ask for it.
                s.secrets.remove(&account);
                ui_account::open_settings_with_error(
                    s,
                    &account,
                    t_args("azmail-sign-in-failed", &[("why", Arg::from(sync_error_text(&e)))]),
                );
            }
            // An Azlin drive whose host does not answer says so plainly (the host is public: no startup ping,
            // the connect says it).
            let host_down = matches!(e, SyncError::Connect(_)) && s.accounts.iter().any(|a| a.id == account && a.is_azlin());
            s.sync = SyncState::Failed(if host_down {
                t("azmail-error-host-unreachable")
            } else {
                t_args("azmail-send-receive-error", &[("why", Arg::from(sync_error_text(&e)))])
            });
            s.pass_ended(account);
            s.reload_folders();
            s.reload_messages();
        }
    }
    Update::RefreshDom
}

// ==== Send / Receive of Local Folders: the mail written without an account ====

fn everyone_has(entry: &send::OutboxEntry) -> bool {
    !entry.recipients.is_empty() && entry.recipients.iter().all(|r| r.state == send::RecipientProgress::Sent)
}

/// How many mails of an Outbox went out in a retry (`results`), and how many still wait or failed. A mail that this pass did not try is in no
/// result: its next try is later, it failed before, or the drive sends nothing. So what waits and what failed is counted in `left`, the
/// Outbox after the pass. A mail that everyone has, and only its copy is not in Sent, did not fail: the Outbox says what is missing.
fn outbox_counts(results: &[(String, send::SendStatus)], left: &[send::OutboxEntry]) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for entry in left {
        match entry.state {
            send::OutboxState::Queued => counts.1 += 1,
            send::OutboxState::Failed => counts.2 += usize::from(!everyone_has(entry)),
        }
    }
    for (id, status) in results {
        let is_left = left.iter().any(|entry| entry.id == *id);
        match status {
            send::SendStatus::Sent { .. } => counts.0 += 1,
            send::SendStatus::Queued { .. } => counts.1 += usize::from(!is_left),
            send::SendStatus::Undelivered(_) | send::SendStatus::Failed { .. } => counts.2 += usize::from(!is_left),
        }
    }
    counts
}

/// What is in the Outbox of the account and in the one of Local Folders: a pass tries both.
fn outboxes_left(root: &DriveFolder, account: &str) -> Vec<send::OutboxEntry> {
    let mut left = send::outbox_entries(root, account);
    left.extend(send::outbox_entries(root, account::LOCAL_ID));
    left
}

/// Every mail waiting in Local Folders' Outbox tried again, from this computer (their own
/// `sending.json`, else straight to the recipients' mail servers). Blocking: on a Thread.
fn retry_local_outbox(
    root: &DriveFolder,
    memory: &azmail_core::tls::TlsMemory,
) -> Vec<(String, send::SendStatus)> {
    let mut settings = send::SendSettings::load(root, account::LOCAL_ID);
    settings.trusted_roots = Some(azul_appkit::ui::trusted_roots_pem());
    settings.tls_memory = memory.clone();
    settings.network = network_in_use();
    send::retry_outbox(root, account::LOCAL_ID, &settings, true)
}

/// Send / Receive with Local Folders shown (or no account at all): what waits in their Outbox
/// goes out, on a Thread; with nothing waiting the status bar says so.
pub(crate) fn send_local_outbox(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if matches!(s.sync, SyncState::Running { .. }) {
        return;
    }
    if send::outbox_entries(&s.root, account::LOCAL_ID).is_empty() {
        s.notice = t(if s.accounts.is_empty() {
            "azmail-outbox-empty-no-account"
        } else {
            "azmail-outbox-empty-local"
        });
        return;
    }
    println!("AZMAIL_OUTBOX_START {}", account::LOCAL_ID);
    let thread = ThreadId::unique();
    s.sync = SyncState::Running {
        thread,
        status: t("azmail-sending-outbox"),
        percent: 0.0,
    };
    let job = LocalOutboxJob {
        root: s.root.clone(),
        tls_memory: s.tls_memory.clone(),
    };
    info.add_thread(thread, Thread::create(RefAny::new(job), app, local_outbox_thread));
}

/// Why Send/Receive stopped, in the window's language (the server's own words as they are).
pub(crate) fn sync_error_text(e: &SyncError) -> String {
    let said = |key: &str, detail: &str| t_args(key, &[("detail", Arg::from(detail))]);
    match e {
        SyncError::Connect(detail) => said("azmail-sync-connect", detail),
        SyncError::Auth(detail) => said("azmail-sync-auth", detail),
        SyncError::Protocol(detail) => said("azmail-sync-protocol", detail),
        SyncError::Storage(detail) => said("azmail-sync-storage", detail),
        SyncError::Stopped => t("azmail-sync-stopped"),
        SyncError::Refused(phrase) => azul_appkit::l10n::t_phrase(phrase),
    }
}

/// What the Local Folders' Outbox thread is given.
#[derive(Clone)]
struct LocalOutboxJob {
    root: DriveFolder,
    /// The key exchange memory of the app's mail connections.
    tls_memory: azmail_core::tls::TlsMemory,
}

/// What it did: sent, still waiting, failed.
#[derive(Clone, Copy)]
struct LocalOutboxDone {
    counts: (usize, usize, usize),
}

extern "C" fn local_outbox_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<LocalOutboxJob>()
        .map(|job| LocalOutboxJob::clone(&job))
    else {
        return;
    };
    let results = retry_local_outbox(&job.root, &job.tls_memory);
    let counts = outbox_counts(&results, &send::outbox_entries(&job.root, account::LOCAL_ID));
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(LocalOutboxDone { counts }),
        callback: WriteBackCallback {
            cb: on_local_outbox_done,
            ctx: OptionRefAny::None,
        },
    }));
}

/// Local Folders' Outbox was tried: the status bar says how it went, the folders show where
/// the mail is now (Sent Items, or still the Outbox).
extern "C" fn on_local_outbox_done(mut app: RefAny, mut payload: RefAny, _info: CallbackInfo) -> Update {
    let Some(counts) = payload
        .downcast_ref::<LocalOutboxDone>()
        .map(|done| done.counts)
    else {
        return Update::DoNothing;
    };
    let (sent, queued, failed) = counts;
    println!("AZMAIL_OUTBOX_DONE sent={sent} queued={queued} failed={failed}");
    with_app(&mut app, |s, _| {
        let told = told::outbox(counts).unwrap_or_else(|| told::Told::News(t("azmail-outbox-empty-local")));
        let text = told.to_string();
        s.sync = told::ended(&[told]);
        // The line of the sync has it already when mail did not go out; without an account that line says something else.
        let has_line = !s.accounts.is_empty() && matches!(s.sync, SyncState::Partly { .. });
        s.notice = if has_line { String::new() } else { text };
        s.reload_folders();
        s.reload_messages();
        Update::RefreshDomAllWindows
    })
    .unwrap_or(Update::DoNothing)
}

// ==== An Azlin account's drive: actions on an azul Thread ====

/// What a Thread needs to reach an Azlin account's drive: the account, its session (the
/// keyring's secret: the drive token and the S3 credentials), this run's endpoints and the
/// account's local copy.
#[derive(Clone)]
pub(crate) struct AzlinContext {
    pub(crate) account: Account,
    pub(crate) session: Secret,
    pub(crate) endpoints: azlin::Endpoints,
    pub(crate) store_root: DriveFolder,
    /// The person's keyring of the app, behind its gate: the drive's keys are read through it.
    pub(crate) keyring: std::sync::Arc<dyn azul_storage::keyring::KeyringStore>,
    /// Where an account on Azlin servers has its device, and the open mailboxes.
    pub(crate) place: space_mail::Place,
    pub(crate) mailboxes: space_mail::Mailboxes,
}

impl AzlinContext {
    /// The Azlin account `account_id`'s, once it has a session (the wizard's drive token, a
    /// Send/Receive's sign-in); `None` for an IMAP account.
    pub(crate) fn of(s: &MailApp, account_id: &str) -> Option<AzlinContext> {
        let account = s
            .accounts
            .iter()
            .find(|a| a.id == account_id && a.is_azlin())?
            .clone();
        let session = s.secrets.get(account_id)?.clone();
        Some(AzlinContext {
            store_root: account::mail_root(&s.root, &account),
            account,
            session,
            endpoints: s.endpoints.clone(),
            keyring: s.keyrings.user(),
            place: space_mail::Place::of(&s.root, account_id, s.keyrings.user()),
            mailboxes: s.mailboxes.clone(),
        })
    }

    /// The drive with the session's credentials. Never signs in - two Threads refreshing one
    /// drive token at once would make the token server revoke the device - so credentials that
    /// are missing or out of date are an error saying that Send/Receive signs in again.
    pub(crate) fn open_drive(&self) -> Result<std::sync::Arc<dyn Drive>, String> {
        if self.account.is_on_servers() {
            return self.mailboxes.files(&self.place).map_err(|e| e.to_string());
        }
        let drive_id = self
            .account
            .azlin
            .as_ref()
            .map(|link| link.drive_id.as_str())
            .unwrap_or_default();
        let session = azlin::AzlinSession::from_secret(self.session.expose(), drive_id);
        if !session.is_valid_at(azul_storage::time::now_unix()) {
            return Err(String::from("azmail-error-azlin-sign-in-old"));
        }
        mail_drive::open(
            &session,
            self.endpoints.s3_url.as_deref(),
            Box::new(AzulTransport::azlin(USER_AGENT)),
            self.keyring.clone(),
        )
        .map_err(|e| e.to_string())
    }
}

/// What an Azlin account's action does in the drive and in the local copy (`azlin_sync`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AzlinAction {
    /// The messages `uids` of the local folder `from` into the local folder `to`.
    Move {
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    /// The messages `uids` of the local folder `folder`, for good (Delete in Deleted Items).
    Delete { folder: String, uids: Vec<u32> },
    /// The marks made here in the local folder `folder`, written into the drive.
    PushMarks { folder: String },
    /// The message `uid` of the local folder `folder`, downloaded whole (it is being opened).
    Fetch { folder: String, uid: u32 },
}

impl AzlinAction {
    /// The action as scripts read it: `move inbox archive`, `delete trash`, `marks inbox`,
    /// `fetch inbox 3`.
    pub(crate) fn describe(&self) -> String {
        match self {
            AzlinAction::Move { from, to, .. } => format!("move {from} {to}"),
            AzlinAction::Delete { folder, .. } => format!("delete {folder}"),
            AzlinAction::PushMarks { folder } => format!("marks {folder}"),
            AzlinAction::Fetch { folder, uid } => format!("fetch {folder} {uid}"),
        }
    }
}

/// Runs `action` in the drive, then in the local copy. Blocking: on an azul Thread, with the
/// local copy locked by the caller (`azlin_sync::lock_cache`). `Ok`: how many messages moved,
/// went or were marked, the bytes of a download.
fn run_azlin_action(context: &AzlinContext, action: &AzlinAction) -> Result<u64, String> {
    let drive = context.open_drive()?;
    let store = MailStore::new(context.store_root.clone());
    let done = match action {
        AzlinAction::Move { from, uids, to } => {
            azlin_sync::move_messages(&drive, &store, from, uids, to).map(|n| n as u64)
        }
        AzlinAction::Delete { folder, uids } => {
            azlin_sync::delete_messages(&drive, &store, folder, uids).map(|n| n as u64)
        }
        AzlinAction::PushMarks { folder } => {
            azlin_sync::push_marks(&drive, &store, folder).map(|n| n as u64)
        }
        AzlinAction::Fetch { folder, uid } => azlin_sync::fetch_message(
            &drive,
            &store,
            folder,
            *uid,
            azlin_sync::AzlinOptions::default().chunk,
        ),
    };
    done.map_err(|e| e.to_string())
}

/// Runs `action` of the account shown on a Thread; `false` (and a line in the status bar) when
/// it is no Azlin account, or one that has not signed in yet.
pub(crate) fn spawn_azlin(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, action: AzlinAction) -> bool {
    let Some(id) = s
        .current_account()
        .filter(|a| a.is_azlin())
        .map(|a| a.id.clone())
    else {
        return false;
    };
    let Some(context) = AzlinContext::of(s, &id) else {
        s.notice = t("azmail-notice-send-receive-first");
        return false;
    };
    spawn_io(info, app, IoJob::Azlin { context, action });
    true
}

/// The message just opened is an Azlin account's that is still in the drive only (bigger than
/// what Send/Receive fetches): its download starts, the reading pane says so meanwhile.
pub(crate) fn fetch_if_needed(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let Some((folder, uid)) = s
        .open
        .as_ref()
        .filter(|open| open.fetching)
        .map(|open| (open.folder.clone(), open.entry.uid))
    else {
        return;
    };
    if !spawn_azlin(s, info, app, AzlinAction::Fetch { folder, uid }) {
        if let Some(open) = s.open.as_mut() {
            open.fetching = false;
            open.error = t("azmail-error-azlin-only");
        }
    }
}

// ==== An IMAP account's server: actions on an azul Thread ====

/// What a Thread needs to change an IMAP account's mail on its server: the account, its secret
/// and its local copy.
#[derive(Clone)]
pub(crate) struct ImapContext {
    pub(crate) account: Account,
    pub(crate) secret: Secret,
    pub(crate) extra_ca: Option<PathBuf>,
    pub(crate) store_root: DriveFolder,
    /// How much of a folder its first Send/Receive downloads (a folder an action looks at for the first time).
    pub(crate) window: Option<sync::Window>,
    /// The key exchange memory of the app's mail connections.
    pub(crate) tls_memory: azmail_core::tls::TlsMemory,
}

impl ImapContext {
    /// The IMAP account `account_id`'s, once its secret is in memory (Send / Receive reads it
    /// from the keyring); `None` for an Azlin account and for an account never signed in.
    pub(crate) fn of(s: &MailApp, account_id: &str) -> Option<ImapContext> {
        let account = s
            .accounts
            .iter()
            .find(|a| a.id == account_id && !a.is_azlin())?
            .clone();
        let secret = s.secrets.get(account_id).cloned().or_else(test_secret)?;
        Some(ImapContext {
            store_root: account::mail_root(&s.root, &account),
            account,
            secret,
            extra_ca: test_ca(),
            window: s.window,
            tls_memory: s.tls_memory.clone(),
        })
    }
}

/// Runs `action` on the account's server, then in the local copy. Blocking: on an azul Thread.
/// `Ok`: how many messages moved, went or were marked.
fn run_imap_action(context: &ImapContext, action: &ImapAction) -> Result<u64, SyncError> {
    imap_actions::guarded_action(|| run_imap_action_unguarded(context, action))
}

fn run_imap_action_unguarded(context: &ImapContext, action: &ImapAction) -> Result<u64, SyncError> {
    let store = MailStore::new(context.store_root.clone());
    let now = now_unix();
    let options = SyncOptions {
        now,
        window: context.window,
        ..SyncOptions::default()
    };
    let roots = azul_appkit::ui::trusted_roots_pem();
    sources::act(&context.account, &store, action, &options, &|| {
        sources::open(
            &context.account,
            &context.secret,
            Some(&roots),
            context.extra_ca.as_deref(),
            store.clone(),
            now,
            &context.tls_memory,
        )
    })
}

/// Runs `action` on the server of the IMAP account shown; `false` (and a line in the status bar)
/// when it is no IMAP account, has not signed in yet, or Send / Receive is running (both write
/// the same folders).
pub(crate) fn spawn_imap(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, action: ImapAction) -> bool {
    let Some(id) = s
        .current_account()
        .filter(|a| !a.is_azlin())
        .map(|a| a.id.clone())
    else {
        return false;
    };
    if matches!(s.sync, SyncState::Running { .. }) {
        s.notice = t("azmail-notice-sync-running");
        return false;
    }
    if ImapContext::of(s, &id).is_none() {
        s.notice = t("azmail-notice-imap-send-receive-first");
        return false;
    }
    spawn_imap_for(s, info, app, &id, action)
}

/// [`spawn_imap`] for the account `account_id` and without a word when it cannot: the clock's.
pub(crate) fn spawn_imap_for(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account_id: &str,
    action: ImapAction,
) -> bool {
    let Some(context) = ImapContext::of(s, account_id) else {
        return false;
    };
    s.clock.started(std::time::Instant::now());
    spawn_io(info, app, IoJob::Imap { context, action });
    true
}

// ==== Writing files: on an azul Thread, never in a callback ====

/// A write the UI asks for.
#[derive(Clone)]
pub(crate) enum IoJob {
    /// A new or edited account: `account.json` and SEND's `sending.json`.
    SaveAccount {
        root: DriveFolder,
        account: Account,
        settings: send::SendSettings,
        editing: bool,
    },
    /// A folder's read / flag marks; an Azlin account's are written into its drive right after.
    SaveFlags {
        store_root: DriveFolder,
        folder: String,
        flags: LocalFlags,
        azlin: Option<AzlinContext>,
    },
    /// An Azlin account's action, in the drive and here.
    Azlin {
        context: AzlinContext,
        action: AzlinAction,
    },
    /// An IMAP account's action, on its server and here.
    Imap {
        context: ImapContext,
        action: ImapAction,
    },
    /// The wizard's "Create drive": a drive at the token server `token_url`. `root` is the
    /// AzMail folder, where the marker of a recovery code that may not be shown is written first
    /// ([`pending_code`]).
    CreateDrive {
        token_url: String,
        name: String,
        root: DriveFolder,
        keyring: std::sync::Arc<dyn azul_storage::keyring::KeyringStore>,
    },
    /// The user said they saved the new drive's recovery code ("Code written down"): the marker that
    /// said it might not have been shown is taken away (X-DELTA-SYNC4-15).
    ClearPendingCode { root: DriveFolder },
    /// The account page has the new drive's recovery code: the marker says so and stays, for the
    /// next start to tell a code that was shown from one that never was (X-DELTA-APPS3-5).
    MarkCodeShown { root: DriveFolder, drive_id: String },
    /// This device wants to come into an account on Azlin servers: a code for it.
    SpaceBegin {
        account_id: String,
        mailboxes: space_mail::Mailboxes,
        place: space_mail::Place,
        if_closed: ui_space::IfClosed,
    },
    /// The line that the other computer of the account showed.
    SpaceHears {
        account_id: String,
        mailboxes: space_mail::Mailboxes,
        coming: std::sync::Arc<space_mail::Coming>,
        line: String,
    },
    /// The wizard asks which servers an address has (autoconfig, SRV; Mozilla's database when allowed).
    Discover { email: String, isp_database: bool },
    /// A new DKIM key for the account editor (making an RSA key takes a moment).
    DkimKey,
    /// The DKIM / DMARC / SPF records in DNS, for the account editor.
    DkimCheck {
        selector: String,
        domain: String,
        public_key: String,
    },
    /// File > Print: the message's PDF, as `key` in the AzMail folder (`exports/<name>.pdf`).
    SavePdf {
        root: DriveFolder,
        key: String,
        bytes: Vec<u8>,
    },
    /// File > Info > Rules: the account's `rules.json`.
    SaveRules {
        root: DriveFolder,
        account_id: String,
        json: String,
    },
    /// File > Options > On-device AI: the account's `ai-rules.json`.
    SaveAiRules {
        root: DriveFolder,
        account_id: String,
        json: String,
    },
    /// File > Info > Spam check: a second look at the account's Inbox and Junk folder.
    SpamLook { root: DriveFolder, account: Account, own: Vec<String>, contacts: Vec<(String, String)> },
    /// "Not Fraud", "Bank Account Is Correct": one more in the account's `fraud-answers.json`.
    SaveFraudAnswer { root: DriveFolder, account_id: String, answer: fraud_run::Answer },
    /// "Start a new list": the account's list of known bank accounts is put aside.
    NewBankList { root: DriveFolder, account_id: String },
    /// File > Info > Spam check: the account's `spam.json` (the senders the person decided about).
    /// File > Info > Restore Mail: the list, after putting `wanted` back.
    Held {
        mailbox: ui_held::Mailbox,
        wanted: Option<ui_held::Wanted>,
    },
    /// A signed or encrypted message is opened, or the keys of an account are worked on.
    Crypt { desk: crypt::Desk, job: ui_crypt::Job },
    SaveSpam {
        root: DriveFolder,
        account_id: String,
        json: String,
    },
    /// Home > Categorize: the messages `uids` of `folder` put in `category`.
    Categorize {
        root: DriveFolder,
        account: Account,
        folder: String,
        uids: Vec<u32>,
        category: categories::Category,
    },
}

/// What a write did.
#[derive(Clone)]
pub(crate) enum IoDone {
    AccountSaved {
        account: Account,
        path: PathBuf,
        editing: bool,
    },
    /// Why the account was not saved (said on the UI thread).
    AccountFailed(Text),
    FlagsSaved,
    Failed(Text),
    /// An Azlin account's action, and how it went.
    Azlin {
        action: AzlinAction,
        result: Result<u64, String>,
    },
    /// An IMAP account's action, and how it went.
    Imap {
        account_id: String,
        action: ImapAction,
        result: Result<u64, SyncError>,
    },
    /// The wizard's new drive (its session), or why there is none.
    /// The new drive's session, and its recovery code when it was encrypted as it was made.
    DriveCreated(Result<(azlin::AzlinSession, Option<String>), String>),
    /// The marker of a recovery code that may not have been shown is taken away (or why not).
    PendingCodeCleared(Result<(), String>),
    /// The marker of a recovery code now says the page showed it (or why not).
    PendingCodeMarked(Result<(), String>),
    /// The code of this device for an account on Azlin servers, or why there is none.
    SpaceBegun {
        account_id: String,
        result: Result<space_mail::Begun, ui_space::NotBegun>,
    },
    /// Whether the line brought this device into the account.
    SpaceHeard {
        account_id: String,
        result: Result<ui_space::Counts, ui_space::NotConnected>,
    },
    /// What discovery found for an address, if anything.
    Discovered {
        email: String,
        found: Option<azmail_core::autoconfig::Found>,
    },
    DkimKey(Result<dkim::KeyPair, String>),
    DkimChecked(dkim::DnsReport),
    /// The PDF of File > Print is written: its key and its file.
    PdfSaved {
        key: String,
        path: PathBuf,
    },
    /// The rules file of an account is written (or why not).
    RulesSaved {
        account_id: String,
        result: Result<(), String>,
    },
    /// The on-device sorting rules file of an account is written (or why not).
    AiRulesSaved {
        account_id: String,
        result: Result<(), String>,
    },
    /// What the spam check found in an account's mail.
    SpamLooked {
        account_id: String,
        found: spam_run::Looked,
    },
    /// The list of senders of an account is written (or why not).
    Held {
        account_id: String,
        answer: ui_held::Answer,
    },
    /// The Thread's answer to [`IoJob::Crypt`].
    Crypt { account_id: String, parcel: ui_crypt::Parcel },
    SpamSaved {
        account_id: String,
        result: Result<(), String>,
    },
    /// The answer about a fraud is written (or why not).
    FraudAnswerSaved { account_id: String, result: Result<(), String> },
    /// The list of known bank accounts was put aside, or why not.
    BankListAside { account_id: String, aside: fraud_run::Aside },
    /// A correction of a category is done (or why not).
    Categorized {
        account_id: String,
        folder: String,
        category: categories::Category,
        result: Result<categorize::Corrected, String>,
    },
}

/// Runs `job` on a thread of the window whose callback asks.
pub(crate) fn spawn_io(info: &mut CallbackInfo, app: RefAny, job: IoJob) {
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(job), app, io_thread));
}

extern "C" fn io_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<IoJob>().map(|job| IoJob::clone(&job)) else {
        return;
    };
    let done = match job {
        IoJob::SaveAccount {
            root,
            account,
            settings,
            editing,
        } => match account::save(&root, &account) {
            Ok(path) => match settings.save(&root, &account.id) {
                Ok(_) => IoDone::AccountSaved {
                    account,
                    path,
                    editing,
                },
                Err(e) => IoDone::AccountFailed(
                    Phrase::new("azmail-error-write-sending").arg("why", e.to_string()).into(),
                ),
            },
            Err(e) => IoDone::AccountFailed(
                Phrase::new("azmail-error-write-account").arg("why", e.to_string()).into(),
            ),
        },
        IoJob::SaveFlags {
            store_root,
            folder,
            flags,
            azlin,
        } => {
            // An Azlin account's local copy is one Thread's at a time.
            let _cache = azlin.as_ref().map(|_| azlin_sync::lock_cache());
            match save_marks(&MailStore::new(store_root), &folder, &flags) {
                Err(why) => IoDone::Failed(
                    Phrase::new("azmail-error-save-marks")
                        .arg("why", why)
                        .into(),
                ),
                Ok(()) => match azlin {
                    None => IoDone::FlagsSaved,
                    Some(context) => {
                        let action = AzlinAction::PushMarks { folder };
                        let result = run_azlin_action(&context, &action);
                        IoDone::Azlin { action, result }
                    }
                },
            }
        }
        IoJob::Azlin { context, action } => {
            let _cache = azlin_sync::lock_cache();
            let result = run_azlin_action(&context, &action);
            IoDone::Azlin { action, result }
        }
        IoJob::Imap { context, action } => {
            let result = run_imap_action(&context, &action);
            IoDone::Imap {
                account_id: context.account.id.clone(),
                action,
                result,
            }
        }
        IoJob::CreateDrive {
            token_url,
            name,
            root,
            keyring,
        } => {
            use azlin::CloudAccount;
            let transport = AzulTransport::azlin(USER_AGENT);
            let created = azlin::TokenServer::new(&token_url, &transport)
                .and_then(|server| server.create_drive(&name))
                .map_err(|e| e.to_string());
            // "We always encrypt": the keys as the drive is made - the drive key and this
            // computer's member key into the keyring AzDrive shares, the recovery wrap and the
            // member wrap into the bucket; the code goes to the page, shown once.
            let created = created.and_then(|session| {
                #[cfg(feature = "encryption")]
                {
                    // Record first, publish after (X-DELTA-KEYS2-4): the wrap that the code opens
                    // goes into the bucket, and a stop between that and the page leaves a drive whose
                    // code nobody saw. The marker says so at the next start (`pending_code`).
                    let made = (|| -> Result<String, String> {
                        let bucket = session
                            .open_bucket(None, Box::new(transport.clone()))
                            .map_err(|e| e.to_string())?;
                        let kdf = azul_storage::crypto::keys::RecoveryKdf::fresh()
                            .map_err(|e| e.to_string())?;
                        pending_code::encrypt_new_drive(
                            &root.path(),
                            &bucket,
                            keyring.as_ref(),
                            &session.drive_id,
                            kdf,
                        )
                    })();
                    made.map(|code| (session, Some(code)))
                }
                #[cfg(not(feature = "encryption"))]
                {
                    let _ = &root;
                    Ok((session, None))
                }
            });
            IoDone::DriveCreated(created)
        }
        IoJob::ClearPendingCode { root } => {
            IoDone::PendingCodeCleared(pending_code::clear(&root.path()))
        }
        IoJob::MarkCodeShown { root, drive_id } => {
            IoDone::PendingCodeMarked(pending_code::shown(&root.path(), &drive_id))
        }
        IoJob::SpaceBegin { account_id, mailboxes, place, if_closed } => {
            let result = space_mail::begin(&mailboxes, &place, if_closed);
            IoDone::SpaceBegun { account_id, result }
        }
        IoJob::SpaceHears { account_id, mailboxes, coming, line } => {
            let result = space_mail::hears(&mailboxes, &account_id, &coming, &line);
            IoDone::SpaceHeard { account_id, result }
        }
        IoJob::Discover { email, isp_database } => {
            let transport = AzulTransport::foreign(USER_AGENT);
            let options = azmail_core::autoconfig::Options { isp_database };
            let found = azmail_core::autoconfig::discover(&email, options, &transport, &dkim::own_dns(network_in_use()));
            IoDone::Discovered { email, found }
        }
        IoJob::DkimKey => IoDone::DkimKey(dkim::generate_key()),
        IoJob::DkimCheck {
            selector,
            domain,
            public_key,
        } => IoDone::DkimChecked(dkim::dns_report(&selector, &domain, &public_key)),
        IoJob::SavePdf { root, key, bytes } => {
            match MailStore::new(root.clone()).put(&key, &bytes) {
                Ok(()) => IoDone::PdfSaved {
                    path: key.split('/').fold(root.path(), |path, name| path.join(name)),
                    key,
                },
                Err(e) => IoDone::Failed(
                    Phrase::new("azmail-error-write")
                        .arg("key", key.as_str())
                        .arg("why", e.to_string())
                        .into(),
                ),
            }
        }
        IoJob::SaveRules {
            root,
            account_id,
            json,
        } => {
            let result = rules_run::write_rules(&root, &account_id, &json);
            IoDone::RulesSaved { account_id, result }
        }
        IoJob::SaveAiRules {
            root,
            account_id,
            json,
        } => {
            let result = ai_run::write_rules_json(&root, &account_id, &json);
            IoDone::AiRulesSaved { account_id, result }
        }
        IoJob::SaveFraudAnswer { root, account_id, answer } => {
            let result = fraud_run::Answers::save(&root, &account_id, answer);
            IoDone::FraudAnswerSaved { account_id, result }
        }
        IoJob::NewBankList { root, account_id } => {
            let aside = fraud_run::put_aside(&root, &account_id, now_unix());
            IoDone::BankListAside { account_id, aside }
        }
        IoJob::SpamLook { root, account, own, contacts } => {
            let found = spam_run::look(&root, &account, &own, &contacts);
            IoDone::SpamLooked {
                account_id: account.id,
                found,
            }
        }
        IoJob::Held { mailbox, wanted } => IoDone::Held {
            answer: ui_held::work(&mailbox, wanted.as_ref(), now_unix()),
            account_id: mailbox.id,
        },
        IoJob::Crypt { desk, job } => ui_crypt::io(&desk, &job),
        IoJob::SaveSpam {
            root,
            account_id,
            json,
        } => {
            let result = spam_run::write_learned(&root, &account_id, &json);
            IoDone::SpamSaved { account_id, result }
        }
        IoJob::Categorize {
            root,
            account,
            folder,
            uids,
            category,
        } => {
            let result = categorize::correct(&root, &account, &folder, &uids, category);
            IoDone::Categorized {
                account_id: account.id,
                folder,
                category,
                result,
            }
        }
    };
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(done),
        callback: WriteBackCallback {
            cb: on_io_done,
            ctx: OptionRefAny::None,
        },
    }));
}

/// The person's answer to the bar above the open mail: the bar is gone at once, the file is written on a Thread.
pub(crate) fn keep_fraud_answer(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, account_right: bool) {
    if let Some((account_id, answer)) = ui_fraud::answer(s, account_right) {
        spawn_io(info, app, IoJob::SaveFraudAnswer { root: s.root.clone(), account_id, answer });
    }
}

/// "Start a new list": the next Send / Receive makes one, out of the mail that is here.
pub(crate) fn start_new_bank_list(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if let Some(account_id) = s.current_account().map(|account| account.id.clone()) {
        spawn_io(info, app, IoJob::NewBankList { root: s.root.clone(), account_id });
    }
}

/// Saves the shown folder's marks (after a message was opened or flagged). The Outbox keeps
/// none: it is no folder of files.
pub(crate) fn save_flags(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, flags: LocalFlags) {
    let (Some(store), Some(folder)) = (s.store(), s.folder.clone()) else {
        return;
    };
    if folder == listing::OUTBOX_KEY {
        return;
    }
    // An IMAP account's marks are set on its server a few seconds after the last one
    // (`ui_tick`); they wait in flags.json until they are there.
    if let Some(id) = s.current_account().filter(|a| !a.is_azlin()).map(|a| a.id.clone()) {
        s.clock.marked(std::time::Instant::now(), &id, &folder);
    }
    // An Azlin account's marks go into its drive right after (they wait in flags.json until
    // they are there: Send/Receive writes what is left).
    let azlin = s
        .current_account()
        .filter(|a| a.is_azlin())
        .and_then(|a| AzlinContext::of(s, &a.id));
    spawn_io(
        info,
        app,
        IoJob::SaveFlags {
            store_root: store.folder().clone(),
            folder,
            flags,
            azlin,
        },
    );
}

/// A write is done.
extern "C" fn on_io_done(mut app: RefAny, mut payload: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = payload.downcast_ref::<IoDone>().map(|d| IoDone::clone(&d)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| match done {
        IoDone::AccountSaved {
            account,
            path,
            editing,
        } => {
            println!("AZMAIL_ACCOUNT_SAVED {}", path.display());
            ui_account::account_saved(s, &mut info, app, account, editing);
            Update::RefreshDom
        }
        IoDone::AccountFailed(error) => {
            let error = t_text(&error);
            if let Some(editor) = s.editor.as_mut() {
                editor.error = error;
            } else {
                s.notice = error;
            }
            Update::RefreshDom
        }
        IoDone::FlagsSaved => Update::DoNothing,
        IoDone::Failed(error) => {
            s.notice = t_text(&error);
            Update::RefreshDom
        }
        IoDone::Azlin { action, result } => {
            match &result {
                Ok(n) => println!("AZMAIL_AZLIN_DONE {} {n}", action.describe()),
                Err(e) => println!("AZMAIL_AZLIN_FAILED {} {e}", action.describe()),
            }
            let moved = matches!(action, AzlinAction::Move { .. });
            let update = ui_main::azlin_action_done(s, &mut info, app, action, result);
            if let Some(id) = s.current_account().filter(|_| moved).map(|account| account.id.clone()) {
                announce::learn(s, &id);
            }
            update
        }
        IoDone::Imap { account_id, action, result } => {
            s.clock.finished();
            match &result {
                Ok(n) => println!("AZMAIL_IMAP_DONE {} {n}", action.describe()),
                Err(e) => println!("AZMAIL_IMAP_FAILED {} {e}", action.describe()),
            }
            // New mail the watch saw is news; what the user moved into the Inbox himself is none.
            let done = action.clone();
            let ok = result.is_ok();
            let update = ui_main::imap_action_done(s, action, result);
            match done {
                ImapAction::Refresh { folder } if ok && folder == announce::INBOX => {
                    announce::announce(s, &mut info, &app, &account_id);
                }
                ImapAction::Refresh { .. } | ImapAction::PushMarks { .. } => {}
                _ => announce::learn(s, &account_id),
            }
            update
        }
        IoDone::DriveCreated(result) => {
            // The page has the code now, but the marker that says it may not have been shown is the
            // proof that somebody wrote it down, and only the user gives that ("Code written down":
            // `ui_account::on_code_saved`). A window closed or an app killed before that leaves the
            // marker, and the next start says so (X-DELTA-SYNC4-15). The one job the receipt starts
            // writes into it that the code was shown - never takes it away (X-DELTA-APPS3-10).
            if let Some(job) = ui_account::drive_created(s, result) {
                spawn_io(&mut info, app, job);
            }
            Update::RefreshDom
        }
        IoDone::PendingCodeMarked(result) => {
            if let Err(why) = result {
                println!("AZMAIL_PENDING_CODE_NOT_MARKED {why}");
            }
            Update::DoNothing
        }
        IoDone::PendingCodeCleared(result) => {
            if let Err(why) = result {
                println!("AZMAIL_PENDING_CODE_KEPT {why}");
            }
            Update::DoNothing
        }
        IoDone::SpaceBegun { account_id, result } => {
            ui_space::begun(s, &account_id, result);
            Update::RefreshDom
        }
        IoDone::SpaceHeard { account_id, result } => {
            ui_space::heard(s, &account_id, result);
            Update::RefreshDom
        }
        IoDone::Discovered { email, found } => {
            ui_account::discovered(s, &email, found);
            Update::RefreshDom
        }
        IoDone::DkimKey(result) => {
            ui_account::dkim_key_made(s, result);
            Update::RefreshDom
        }
        IoDone::DkimChecked(report) => {
            ui_account::dkim_checked(s, &report);
            Update::RefreshDom
        }
        IoDone::PdfSaved { key, path } => {
            ui_backstage::printed(s, &key, path);
            Update::RefreshDom
        }
        IoDone::RulesSaved { account_id, result } => {
            ui_rules::written(s, &mut info, app, &account_id, result);
            Update::RefreshDom
        }
        IoDone::AiRulesSaved { account_id, result } => {
            ui_ai_rules::written(s, &mut info, app, &account_id, result);
            Update::RefreshDom
        }
        IoDone::SpamLooked { account_id, found } => {
            ui_spam::looked(s, &account_id, found);
            Update::RefreshDom
        }
        IoDone::Held { account_id, answer } => {
            ui_held::answered(s, &account_id, answer);
            Update::RefreshDom
        }
        IoDone::Crypt { account_id, parcel } => {
            ui_crypt::answered(s, &mut info, app, &account_id, &parcel);
            Update::RefreshDomAllWindows
        }
        IoDone::SpamSaved { account_id, result } => {
            ui_spam::written(s, &mut info, app, &account_id, result);
            Update::RefreshDom
        }
        IoDone::FraudAnswerSaved { account_id, result } => {
            if let Err(why) = &result {
                eprintln!("[azmail] the answer about a fraud for {account_id} could not be written: {why}");
                s.notice = t_args("azmail-spam-error-write", &[("why", Arg::from(why.as_str()))]);
            }
            Update::RefreshDom
        }
        IoDone::BankListAside { account_id, aside } => {
            match aside {
                fraud_run::Aside::Done => {}
                fraud_run::Aside::Failed(why) => {
                    eprintln!("[azmail] the list of bank accounts of {account_id} could not be put aside: {why}");
                    s.notice = t_args("azmail-fraud-new-list-failed", &[("why", Arg::from(why))]);
                }
            }
            s.bank_pass.remove(&account_id);
            ui_fraud::forget(s);
            ui_fraud::look_again(s);
            Update::RefreshDom
        }
        IoDone::Categorized {
            account_id,
            folder,
            category,
            result,
        } => {
            ui_chips::corrected(s, &mut info, app, &account_id, &folder, category, result);
            Update::RefreshDom
        }
    })
    .unwrap_or(Update::DoNothing)
}

// ==== Start ====

fn user_data_dir() -> Option<PathBuf> {
    FilePath::get_data_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
        .filter(|p| !p.as_os_str().is_empty())
}

fn user_cache_dir() -> Option<PathBuf> {
    FilePath::get_cache_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
        .filter(|p| !p.as_os_str().is_empty())
}

/// The Azlin data root the kit resolved (`--data-dir`, `AZLIN_DATA`, else `Azlin` in the
/// user's data folder).
pub(crate) fn kit_data_root(kit_ref: &RefAny) -> PathBuf {
    let mut kit_ref = kit_ref.clone();
    let root = kit_ref
        .downcast_ref::<kit::Kit>()
        .map(|k| k.data_root.clone());
    root.unwrap_or_default()
}

/// Where the Azlin services are for this run: the shared Azlin config's `endpoints` (the file
/// the kit found: `$AZLIN_CONFIG`, else `~/.azlin/config.json`; none for a `--shot`), then
/// `$AZLIN_TOKEN_URL` / `$AZLIN_S3_URL`, then the switches.
fn resolve_endpoints(kit_ref: &RefAny, flags: &azlin::Endpoints) -> azlin::Endpoints {
    let mut kit_ref = kit_ref.clone();
    let config_path = kit_ref
        .downcast_ref::<kit::Kit>()
        .and_then(|k| k.config_path.clone());
    // Read once at the start, before the window, as the kit reads the same file.
    let config = config_path.and_then(|path| std::fs::read_to_string(path).ok());
    let env = |name: &str| std::env::var(name).ok();
    azlin::Endpoints::resolve(config.as_deref(), &env, flags)
}

/// The app's state over the files of `root`, without a window (tests).
#[cfg(test)]
pub(crate) fn test_app(root: DriveFolder, accounts: Vec<Account>) -> MailApp {
    MailApp::create(root, RefAny::new(0_u8), Screen::Mail, accounts, azlin::Endpoints::default())
}

/// Files what a crash left of messages being written in Drafts, every account's and Local Folders'
/// ([`recovery::restore`]); how many.
fn restore_unsaved(state: &MailApp) -> usize {
    let now = now_unix();
    let local = recovery::restore(
        &state.root,
        account::LOCAL_ID,
        &account::account_dir(&state.root, account::LOCAL_ID),
        now,
    );
    state
        .accounts
        .iter()
        .map(|a| recovery::restore(&state.root, &a.id, &account::mail_root(&state.root, a), now))
        .sum::<usize>()
        + local
}

pub fn start() {
    // This thread runs the window: it never waits for a network answer, or every frame would
    // wait with it (debug builds assert it).
    azul_storage::ui_thread::mark_ui_thread();
    // Every request to the Azlin services says which app and contract sent it.
    if let Some(hello) = azcloud_kit::hello::of_app("azmail", env!("CARGO_PKG_VERSION")) {
        azcloud_kit::hello::announce(hello);
    }
    let args = match args::MailArgs::from_env() {
        Ok(args) => args,
        Err(text) => {
            let help = text.contains("USAGE");
            if help {
                println!("{text}");
            } else {
                eprintln!("{text}");
            }
            std::process::exit(if help { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(
        args::SPEC,
        args::ABOUT,
        &azul_appkit::shortcuts::with_text(&args::SHORTCUTS),
        &args::APP_CATEGORIES,
        args.kit.clone(),
    );
    for (what, license) in azlin_lookalike::CREDITS {
        kit::add_data_credit(&kit_ref, what, license);
    }
    let endpoints = resolve_endpoints(&kit_ref, &args.endpoints);
    if let Some(url) = &endpoints.token_url {
        eprintln!("[azmail] the Azlin token server of this run: {url}");
    }
    if let Some(text) = dns_servers_of(&args) {
        match dkim::parse_dns_servers(&text) {
            Some(servers) => dkim::use_dns_servers(servers),
            None => eprintln!("[azmail] no IP address in the DNS servers {text:?}: left out"),
        }
    }
    let azmail_var = std::env::var(account::DATA_VAR).ok();
    let data_root = kit_data_root(&kit_ref);
    let root_path = account::data_root(azmail_var.as_deref(), &data_root);
    if azmail_var.as_deref().is_none_or(|v| v.trim().is_empty()) {
        // Once: the folder an older AzMail kept in the user's data folder.
        if let Some(legacy) = account::legacy_root(user_data_dir().as_deref()) {
            match account::migrate_legacy_root(&legacy, &root_path) {
                Ok(true) => eprintln!(
                    "[azmail] moved {} to {}",
                    legacy.display(),
                    root_path.display()
                ),
                Ok(false) => {}
                Err(e) => eprintln!("[azmail] {} could not be moved: {e}", legacy.display()),
            }
        }
    }
    // Every file of AzMail goes through the data tree's one drive (the AzMail folder is a
    // folder of it); an AZMAIL_DATA outside the tree is a drive of its own.
    let root = DriveFolder::of(&root_path, &data_root);
    if args.kit.sample {
        match sample::install(&root, args.kit.language.unwrap_or_default().tag()) {
            Ok(path) => eprintln!("[azmail] sample account in {}", path.display()),
            Err(e) => eprintln!("[azmail] could not add the sample account: {e}"),
        }
    }
    let (accounts, skipped) = account::load_all(&root);
    for (path, reason) in &skipped {
        eprintln!("[azmail] left out {}: {reason}", path.display());
    }
    eprintln!(
        "[azmail] {} account(s) in {}",
        accounts.len(),
        root_path.display()
    );
    let screen = Screen::of(&args.kit);
    // The From line of mail written without an account records what was typed, not a choice
    // of File > Options: its Cancel leaves it.
    kit::keep_on_cancel(&kit_ref, ui_compose::SET_LOCAL_FROM);
    let mut state = MailApp::create(root, kit_ref.clone(), screen, accounts, endpoints);
    // Send / Receive by itself every few minutes, but not in a run that is a test or a picture
    // (the sample account, a test password, another screen than the mail window).
    state.clock.auto = !args.kit.sample && test_secret().is_none() && matches!(screen, Screen::Mail);
    // What a crash (or a phone that ended the app) left of messages being written: drafts now.
    let recovered = restore_unsaved(&state);
    if state.accounts.is_empty() {
        // Local Folders' tree (Drafts, Sent Items, Outbox), with nothing shown yet.
        state.reload_folders();
    } else {
        state.show_account(0);
    }
    announce::start(&mut state);
    // The window is the mail window from the first start on - with no account it is empty and
    // its message list offers Add Account (as File > Info does); no wizard stands in front.
    // The message window (`--screen compose` / `reply`) and File > Options (`options`) open
    // over it once it is up (`ui_main::on_main_window_created`).
    match screen {
        Screen::AddAccount => ui_account::open_wizard(&mut state, None),
        Screen::Settings => ui_account::open_settings(&mut state),
        Screen::Backstage => state.backstage = Some(ui_backstage::PAGE_INFO),
        Screen::Mail | Screen::Compose | Screen::Reply | Screen::Options => {}
    }

    // The app theme and the mode from settings.json (a --theme / --mode switch wins for this
    // run), and the kit's icons (Haiku's under flora only with `azul-appkit/haiku-icons`); the
    // window: NoTitle (the app draws the title row), --size, a minimum size.
    let mut config = kit::app_config(&kit_ref);
    // AzMail's words and azlin-cloud-kit's error table, in English and German (the engine's
    // locale decides).
    let _words = l10n::register(&mut config);
    if recovered > 0 {
        state.notice = t_args("azmail-notice-recovered", &[("count", Arg::from(recovered))]);
    }
    // The phone's layout asked for on a desktop (`AZMAIL_FORM=phone`: the scenarios and the pictures)
    // is a phone's window: a phone's size, and no desktop minimum in its way.
    let (size, minimum) = if state.form == azul::widgets::FormFactor::Phone {
        ((411.0, 760.0), (320.0, 480.0))
    } else {
        ((1280.0, 860.0), (800.0, 520.0))
    };
    let mut window = kit::window_options(
        &kit_ref,
        ui_main::layout_main,
        size,
        minimum,
        ui_main::on_main_window_created,
    );
    window.window_state.window_id = AzString::from(MAIN_WINDOW_ID);
    // On a phone the window draws under the system bars and the tab strip takes the status bar's band,
    // round the camera (a desktop's window is returned as it is).
    let window = azul_appkit::shell::for_the_phone(window);
    let app = RefAny::new(state);
    // A click on a notification of an earlier run starts AzMail and comes here.
    config.set_notification_handler(app.clone(), announce::on_notification as azul::callbacks::CallbackType);
    azlin_app_identity::this_app!().create_app(app, config).run(window);
}

/// The Android entry: the activity loads this library and the library starts the app, as the other phone apps do.
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn android_ctor() {
    start();
}
