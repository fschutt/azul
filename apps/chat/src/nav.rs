//! What the window shows of the conversations and their messages, and how a text is cut into its parts: plain Rust (no azul types),
//! tested without a window. The words are said in the window's language by the caller; the widgets are built in `ui_*`.

use azul_chat_core::log::{Marker, Message};
use azul_chat_core::space::{Person, SpaceKind};

/// The most rows one section of the channel column lists (the rest is reached with Ctrl+K).
pub(crate) const MAX_ROWS: usize = 200;
/// The threads of the open channel that are nested under it.
pub(crate) const MAX_THREADS: usize = 4;

/// One conversation as the window lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpaceRow {
    pub id: String,
    /// What the row says (a channel's name, the people of a direct message).
    pub title: String,
    pub kind: SpaceKind,
    /// The team it is a channel of; empty for none.
    pub team: String,
    pub request: bool,
    pub unread: usize,
    pub mentions: usize,
    pub muted: bool,
    pub pinned: bool,
}

impl SpaceRow {
    /// Something in it is new to the person and wants to be seen.
    pub(crate) fn is_new(&self) -> bool {
        self.unread > 0 && !self.muted
    }

    /// The number beside the row: every message to the person (a direct message, a request, a mention), nothing for the rest.
    pub(crate) fn count(&self) -> usize {
        if self.request || self.kind != SpaceKind::Channel {
            if self.muted { self.mentions } else { self.unread }
        } else {
            self.mentions
        }
    }
}

/// The conversations whose name holds every word of `query` (any case), the ones that begin with it first.
#[must_use]
pub(crate) fn matching<'a>(rows: &'a [SpaceRow], query: &str) -> Vec<&'a SpaceRow> {
    let query = query.trim().trim_start_matches(['#', '@']).to_lowercase();
    let mut out: Vec<(bool, &SpaceRow)> = rows
        .iter()
        .filter_map(|r| {
            let title = r.title.to_lowercase();
            query.split_whitespace().all(|word| title.contains(word)).then(|| (!title.starts_with(&query), r))
        })
        .collect();
    out.sort_by_key(|(late, r)| (*late, !r.is_new()));
    out.into_iter().map(|(_, r)| r).collect()
}

// ---- the parts of a text ----

/// A part of a message's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run<'a> {
    Text(&'a str),
    /// `@Name` of a person of the conversation.
    At(&'a str),
    /// A mood sign (its place in [`MOODS`]).
    Mood(usize),
    /// An address of the web.
    Link(&'a str),
}

/// The most parts one message is cut into; the rest is one plain part.
const MAX_RUNS: usize = 200;

/// The mention that begins `text` (it starts with `@`): the longest name of the conversation that stands there whole.
fn mention_at<'a>(text: &'a str, people: &[Person]) -> Option<&'a str> {
    people
        .iter()
        .filter(|p| !p.name.is_empty())
        .filter_map(|p| {
            let end = 1 + p.name.len();
            let named = text.get(1..end)?;
            let whole = text[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            (whole && named.to_lowercase() == p.name.to_lowercase()).then(|| &text[..end])
        })
        .max_by_key(|m| m.len())
}

/// The web address that begins `text`, without the full stop or bracket after it.
fn link_at(text: &str) -> Option<&str> {
    let after = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"))?;
    let scheme = text.len() - after.len();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let link = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']);
    (link.len() > scheme).then_some(link)
}

/// `text` as its parts.
#[must_use]
pub(crate) fn runs<'a>(text: &'a str, people: &[Person]) -> Vec<Run<'a>> {
    let mut out: Vec<Run<'a>> = Vec::new();
    let (mut from, mut at) = (0, 0);
    let mut fresh = true;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let found = if out.len() + 2 >= MAX_RUNS {
            None
        } else if c == '@' && fresh {
            mention_at(rest, people).map(|m| (Run::At(m), m.len()))
        } else if c == 'h' && fresh {
            link_at(rest).map(|l| (Run::Link(l), l.len()))
        } else if c.is_ascii() {
            None
        } else {
            MOODS.iter().position(|m| rest.starts_with(m.sign)).map(|i| {
                let len = MOODS[i].sign.len();
                // the mark after a sign that asks for its coloured form is a part of it
                (Run::Mood(i), len + rest[len..].strip_prefix('\u{fe0f}').map_or(0, |r| rest.len() - len - r.len()))
            })
        };
        if let Some((run, len)) = found {
            if from < at {
                out.push(Run::Text(&text[from..at]));
            }
            out.push(run);
            at += len;
            from = at;
            fresh = false;
        } else {
            at += c.len_utf8();
            fresh = !c.is_alphanumeric();
        }
    }
    if from < text.len() {
        out.push(Run::Text(&text[from..]));
    }
    out
}

/// A plain part of a text whose outer spaces stay: beside a mention, a sign or a link (`after` one, `before` one) a space would be lost
/// at the edge of the two, so it is written as one that is not.
#[must_use]
pub(crate) fn with_firm_edges(text: &str, after: bool, before: bool) -> String {
    let mut out = text.to_string();
    if after && out.starts_with(' ') {
        out.replace_range(..1, "\u{a0}");
    }
    if before && out.ends_with(' ') {
        out.pop();
        out.push('\u{a0}');
    }
    out
}

