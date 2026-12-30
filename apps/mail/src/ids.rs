//! Every DOM id and class AzMail names, defined ONCE, each with the app's prefix `__azmail_`
//! (the widgets' own names carry `__azul`). The scripts find the nodes by these names
//! (scripts/azmail_e2e.py, apps/mail/scripts/sync_e2e.py); a mail's own classes are
//! renamed by the sanitizer to a per-message prefix that never starts with `__azmail_`
//! (`html.rs`), so a mail's style sheet cannot reach these.
//!
//! `AzString::from_const_str` borrows the static bytes: no allocation, no second copy.

use azul::str::String as AzString;

// ==== The main window ====

/// The ribbon (the tab row and the band of the tab; FILE is the selected tab while File's pages are the body).
pub const RIBBON: AzString = AzString::from_const_str("__azmail_ribbon");
/// The band of the Home tab: the context, the subject, the bar and the four buttons.
pub const HOME_BAND: AzString = AzString::from_const_str("__azmail_home_band");
/// The folder pane: azul's Sidebar (every account's folder tree, Mail / Calendar / Contacts / Tasks).
pub const FOLDER_PANE: AzString = AzString::from_const_str("__azmail_folder_pane");
/// The Preview: the message in the right dock (a phone's bottom pane).
pub const PREVIEW: AzString = AzString::from_const_str("__azmail_preview");
/// The window's frame (azul's AppFrame).
pub const FRAME: AzString = AzString::from_const_str("__azmail_frame");
/// The message list.
pub const MESSAGE_LIST: AzString = AzString::from_const_str("__azmail_message_list");
/// The list's empty state while there is no account ("No account yet", Add Account...).
pub const NO_ACCOUNT: AzString = AzString::from_const_str("__azmail_no_account");
/// The banner over an Azlin account whose drive is banned (ban contract v1).
pub const BAN_BAR: AzString = AzString::from_const_str("__azmail_ban_bar");

// ==== File (the backstage) ====

/// One page of the File pages (`ui_backstage::backstage`): `__azmail_backstage-info`, `__azmail_backstage-print`, ...
#[must_use]
pub fn backstage_page(name: &str) -> AzString {
    AzString::from(format!("__azmail_backstage-{}", name.to_lowercase().replace(' ', "-")))
}

/// Info's "Add Account" button.
pub const ADD_ACCOUNT: AzString = AzString::from_const_str("__azmail_add_account");
/// Info's "Account Settings" button.
pub const ACCOUNT_SETTINGS: AzString = AzString::from_const_str("__azmail_account_settings");
/// Info's "Move Mail" button.
pub const INFO_MOVE_MAIL: AzString = AzString::from_const_str("__azmail_info_move_mail");
/// Info's "Rules" button.
pub const INFO_RULES: AzString = AzString::from_const_str("__azmail_info_rules");
/// Info's "Spam check" button.
pub const INFO_SPAM: AzString = AzString::from_const_str("__azmail_info_spam");
/// Info's "Send/Receive" button.
pub const INFO_SEND_RECEIVE: AzString = AzString::from_const_str("__azmail_info_send_receive");
/// Print's "Print" button (to a PDF file).
pub const PRINT: AzString = AzString::from_const_str("__azmail_print");
/// Print's preview of the PDF's first page.
pub const PRINT_PREVIEW: AzString = AzString::from_const_str("__azmail_print_preview");
/// Help's "Keyboard Shortcuts" button.
pub const HELP_SHORTCUTS: AzString = AzString::from_const_str("__azmail_help_shortcuts");
/// Help's "Options" button.
pub const HELP_OPTIONS: AzString = AzString::from_const_str("__azmail_help_options");
/// The Options page's button (the page stands beside Help's on a phone).
pub const OPTIONS_OPEN: AzString = AzString::from_const_str("__azmail_options_open");
/// The Exit page's button.
pub const EXIT: AzString = AzString::from_const_str("__azmail_exit");
/// Help's "About AzMail" button.
pub const HELP_ABOUT: AzString = AzString::from_const_str("__azmail_help_about");
/// The way back to Info over one of its pages, on a phone.
pub const BACK_TO_INFO: AzString = AzString::from_const_str("__azmail_back_to_info");
/// Info's "New E-mail" button (while there is no account).
pub const INFO_NEW_MAIL: AzString = AzString::from_const_str("__azmail_info_new_mail");

// ==== File > Options (a window of its own): the Mail page's check boxes ====

pub const OPTION_READING_PANE: AzString = AzString::from_const_str("__azmail_option_reading_pane");
pub const OPTION_TODO_BAR: AzString = AzString::from_const_str("__azmail_option_todo_bar");
pub const OPTION_NAVIGATION_PANE: AzString =
    AzString::from_const_str("__azmail_option_navigation_pane");
