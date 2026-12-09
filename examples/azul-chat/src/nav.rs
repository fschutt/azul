//! What the sidebar, the rail, the message list and the ribbon hold and what their tags mean: plain Rust (no azul types), tested
//! without a window. The words are said in the window's language by the caller; the widgets are built in `ui_*`.

use azul_chat_core::log::{Marker, Message};
use azul_chat_core::space::SpaceKind;

/// The most rows one section of the sidebar lists (the newest conversations; the rest is reached by search in the picker).
pub(crate) const MAX_ROWS: usize = 200;

/// The sections of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    /// Conversations a stranger started: nothing opens until it is accepted.
    Requests,
    Channels,
    /// Direct messages and groups.
    Direct,
}

/// The sections in the order the sidebar lists them.
pub(crate) static GROUPS: [Group; 3] = [Group::Requests, Group::Channels, Group::Direct];

/// The tag of the first row of a group; the groups are far apart.
const GROUP_STEP: usize = 1_000;

/// The tag of row `index` of `group`.
#[must_use]
pub(crate) fn tag_of(group: Group, index: usize) -> usize {
    let g = GROUPS.iter().position(|x| *x == group).unwrap_or(0);
    GROUP_STEP * (g + 1) + index.min(MAX_ROWS - 1)
}

/// The group and the row a tag names; `None` for a number no row has.
#[must_use]
pub(crate) fn target_of(tag: usize) -> Option<(Group, usize)> {
    let g = tag / GROUP_STEP;
    let index = tag % GROUP_STEP;
    (g >= 1 && index < MAX_ROWS).then(|| GROUPS.get(g - 1).map(|group| (*group, index))).flatten()
}

/// One conversation as the sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpaceRow {
    pub id: String,
    /// What the row says (a channel's name, the people of a direct message).
    pub title: String,
    pub kind: SpaceKind,
    pub unread: usize,
    pub mentions: usize,
    pub muted: bool,
}

/// The words of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub requests: String,
    pub channels: String,
    pub direct: String,
}

/// A row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavRow {
    pub tag: usize,
    pub label: String,
    pub icon: &'static str,
    pub badge: String,
    pub selected: bool,
    pub in_rail: bool,
}

/// A section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavSection {
    pub title: String,
    pub open: bool,
    pub rows: Vec<NavRow>,
}

/// What the sidebar stands on.
pub(crate) struct NavInput<'a> {
    pub words: &'a Words,
    pub requests: &'a [SpaceRow],
    pub channels: &'a [SpaceRow],
    pub direct: &'a [SpaceRow],
    pub selected: Option<&'a str>,
    /// Whether each of the three sections is open.
    pub open: [bool; 3],
}

/// The icon of a conversation (a Material name).
#[must_use]
pub(crate) fn icon_of(kind: SpaceKind, request: bool) -> &'static str {
    match (kind, request) {
        (_, true) => "mark_email_unread",
        (SpaceKind::Channel, _) => "tag",
        (SpaceKind::Direct, _) => "person",
        (SpaceKind::Group, _) => "group",
    }
}

/// An unread count as a row's badge: nothing for none and for a muted conversation, `99+` past 99, `@n` when someone is mentioned.
#[must_use]
pub(crate) fn badge(unread: usize, mentions: usize, muted: bool) -> String {
    if muted || unread == 0 {
        return String::new();
    }
    if mentions > 0 {
        return format!("@{}", mentions.min(99));
    }
    if unread > 99 {
        String::from("99+")
    } else {
        unread.to_string()
    }
}

/// The sections of the sidebar now. A section with no row is left out; the rail holds the conversations with something unread and
/// the selected one (and the requests, which want an answer).
#[must_use]
pub(crate) fn plan(input: &NavInput) -> Vec<NavSection> {
    let section = |group: Group, title: &str, rows: &[SpaceRow], open: bool| {
        let request = group == Group::Requests;
        NavSection {
            title: title.to_string(),
            open,
            rows: rows
                .iter()
                .take(MAX_ROWS)
                .enumerate()
                .map(|(i, r)| {
                    let selected = input.selected == Some(r.id.as_str());
                    NavRow {
                        tag: tag_of(group, i),
                        label: r.title.clone(),
                        icon: icon_of(r.kind, request),
                        badge: badge(r.unread, r.mentions, r.muted),
                        selected,
                        in_rail: selected || request || (r.unread > 0 && !r.muted),
                    }
                })
                .collect(),
        }
    };
    let mut out = Vec::new();
    if !input.requests.is_empty() {
        out.push(section(Group::Requests, &input.words.requests, input.requests, input.open[0]));
    }
    out.push(section(Group::Channels, &input.words.channels, input.channels, input.open[1]));
    out.push(section(Group::Direct, &input.words.direct, input.direct, input.open[2]));
    out
}

/// The quick-access buttons of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quick {
    New,
    Join,
}