/// `:name:` of a mood sign is the sign itself (what the composer sends).
#[must_use]
pub(crate) fn with_signs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(':') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let named = after.find(':').and_then(|end| MOODS.iter().find(|m| m.name == &after[..end]).map(|m| (m, end)));
        match named {
            Some((mood, end)) => {
                out.push_str(mood.sign);
                rest = &after[end + 1..];
            }
            None => {
                out.push(':');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A length of time as a clock says it: `0:42`, `12:05`.
#[must_use]
pub(crate) fn length_text(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    format!("{}:{:02}", secs / 60, secs % 60)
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
pub(crate) fn plan_rows(messages: &[&Message], marker: &Marker, me: &str, offset: impl Fn(u64) -> i64) -> Vec<RowPlan> {
    let first_unread = messages
        .iter()
        .position(|m| (m.ts, m.id.as_str()) > (marker.ts, marker.id.as_str()) && m.sender != me && !m.deleted);
    let mut out: Vec<RowPlan> = Vec::new();
    let mut day_before = None;
    for (index, m) in messages.iter().enumerate() {
        let day = day_of(m.ts, offset(m.ts));
        let prev = index.checked_sub(1).map(|i| messages[i]);
        let new_day = day_before.replace(day) != Some(day);
        let unread_line = (first_unread == Some(index))
            .then(|| messages[index..].iter().filter(|x| x.sender != me && !x.deleted).count());
        let head = new_day
            || unread_line.is_some()
            || m.quote.is_some()
            || prev.is_none_or(|p| p.sender != m.sender || m.ts.saturating_sub(p.ts) > GROUP_GAP_MS || p.call.is_some() || m.call.is_some());
        out.push(RowPlan { index, head, day: new_day.then_some(day), unread_line });
    }
    out
}

/// A mood sign: a reaction on a message, or a sign in its text. It is drawn from the icon set, alike on every platform; in a text it
/// travels as the sign other programs know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mood {
    /// The name kept in a reaction's record, and what stands between colons in the composer.
    pub name: &'static str,
    pub sign: &'static str,
    pub icon: &'static str,
    pub color: &'static str,
    /// The key of its words.
    pub words: &'static str,
}

const fn mood(name: &'static str, sign: &'static str, icon: &'static str, color: &'static str, words: &'static str) -> Mood {
    Mood { name, sign, icon, color, words }
}

/// The signs, the ones offered first in front. The first eight have been there from the start.
pub(crate) static MOODS: [Mood; 24] = [
    mood("thumb", "\u{1f44d}", "thumb_up", "#e0a526", "azchat-react-thumb"),
    mood("heart", "\u{2764}", "favorite", "#e5484d", "azchat-react-heart"),
    mood("smile", "\u{1f642}", "emoji_emotions", "#e0a526", "azchat-react-smile"),
    mood("party", "\u{1f389}", "celebration", "#a566e0", "azchat-react-party"),
    mood("eyes", "\u{1f440}", "visibility", "#3d9be9", "azchat-react-eyes"),
    mood("check", "\u{2705}", "check_circle", "#35a35e", "azchat-react-check"),
    mood("question", "\u{2753}", "help", "#3d9be9", "azchat-react-question"),
    mood("fire", "\u{1f525}", "local_fire_department", "#ee7623", "azchat-react-fire"),
    mood("laugh", "\u{1f604}", "sentiment_very_satisfied", "#e0a526", "azchat-react-laugh"),
    mood("sad", "\u{1f641}", "sentiment_dissatisfied", "#5b8fc7", "azchat-react-sad"),
    mood("wave", "\u{1f44b}", "waving_hand", "#e0a526", "azchat-react-wave"),
    mood("down", "\u{1f44e}", "thumb_down", "#8b909c", "azchat-react-down"),
    mood("star", "\u{2b50}", "star", "#e0a526", "azchat-react-star"),
    mood("rocket", "\u{1f680}", "rocket_launch", "#e0605a", "azchat-react-rocket"),
    mood("trophy", "\u{1f3c6}", "emoji_events", "#d79b1e", "azchat-react-trophy"),
    mood("idea", "\u{1f4a1}", "lightbulb", "#e0a526", "azchat-react-idea"),
    mood("bolt", "\u{26a1}", "bolt", "#e0a526", "azchat-react-bolt"),
    mood("coffee", "\u{2615}", "local_cafe", "#a8764a", "azchat-react-coffee"),
    mood("cake", "\u{1f382}", "cake", "#d9649c", "azchat-react-cake"),
    mood("music", "\u{1f3b5}", "music_note", "#7f61d1", "azchat-react-music"),
    mood("game", "\u{1f3ae}", "sports_esports", "#7f61d1", "azchat-react-game"),
    mood("sun", "\u{2600}", "wb_sunny", "#e8952b", "azchat-react-sun"),
    mood("leaf", "\u{1f33f}", "eco", "#4d9b45", "azchat-react-leaf"),
    mood("paw", "\u{1f43e}", "pets", "#a8764a", "azchat-react-paw"),
];

/// A reaction by its name; a name this version does not know is drawn as a plain tag.
#[must_use]
pub(crate) fn reaction_look(name: &str) -> Mood {
    MOODS.iter().find(|m| m.name == name).copied().unwrap_or_else(|| mood("", "", "label", "#8b909c", "azchat-react-other"))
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
