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
    /// The strip at the top of a desktop's window: the team's name, the window is moved by it.
    BAR = "bar";
    RAIL = "rail";
    RAIL_HOME = "rail-home";
    RAIL_ADD = "rail-add";
    COLUMN = "column";
    TEAM_MENU = "team-menu";
    COLUMN_ADD = "column-add";
    COLUMN_JUMP = "column-jump";
    ME = "me";
    ME_MENU = "me-menu";
    ME_MIC = "me-mic";
    ME_SOUND = "me-sound";
    ME_SETTINGS = "me-settings";
    HEAD = "head";
    HEAD_DRAWER = "head-drawer";
    HEAD_CALL = "head-call";
    HEAD_VIDEO = "head-video";
    HEAD_PINS = "head-pins";
    HEAD_MUTE = "head-mute";
    HEAD_PEOPLE = "head-people";
    HEAD_SEARCH = "head-search";
    /// A phone's drawer with the teams and the channels, and what is beside it.
    DRAWER = "drawer";
    DRAWER_SCRIM = "drawer-scrim";
    PEOPLE = "people";
    PINS = "pins";
    SIDE_CLOSE = "side-close";
    STATUS = "status";
    // ---- what lies over the window ----
    OVER = "over";
    MENU = "menu";
    SIGNS = "signs";
    JUMP = "jump";
    JUMP_FIELD = "jump-field";
    DIALOG = "dialog";
    DIALOG_CLOSE = "dialog-close";
    DIALOG_NOTICE = "dialog-notice";
    LEAVE_NOW = "leave-now";
    LEAVE_KEEP = "leave-keep";
    REMOVE_NOW = "remove-now";
    REMOVE_KEEP = "remove-keep";
    // ---- the conversation ----
    CONVERSATION = "conversation";
    MESSAGES = "messages";
    SEARCH = "search";
    SEARCH_RESULTS = "search-results";
    EMPTY = "empty";
    START_TEAM = "start-team";
    START_MESSAGE = "start-message";
    START_JOIN = "start-join";
    /// The view of a window whose device key is not read yet (the Unlock button is in it).
    LOCKED = "locked";
    /// The end of the message list: the list is scrolled to it when a conversation opens or a message is sent.
    MESSAGES_END = "messages-end";
    THREAD_END = "thread-end";
    ALONE = "alone";
    ALONE_INVITE = "alone-invite";
    BLOCKED_BAR = "blocked-bar";
    /// What the conversation says over the message field, and its buttons.
    ROOM_LINES = "room-lines";
    SEND_AGAIN = "send-again";
    REGISTER_AGAIN = "register-again";
    /// The devices the conversation lists and this app does not accept.
    NOT_ACCEPTED = "not-accepted";
    UNBLOCK_NOW = "unblock-now";
    HEAD_INVITE = "head-invite";
    /// The start of the rows that are built (the room for the ones over them ends here).
    MESSAGES_START = "messages-start";
    MESSAGES_START_ROOM = "messages-start-room";
    /// The end of the rows that are built.
    MESSAGES_BUILT_END = "messages-built-end";
    UNLOCK = "unlock";
    /// "Jump to latest" over the end of the list, and the bar over its start that leads to the first new message.
    LATEST = "latest";
    SINCE = "since";
    SINCE_READ = "since-read";
    SEARCH_CLOSE = "search-close";
    /// The line "N new messages" over the first unread one.
    UNREAD_LINE = "unread-line";
    DELETE_CONFIRM = "delete-confirm";
    DELETE_KEEP = "delete-keep";
    DELETE_NOW = "delete-now";
    // ---- the composer ----
    COMPOSER = "composer";
    COMPOSER_FIELD = "composer-field";
    COMPOSER_SEND = "composer-send";
    COMPOSER_ATTACH = "composer-attach";
    COMPOSER_CONTEXT = "composer-context";
    COMPOSER_CANCEL = "composer-cancel";
    COMPOSER_SIGNS = "composer-signs";
    COMPOSER_RECORD = "composer-record";
    RECORDING = "recording";
    RECORD_DROP = "record-drop";
    TYPING = "typing";
    MENTION_LIST = "mention-list";
    // ---- the thread ----
    THREAD = "thread";
    THREAD_FIELD = "thread-field";
    THREAD_SEND = "thread-send";
    THREAD_SIGNS = "thread-signs";
    THREAD_CLOSE = "thread-close";
    // ---- the screens that replace the conversation ----
    MY_NAME = "my-name";
    NEW_SCREEN = "new-screen";
    NEW_KIND = "new-kind";
    NEW_NAME = "new-name";
    NEW_PEOPLE = "new-people";
    NEW_CREATE = "new-create";
    NEW_CANCEL = "new-cancel";
    NEW_SEARCH = "new-search";
    JOIN_SCREEN = "join-screen";
    JOIN_FIELD = "join-field";
    JOIN_RUN = "join-run";
    MEMBERS_SCREEN = "members-screen";
    MEMBERS_LINK = "members-link";
    MEMBERS_COPY = "members-copy";
    REPORT_SCREEN = "report-screen";
    REPORT_REASON = "report-reason";
    REPORT_SEND = "report-send";
    REPORT_BLOCK = "report-block";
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
    SET_FACE = "set-face";
    SET_FACE_DROP = "set-face-drop";
}

/// A tool of the message the pointer is on (`more`, `react`, `quote`, `thread`), in the list or in the open thread.
#[must_use]
pub fn tool(thread: bool, tool: &str) -> AzString {
    AzString::from(format!("__azchat_{}tool-{tool}", if thread { "thread-" } else { "" }))
}

/// The bar with those tools, and the time in it.
#[must_use]
pub fn tools(thread: bool) -> AzString {
    AzString::from(if thread { "__azchat_thread-tools" } else { "__azchat_tools" })
}

/// See [`tools`].
#[must_use]
pub fn tools_time(thread: bool) -> AzString {
    AzString::from(if thread { "__azchat_thread-tools-time" } else { "__azchat_tools-time" })
}

/// A row of the open menu, by the key of its words (`azchat-edit` is `item-edit`).
#[must_use]
pub fn item(words: &str) -> AzString {
    AzString::from(format!("__azchat_item-{}", words.strip_prefix("azchat-").unwrap_or(words)))
}

/// The heading of a section of the column.
#[must_use]
pub fn section(name: &str) -> AzString {
    AzString::from(format!("__azchat_section-{name}"))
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
    /// A team of the rail, in its order.
    rail_team = "team-";
    /// A conversation of the column, in its order.
    row = "row-";
    /// A thread under its channel; a voice channel.
    thread_nested = "nested-";
    voice_row = "voice-";
    /// A person of the people's pane.
    member_row = "member-";
    /// A row of the jump field.
    jump_row = "jump-";
    /// A voice message's play button, by the row of its message.
    play = "play-";
    /// A picture or a file of a message.
    file = "file-";
    /// The message an answer quotes.
    quote = "quote-";
    /// A person this device blocked, on the settings page.
    blocked = "blocked-";
    /// A person of the picker.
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