/// The buttons in the order the rail lists them, the one nearest the thumb last.
pub(crate) static QUICK: [Quick; 2] = [Quick::Join, Quick::New];

/// A quick-access button: its icon and the key of its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuickPlan {
    pub quick: Quick,
    pub icon: &'static str,
    pub label: &'static str,
}

/// The rail's buttons.
#[must_use]
pub(crate) fn quick_plan() -> Vec<QuickPlan> {
    QUICK
        .iter()
        .map(|q| match q {
            Quick::New => QuickPlan { quick: *q, icon: "add_comment", label: "azchat-new-conversation" },
            Quick::Join => QuickPlan { quick: *q, icon: "link", label: "azchat-join-by-link" },
        })
        .collect()
}

/// The tag of a quick-access button: its place in [`QUICK`] plus one.
#[must_use]
pub(crate) fn quick_tag(quick: Quick) -> usize {
    1 + QUICK.iter().position(|q| *q == quick).unwrap_or(0)
}

/// The button a tag names.
#[must_use]
pub(crate) fn quick_of(tag: usize) -> Option<Quick> {
    tag.checked_sub(1).and_then(|i| QUICK.get(i)).copied()
}

// ---- the message list ----

/// Two messages of one writer closer than this share one name line.
pub(crate) const GROUP_GAP_MS: u64 = 5 * 60_000;

/// How one message of the list is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowPlan {
    /// The place of the message in what is listed.
    pub index: usize,
    /// The name and the time over it (the first of a run of one writer).
    pub head: bool,
    /// The day a heading over it names (the first of a day): days since 1970 in the local time zone.
    pub day: Option<i64>,
    /// "N new messages" stands over it: how many there are from here on (the first unread of the list).
    pub unread_line: Option<usize>,
}

/// The days since 1970 of `ts_ms` in a time zone `offset_secs` east of UTC.
#[must_use]
pub(crate) fn day_of(ts_ms: u64, offset_secs: i64) -> i64 {
    ((ts_ms / 1000) as i64 + offset_secs).div_euclid(86_400)
}

/// How the messages of the list are drawn: runs of one writer share a name line, a new day has a heading, and the first message after
/// the read marker of someone else's has the line that counts the new ones.
#[must_use]
pub(crate) fn plan_rows(messages: &[&Message], marker: &Marker, me: &str, offset_secs: i64) -> Vec<RowPlan> {
    let first_unread = messages
        .iter()
        .position(|m| (m.ts, m.id.as_str()) > (marker.ts, marker.id.as_str()) && m.sender != me && !m.deleted);
    let mut out: Vec<RowPlan> = Vec::new();
    for (index, m) in messages.iter().enumerate() {
        let day = day_of(m.ts, offset_secs);
        let prev = index.checked_sub(1).map(|i| messages[i]);
        let new_day = prev.is_none_or(|p| day_of(p.ts, offset_secs) != day);
        let unread_line = (first_unread == Some(index))
            .then(|| messages[index..].iter().filter(|x| x.sender != me && !x.deleted).count());
        let head = new_day
            || unread_line.is_some()
            || prev.is_none_or(|p| p.sender != m.sender || m.ts.saturating_sub(p.ts) > GROUP_GAP_MS || p.call.is_some() || m.call.is_some());
        out.push(RowPlan { index, head, day: new_day.then_some(day), unread_line });
    }
    out
}

/// The reactions a person can put on a message: the name kept in the record, the Material icon that draws it, the key of its words.
/// A fixed set of drawn symbols, not emoji: every platform draws them alike.
pub(crate) static REACTIONS: [(&str, &str, &str); 8] = [
    ("thumb", "thumb_up", "azchat-react-thumb"),
    ("heart", "favorite", "azchat-react-heart"),
    ("smile", "sentiment_satisfied", "azchat-react-smile"),
    ("party", "celebration", "azchat-react-party"),
    ("eyes", "visibility", "azchat-react-eyes"),
    ("check", "check_circle", "azchat-react-check"),
    ("question", "help", "azchat-react-question"),
    ("fire", "local_fire_department", "azchat-react-fire"),
];

/// The icon and the key of the words of a reaction name; a name this version does not know is drawn as a plain tag.
#[must_use]
pub(crate) fn reaction_look(name: &str) -> (&'static str, &'static str) {
    REACTIONS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map_or(("label", "azchat-react-other"), |(_, icon, words)| (*icon, *words))
}

/// A size as a person reads it: `812 B`, `482 KB`, `3.4 MB`.
#[must_use]
pub(crate) fn size_text(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", bytes.div_ceil(KB))
    } else {
        let tenths = bytes * 10 / MB;
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

/// The initials of a name (two letters at most) for an avatar.
#[must_use]
pub(crate) fn initials(name: &str) -> String {
    azul_pim::initials::initials(name)
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