pub const OPTION_NEWEST_FIRST: AzString = AzString::from_const_str("__azmail_option_newest_first");
pub const OPTION_PLAIN_TEXT: AzString = AzString::from_const_str("__azmail_option_plain_text");
pub const OPTION_RECENT_ONLY: AzString = AzString::from_const_str("__azmail_option_recent_only");
pub const INFO_RESTORE_MAIL: AzString = AzString::from_const_str("__azmail_info_restore_mail");
/// The n-th block of the Restore Mail page.
pub fn held_pull(index: usize) -> AzString {
    AzString::from(format!("__azmail_held_{index}"))
}
/// File > Info > Encryption: its button, the recovery code, the passphrase of a key file, a question, the n-th own key
/// and the n-th contact.
pub const INFO_CRYPT: AzString = AzString::from_const_str("__azmail_info_encryption");
pub const CRYPT_ADD: AzString = AzString::from_const_str("__azmail_crypt_add");
pub const CRYPT_RECOVERY: AzString = AzString::from_const_str("__azmail_crypt_recovery");
pub const CRYPT_PASSPHRASE: AzString = AzString::from_const_str("__azmail_crypt_passphrase");
pub const CRYPT_QUESTION: AzString = AzString::from_const_str("__azmail_crypt_question");
pub fn crypt_own(index: usize) -> AzString {
    AzString::from(format!("__azmail_crypt_own_{index}"))
}
pub fn crypt_contact(index: usize) -> AzString {
    AzString::from(format!("__azmail_crypt_contact_{index}"))
}
/// The warning that the open message's header can be read in two ways.
pub const DOUBT_BAR: AzString = AzString::from_const_str("__azmail_doubt_bar");
/// The domain of the open message's sender says that the message is false; and the mark of a domain that signed it.
pub const DENIED_BAR: AzString = AzString::from_const_str("__azmail_denied_bar");
pub const SENDER_MARK: AzString = AzString::from_const_str("__azmail_sender_mark");
/// The bar above a mail that is a fraud (`ui_fraud.rs`).
pub const FRAUD_BAR: AzString = AzString::from_const_str("__azmail_fraud_bar");
/// What is no warning and still to be known about the open mail (`ui_fraud.rs`).
pub const NOTE_BAR: AzString = AzString::from_const_str("__azmail_note_bar");
/// What was not compared about the open mail (`ui_fraud.rs`).
pub const UNCHECKED_BAR: AzString = AzString::from_const_str("__azmail_unchecked_bar");
/// What holds for the open message (encrypted, signed by), above its sender line.
pub const CRYPT_BAR: AzString = AzString::from_const_str("__azmail_crypt_bar");
/// For which addresses the keys of a file are taken (File > Info > Encryption).
pub const CRYPT_CHOICE: AzString = AzString::from_const_str("__azmail_crypt_choice");
/// Who of a message's recipients has no key.
pub const COMPOSE_CRYPT_BAR: AzString = AzString::from_const_str("__azmail_compose_crypt_bar");
/// The Contacts place, its search field, and the n-th row.
pub const CONTACTS: AzString = AzString::from_const_str("__azmail_contacts");
pub const CONTACTS_SEARCH: AzString = AzString::from_const_str("__azmail_contacts_search");
pub fn contact_row(index: usize) -> AzString {
    AzString::from(format!("__azmail_contact_{index}"))
}
pub const OPTION_NOTIFY_CONTENT: AzString = AzString::from_const_str("__azmail_option_notify_content");
/// The switch of the n-th account's notifications.
pub fn option_notify(index: usize) -> AzString {
    AzString::from(format!("__azmail_option_notify_{index}"))
}
pub const OPTION_THREADS: AzString = AzString::from_const_str("__azmail_option_threads");
pub const OPTION_ISP_DATABASE: AzString = AzString::from_const_str("__azmail_option_isp_database");
/// Options > Mail: the drop-down of the methods of moving mail.
pub const OPTION_MIGRATION_METHOD: AzString = AzString::from_const_str("__azmail_option_migration_method");

/// Options > Mail: the check box that shows the category chips over the Inbox.
pub const OPTION_CHIPS: AzString = AzString::from_const_str("__azmail_option_chips");

// ==== The category chips over the Inbox ====

/// The row of chips.
pub const CHIP_ROW: AzString = AzString::from_const_str("__azmail_chip_row");
pub const CHIP_PRIMARY: AzString = AzString::from_const_str("__azmail_chip_primary");
pub const CHIP_SOCIAL: AzString = AzString::from_const_str("__azmail_chip_social");
pub const CHIP_PROMOTIONS: AzString = AzString::from_const_str("__azmail_chip_promotions");
pub const CHIP_UPDATES: AzString = AzString::from_const_str("__azmail_chip_updates");
pub const CHIP_FORUMS: AzString = AzString::from_const_str("__azmail_chip_forums");

