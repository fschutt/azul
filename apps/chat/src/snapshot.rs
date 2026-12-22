//! What the debug server's `azchat_state` op answers: the window's state as one JSON object, so that a scenario file checks the STATE
//! it drove the window into (`assert_response` with a path: `result.reading`, `result.current`, `result.unread`) and not only the words
//! on the screen. Which conversation is open, how many messages it lists, whether a thread is open and what the composer holds are
//! questions the pictures answer badly and a path answers exactly.
//!
//! This file only makes the text (no azul type, so its tests run anywhere); `e2e_ops.rs` fills a [`Snapshot`] from the app.

/// The window's state, as far as a scenario asks for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// The phone's layout is the one in use.
    pub phone: bool,
    /// The conversations the device lists (requests included).
    pub spaces: usize,
    /// The team whose channels are listed; empty for the direct messages.
    pub team: String,
    /// The open conversation's title as the column says it; empty where none is open.
    pub current: String,
    /// What the open conversation is: `channel`, `direct`, `group` or `request`; empty where none is open.
    pub kind: &'static str,
    /// The messages the open conversation lists (the top-level ones, the cap taken into account).
    pub listed: usize,
    /// The rows of them that are built, and the first of those.
    pub built: usize,
    pub first: usize,
    /// The list stands at its end.
    pub at_end: bool,
    /// The rows that are built fill all that is seen of the list.
    pub filled: bool,
    /// The open thread shows its last answer.
    pub thread_at_end: bool,
    /// The newest message of the open conversation (`(deleted)` when it was), and whether it quotes another.
    pub last: String,
    pub last_quotes: bool,
    /// The people who are blocked.
    pub blocked: usize,
    /// The message the tools belong to, as `thread` names one.
    pub hovered: String,
    /// Unread messages over every conversation that is not muted.
    pub unread: usize,
    /// What the main view shows: `conversation`, `new`, `join`, `members`, `report` or `storage`.
    pub reading: &'static str,
    /// The text of the message whose thread is open; empty where none is.
    pub thread: String,
    /// The answers in the open thread.
    pub thread_answers: usize,
    /// What lies over the window: `nothing`, `menu`, `react`, `signs`, `jump`, `delete` or `leave`.
    pub over: &'static str,
    /// What the right pane shows: `none`, `people`, `pins`, `thread` or `search`.
    pub side: &'static str,
    /// The pinned messages of the open conversation.
    pub pinned: usize,
    /// The composer is editing a message; it answers one.
    pub editing: bool,
    pub quoting: bool,
    /// The length of the voice message that is recorded, ms; 0 while none is.
    pub recording: u64,
    pub mic: bool,
    pub sound: bool,
    /// What the composer holds.
    pub draft: String,
    /// The search field's text.
    pub query: String,
    /// The channels are shown (a phone's drawer is open).
    pub channels: bool,
    /// The status line's notice.
    pub notice: String,
    /// The settings page replaces the window.
    pub settings: bool,
    /// Segments waiting for the team drive.
    pub backup_waiting: usize,
    /// Where the backup stands: `off` (no team drive), `choose` (a drive, no key yet), `ready` (a key), `busy` (a copy runs).
    pub backup: &'static str,
    /// The conversations kept up to date with the meeting service.
    pub live: usize,
    /// The devices connected peer to peer for chat.
    pub peers: usize,
    /// The other people of the open conversation who are here now, and who write in it.
    pub here: usize,
    pub writes: usize,
    /// What the last frame took, and the layout pass in it (microseconds): how the long list is measured.
    pub frame_us: u64,
    pub layout_us: u64,
}

/// `text` as a JSON string, quotes included: the quote and the backslash escaped, the control characters as `\n` / `\t` / `\r` or
/// `\u00xx`.
#[must_use]
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Snapshot {
    /// The state as the op's answer: `{"success":true,"phone":false,...}`.
    #[must_use]
    pub(crate) fn to_json(&self) -> String {
        let parts = [
            "\"success\":true".to_string(),
            format!("\"phone\":{}", self.phone),
            format!("\"spaces\":{}", self.spaces),
            format!("\"team\":{}", quoted(&self.team)),
            format!("\"current\":{}", quoted(&self.current)),
            format!("\"kind\":{}", quoted(self.kind)),
            format!("\"listed\":{}", self.listed),
            format!("\"built\":{}", self.built),
            format!("\"first\":{}", self.first),
            format!("\"at_end\":{}", self.at_end),
            format!("\"filled\":{}", self.filled),
            format!("\"thread_at_end\":{}", self.thread_at_end),
            format!("\"last\":{}", quoted(&self.last)),
            format!("\"last_quotes\":{}", self.last_quotes),
            format!("\"blocked\":{}", self.blocked),
            format!("\"hovered\":{}", quoted(&self.hovered)),
            format!("\"unread\":{}", self.unread),
            format!("\"reading\":{}", quoted(self.reading)),
            format!("\"thread\":{}", quoted(&self.thread)),
            format!("\"thread_answers\":{}", self.thread_answers),
            format!("\"over\":{}", quoted(self.over)),
            format!("\"side\":{}", quoted(self.side)),
            format!("\"pinned\":{}", self.pinned),
            format!("\"editing\":{}", self.editing),
            format!("\"quoting\":{}", self.quoting),
            format!("\"recording\":{}", self.recording),
            format!("\"mic\":{}", self.mic),
            format!("\"sound\":{}", self.sound),
            format!("\"draft\":{}", quoted(&self.draft)),
            format!("\"query\":{}", quoted(&self.query)),
            format!("\"channels\":{}", self.channels),
            format!("\"notice\":{}", quoted(&self.notice)),
            format!("\"settings\":{}", self.settings),
            format!("\"backup_waiting\":{}", self.backup_waiting),
            format!("\"backup\":{}", quoted(self.backup)),
            format!("\"live\":{}", self.live),
            format!("\"peers\":{}", self.peers),
            format!("\"here\":{}", self.here),
            format!("\"writes\":{}", self.writes),
            format!("\"frame_us\":{}", self.frame_us),
            format!("\"layout_us\":{}", self.layout_us),
        ];
        format!("{{{}}}", parts.join(","))
    }
}

#[cfg(test)]
#[path = "snapshot_test.rs"]
mod snapshot_test;
