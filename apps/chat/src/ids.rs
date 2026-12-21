//! Every DOM id and class AzChat names, defined ONCE, each with the app's prefix `__azchat_` (the widgets' own names carry
//! `__azul_`): no clash with a widget's or another app's names, and no string literal repeated. A fixed name is a
//! `const AzString`; a name made at run time (a message, a person) is the prefix, its stem and the index. The scenario files
//! (`e2e/*.json`) put the same prefix in front of the same stems.

use azul::str::String as AzString;

/// The prefix of every name.
pub const PREFIX: &str = "__azchat_";

macro_rules! names {
    ($($(#[$doc:meta])* $name:ident = $value:literal;)*) => {
        $($(#[$doc])* pub const $name: AzString = AzString::from_const_str(concat!("__azchat_", $value));)*
    };
}

/// A name per row: `<stem><index>`.
macro_rules! indexed {
    ($($(#[$doc:meta])* $name:ident = $stem:literal;)*) => {
        $($(#[$doc])* #[must_use] pub fn $name(index: usize) -> AzString {
            AzString::from(format!(concat!("__azchat_", $stem, "{}"), index))
        })*
    };
}

names! {
    // ---- the frame ----
    FRAME = "frame";
    RIBBON = "ribbon";
    BAND = "band";
    SIDEBAR = "sidebar";
    PREVIEW = "preview";
    STATUS = "status";
    // ---- the conversation ----
    CONVERSATION = "conversation";
    MESSAGES = "messages";
    SEARCH = "search";
    SEARCH_RESULTS = "search-results";
    EMPTY = "empty";
    /// The view of a window whose device key is not read yet (the Unlock button is in it).
    LOCKED = "locked";
    /// The end of the message list: the list is scrolled to it when a conversation opens or a message is sent.
    MESSAGES_END = "messages-end";
    LOAD_EARLIER = "load-earlier";
    /// The line "N new messages" over the first unread one.
    UNREAD_LINE = "unread-line";
    /// The toolbar under the chosen message.
    MESSAGE_TOOLS = "message-tools";
    TOOL_REPLY = "tool-reply";
    TOOL_REACT = "tool-react";
    TOOL_EDIT = "tool-edit";
    TOOL_DELETE = "tool-delete";
    TOOL_COPY = "tool-copy";
    TOOL_REPORT = "tool-report";
    REACTIONS_PICKER = "reactions-picker";
    DELETE_CONFIRM = "delete-confirm";
    DELETE_KEEP = "delete-keep";
    // ---- the composer ----
    COMPOSER = "composer";
    COMPOSER_FIELD = "composer-field";
    COMPOSER_SEND = "composer-send";
    COMPOSER_ATTACH = "composer-attach";
    COMPOSER_CONTEXT = "composer-context";
    COMPOSER_CANCEL = "composer-cancel";
    MENTION_LIST = "mention-list";
    // ---- the thread ----
    THREAD = "thread";
    THREAD_FIELD = "thread-field";
    THREAD_SEND = "thread-send";
    THREAD_CLOSE = "thread-close";
    // ---- the screens that replace the conversation ----
    NEW_SCREEN = "new-screen";
    NEW_KIND = "new-kind";
    NEW_NAME = "new-name";
    NEW_PEOPLE = "new-people";
    NEW_CREATE = "new-create";
    NEW_CANCEL = "new-cancel";
    NEW_JOIN = "new-join";
    JOIN_SCREEN = "join-screen";
    JOIN_FIELD = "join-field";
    JOIN_RUN = "join-run";
    MEMBERS_SCREEN = "members-screen";
    MEMBERS_LIST = "members-list";
    MEMBERS_LINK = "members-link";
    MEMBERS_COPY = "members-copy";
    MEMBERS_LEAVE = "members-leave";
    MEMBERS_LEAVE_NOW = "members-leave-now";
    MEMBERS_LEAVE_KEEP = "members-leave-keep";
    REPORT_SCREEN = "report-screen";
    REPORT_REASON = "report-reason";
    REPORT_SEND = "report-send";
    REPORT_BLOCK = "report-block";
    REPORT_CANCEL = "report-cancel";
    STORAGE_SCREEN = "storage-screen";
    STORAGE_BACKUP = "storage-backup";
    STORAGE_RESTORE = "storage-restore";
    STORAGE_STATUS = "storage-status";
    BACKUP_NEW = "backup-new";
    BACKUP_HAVE = "backup-have";
    BACKUP_KEY_FIELD = "backup-key-field";
    BACKUP_USE = "backup-use";
    BACKUP_COPY = "backup-copy";
    BACKUP_SHOW = "backup-show";
    BACKUP_KEY_TEXT = "backup-key-text";
    BACKUP_NOW = "backup-now";
    BACKUP_RESTORE = "backup-restore";
    REQUEST_BAR = "request-bar";
    REQUEST_ACCEPT = "request-accept";
    REQUEST_DELETE = "request-delete";
    REQUEST_BLOCK = "request-block";
    // ---- the settings ----
    SET_NAME = "set-name";
    SET_DRIVE_DIR = "set-drive-dir";
    SET_BACKUP = "set-backup";
    SET_NOTIFY = "set-notify";
}

/// A button of the Home band, by the key of its words (`azchat-call` is `band-call`).
#[must_use]
pub fn band_button(words: &str) -> AzString {
    AzString::from(format!("__azchat_band-{}", words.strip_prefix("azchat-").unwrap_or(words)))
}

/// A reaction chip of a message: `<row>` is the message's place in what is listed, `<i>` the chip's place under it (`thread` for a
/// row of the open thread).
#[must_use]
pub fn reaction_chip(thread: bool, row: usize, i: usize) -> AzString {
    AzString::from(format!("__azchat_{}reaction-{row}-{i}", if thread { "thread-" } else { "" }))
}

indexed! {
    /// A row of the message list: `<index>` is its place in what is listed.
    message_row = "message-";
    /// An answer of the open thread.
    thread_row = "thread-row-";
    /// A person of the members screen or the new-conversation picker.
    person_row = "person-";
    /// A hit of a search.
    hit_row = "hit-";
    /// A name the composer's mention list offers.
    mention_row = "mention-";
    /// A reaction of the picker.
    picker_reaction = "picker-";
    /// The Join button of a call card.
    call_join = "call-join-";
    /// The line "N replies" under a message.
    thread_link = "thread-link-";
    /// A reason of the report.
    reason_row = "reason-";
    /// A kind of conversation of the new-conversation form.
    kind_button = "kind-";
}