/// The id of the chip of `category`.
#[must_use]
pub fn chip(category: crate::categories::Category) -> AzString {
    use crate::categories::Category;
    match category {
        Category::Primary => CHIP_PRIMARY,
        Category::Social => CHIP_SOCIAL,
        Category::Promotions => CHIP_PROMOTIONS,
        Category::Updates => CHIP_UPDATES,
        Category::Forums => CHIP_FORUMS,
    }
}

// ==== File > Info > Move Mail ====

/// The drop-down of the old account.
pub const MIGRATE_FROM: AzString = AzString::from_const_str("__azmail_migrate_from");
/// The drop-down of the new account.
pub const MIGRATE_TO: AzString = AzString::from_const_str("__azmail_migrate_to");
/// The person's own OAuth app ID.
pub const MIGRATE_APP_ID: AzString = AzString::from_const_str("__azmail_migrate_app_id");
pub const MIGRATE_APP_TEAM: AzString = AzString::from_const_str("__azmail_migrate_app_team");
/// The "Start moving" button.
pub const MIGRATE_START: AzString = AzString::from_const_str("__azmail_migrate_start");
/// The "Stop" button.
pub const MIGRATE_STOP: AzString = AzString::from_const_str("__azmail_migrate_stop");

// ==== File > Info > Rules ====

/// The text input of the address a rule looks for.
pub const RULES_FROM: AzString = AzString::from_const_str("__azmail_rules_from");
/// The text input of the word of the subject a rule looks for.
pub const RULES_SUBJECT: AzString = AzString::from_const_str("__azmail_rules_subject");
/// The drop-down of what the rule does.
pub const RULES_ACTION: AzString = AzString::from_const_str("__azmail_rules_action");
/// The drop-down of the folder a rule files in.
pub const RULES_FOLDER: AzString = AzString::from_const_str("__azmail_rules_folder");
/// The "Add rule" button.
pub const RULES_ADD: AzString = AzString::from_const_str("__azmail_rules_add");

// ==== File > Info > Spam check ====

/// The "Check again" button.
pub const SPAM_AGAIN: AzString = AzString::from_const_str("__azmail_spam_again");

// ==== File > Info > Add Account / Account Settings ====

/// The sender's name.
pub const ACCT_NAME: AzString = AzString::from_const_str("__azmail_acct_name");
/// The e-mail address.
pub const ACCT_EMAIL: AzString = AzString::from_const_str("__azmail_acct_email");
/// The password, app password or OAuth access token.
pub const ACCT_SECRET: AzString = AzString::from_const_str("__azmail_acct_secret");
/// The IMAP server.
pub const ACCT_IMAP_HOST: AzString = AzString::from_const_str("__azmail_acct_imap_host");
/// The IMAP port.
pub const ACCT_IMAP_PORT: AzString = AzString::from_const_str("__azmail_acct_imap_port");
/// A JMAP account's session URL.
pub const ACCT_JMAP_URL: AzString = AzString::from_const_str("__azmail_acct_jmap_url");
/// The user name at the IMAP server.
pub const ACCT_USERNAME: AzString = AzString::from_const_str("__azmail_acct_username");
/// The local mail folder.
pub const ACCT_FOLDER: AzString = AzString::from_const_str("__azmail_acct_folder");
/// The account kind: an IMAP server or an Azlin drive (the wizard's first page).
pub const ACCT_KIND: AzString = AzString::from_const_str("__azmail_acct_kind");
/// An Azlin account's token server.
pub const ACCT_TOKEN_URL: AzString = AzString::from_const_str("__azmail_acct_token_url");
/// An Azlin account's drive id.
pub const ACCT_DRIVE_ID: AzString = AzString::from_const_str("__azmail_acct_drive_id");
/// An Azlin account's drive token (it goes to the keyring).
pub const ACCT_DRIVE_TOKEN: AzString = AzString::from_const_str("__azmail_acct_drive_token");
/// The "Create drive" button.
pub const AZLIN_CREATE_DRIVE: AzString = AzString::from_const_str("__azmail_azlin_create_drive");
/// The "Code written down" button under a new drive's recovery code.
pub const AZLIN_CODE_SAVED: AzString = AzString::from_const_str("__azmail_azlin_code_saved");
/// An Azlin account: a drive token, or an account on Azlin servers.
pub const SPACE_WAY: AzString = AzString::from_const_str("__azmail_space_way");
/// An account on Azlin servers: the code of this device.
pub const SPACE_CONNECT: AzString = AzString::from_const_str("__azmail_space_connect");
/// The account of this device is closed: it goes from here, and a code comes.
pub const SPACE_REMOVE: AzString = AzString::from_const_str("__azmail_space_remove");
/// The squares of the code.
pub const SPACE_CODE: AzString = AzString::from_const_str("__azmail_space_code");
/// The six words that both computers show.
pub const SPACE_WORDS: AzString = AzString::from_const_str("__azmail_space_words");
pub const SPACE_COPY: AzString = AzString::from_const_str("__azmail_space_copy");
pub const SPACE_NEW_CODE: AzString = AzString::from_const_str("__azmail_space_new_code");
/// The line of the other computer.
pub const SPACE_LINE: AzString = AzString::from_const_str("__azmail_space_line");
pub const SPACE_CONTINUE: AzString = AzString::from_const_str("__azmail_space_continue");
/// "Send it there" and "Don't send", under the question about a server that only DNS names.
pub const ACCT_HOSTS_SEND: AzString = AzString::from_const_str("__azmail_acct_hosts_send");
pub const ACCT_HOSTS_KEEP: AzString = AzString::from_const_str("__azmail_acct_hosts_keep");
/// The SMTP server (sending through one).
pub const SEND_HOST: AzString = AzString::from_const_str("__azmail_send_host");
/// The SMTP port.
pub const SEND_PORT: AzString = AzString::from_const_str("__azmail_send_port");
/// Client-side DKIM: the signing domain.
pub const DKIM_DOMAIN: AzString = AzString::from_const_str("__azmail_dkim_domain");
pub const SIGNATURE: AzString = AzString::from_const_str("__azmail_signature");
/// Client-side DKIM: the selector.
pub const DKIM_SELECTOR: AzString = AzString::from_const_str("__azmail_dkim_selector");
/// The "Create key" button.
pub const DKIM_CREATE: AzString = AzString::from_const_str("__azmail_dkim_create");
/// The "Check DNS" button.
pub const DKIM_CHECK: AzString = AzString::from_const_str("__azmail_dkim_check");
/// The DNS record's name (`<selector>._domainkey.<domain>`).
pub const DKIM_NAME: AzString = AzString::from_const_str("__azmail_dkim_name");
/// The DNS record's value (`v=DKIM1; k=rsa; p=...`).
pub const DKIM_VALUE: AzString = AzString::from_const_str("__azmail_dkim_value");

/// Sending through a relay service: the service's drop-down.
pub const RELAY_SERVICE: AzString = AzString::from_const_str("__azmail_relay_service");
/// The service's region.
pub const RELAY_REGION: AzString = AzString::from_const_str("__azmail_relay_region");
/// The service's SMTP login.
pub const RELAY_LOGIN: AzString = AzString::from_const_str("__azmail_relay_login");
/// The service's key.
pub const RELAY_KEY: AzString = AzString::from_const_str("__azmail_relay_key");

// ==== A message window ====

/// The From line typed without an account (Local Folders: sent from this computer).
pub const COMPOSE_FROM: AzString = AzString::from_const_str("__azmail_compose_from");
pub const COMPOSE_TO: AzString = AzString::from_const_str("__azmail_compose_to");
pub const COMPOSE_CC: AzString = AzString::from_const_str("__azmail_compose_cc");
pub const COMPOSE_BCC: AzString = AzString::from_const_str("__azmail_compose_bcc");
pub const COMPOSE_SUBJECT: AzString = AzString::from_const_str("__azmail_compose_subject");
/// Insert Link's address field.
pub const COMPOSE_LINK: AzString = AzString::from_const_str("__azmail_compose_link");
/// The big Send button.
pub const COMPOSE_SEND: AzString = AzString::from_const_str("__azmail_compose_send");
/// Who did not get the mail this window writes again.
pub const COMPOSE_REFUSED: AzString = AzString::from_const_str("__azmail_compose_refused");
/// A phone's message window: the tools at the top (Close, Attach, Save draft, Discard, Send).
pub const COMPOSE_TOOLS: AzString = AzString::from_const_str("__azmail_compose_tools");
/// A phone's message window: the formatting tools at the foot.
pub const COMPOSE_FORMAT: AzString = AzString::from_const_str("__azmail_compose_format");
/// The rich-text editor's host; its blocks are `__azmail_compose_body-<index>`.
pub const COMPOSE_BODY: AzString = AzString::from_const_str("__azmail_compose_body");

// ==== The reading pane ====

/// The class of the box that scrolls a mail wider than the pane sideways (`ui_main::document`).
pub const MAIL_SCROLL: AzString = AzString::from_const_str("__azmail_mail_scroll");
/// The class of the paper a mail's HTML part is read on (`html.rs`).
pub const PAPER: AzString = AzString::from_const_str("__azmail_paper");
/// The mail's own `<body>` inside the paper (`html.rs`): the mail's `body` rules and attributes
/// land here, and its 12 px padding is the margin around the mail.
pub const MAIL_BODY: AzString = AzString::from_const_str("__azmail_mail_body");
