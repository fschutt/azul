//! The message list and the folder pane as plain data, the way Outlook 2010 arranges them:
//! messages newest first under date groups ("Today", "Yesterday", "Monday", "Last Week", ...),
//! read / unread and flags from the server's flags plus AzMail's own marks, and the folders as a
//! tree in Outlook's order with their unread counts. No azul types here: `lib.rs` turns these
//! into the `SummaryList` and the navigation pane's trees.
//!
//! AzMail never writes to the server (the sync is read-only, `EXAMINE` + `BODY.PEEK[]`), so what
//! the user does to a message - opening it marks it read, the flag column flags it - is kept in a
//! file of its own next to the folder's index, `mail/<folder>/flags.json` ([`LocalFlags`]): a
//! sync rewrites `index.jsonl` whole and never touches it.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

use crate::{folders::Role, store::IndexEntry};

/// The `format` of a folder's local flags file.
pub const FLAGS_FORMAT: &str = "azmail.flags";
/// The local flags file version this AzMail writes, and the newest it reads.
pub const FLAGS_VERSION: u64 = 1;
/// The local flags file in a folder.
pub const FLAGS_FILE: &str = "flags.json";

/// `mail/<folder>/flags.json`
pub fn flags_key(folder: &str) -> String {
    format!("{}/{folder}/{FLAGS_FILE}", crate::store::MAIL_PREFIX)
}

// Outlook's date groups: azlin-pim's one, which AzNews' article list uses too.
pub use azul_pim::dates::{date_group, DateGroup};

/// Whether the server set `flag` (`\Seen`, `\Flagged`) on the message, in any case.
fn has_flag(entry: &IndexEntry, flag: &str) -> bool {
    entry.flags.iter().any(|f| f.eq_ignore_ascii_case(flag))
}

/// The calendar day of an RFC 3339 date in `tz`; `None` when it is not a date.
pub fn local_day<Tz: TimeZone>(rfc3339: &str, tz: &Tz) -> Option<NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim())
        .ok()
        .map(|date| date.with_timezone(tz).date_naive())
}

/// The list's date column in `tz`: the time for today ("21:12"), the weekday (in the window's
/// language) and time for yesterday and the rest of this week ("Wed 21:12", "Mi 21:12"), and
/// the short date before ([`azul_appkit::l10n::short_date`]: "Sat 6" under "Last Week", "7 Dec"
/// before that, "7 Dec 2025" in another year); the text as it is when it is not a date.
pub fn list_date<Tz: TimeZone>(rfc3339: &str, today: NaiveDate, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Ok(date) = chrono::DateTime::parse_from_rfc3339(rfc3339.trim()) else {
        return rfc3339.to_string();
    };
    let local = date.with_timezone(tz);
    match date_group(local.date_naive(), today) {
        DateGroup::Today => local.format("%H:%M").to_string(),
        DateGroup::Yesterday | DateGroup::Weekday(_) => {
            let day = azul_pim::dates::weekday_short_message_id(local.weekday());
            format!("{} {}", azul_appkit::l10n::t(day), local.format("%H:%M"))
        }
        _ => azul_appkit::l10n::short_date(local.date_naive(), today),
    }
}

/// What [`list_date`] says, said in full for a screen reader: the time for today, the weekday
/// and time for this week ("Wednesday 21:12"), the long date before ("Thursday 4", "7 December",
/// "7 December 2025"); the text as it is when it is not a date.
pub fn list_date_spoken<Tz: TimeZone>(rfc3339: &str, today: NaiveDate, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Ok(date) = chrono::DateTime::parse_from_rfc3339(rfc3339.trim()) else {
        return rfc3339.to_string();
    };
    let local = date.with_timezone(tz);
    match date_group(local.date_naive(), today) {
        DateGroup::Today => local.format("%H:%M").to_string(),
        DateGroup::Yesterday | DateGroup::Weekday(_) => {
            let day = azul_pim::dates::weekday_message_id(local.weekday());
            format!("{} {}", azul_appkit::l10n::t(day), local.format("%H:%M"))
        }
        _ => azul_appkit::l10n::spoken_date(local.date_naive(), today),
    }
}

/// The whole stamp of a message's date in `tz`, for the tooltip of the date column ("Thursday, 3
/// December 2026, 14:00"); `None` when the text is not a date.
pub fn list_date_stamp<Tz: TimeZone>(rfc3339: &str, tz: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    use azul_appkit::l10n::{date_text, t_args, Arg, DateStyle};
    let local = chrono::DateTime::parse_from_rfc3339(rfc3339.trim())
        .ok()?
        .with_timezone(tz);
    let day = date_text(
        DateStyle::DayLong,
        local.year(),
        local.month(),
        local.day(),
        local.weekday().num_days_from_monday(),
    );
    Some(t_args(
        "azmail-row-stamp",
        &[("date", Arg::from(day)), ("time", Arg::from(local.format("%H:%M").to_string()))],
    ))
}

/// The name of a list row for a screen reader, which keeps what the row shows and what its dot and flag
/// say: "unread, Iris Takahashi, Planning meeting moved to 14:00, Thursday 4". `date` is
/// [`list_date_spoken`]'s.
pub fn row_name(unread: bool, flagged: bool, who: &str, subject: &str, date: &str) -> String {
    use azul_appkit::l10n::{t_args, Arg};
    let args = [
        ("who", Arg::from(who)),
        ("subject", Arg::from(subject)),
        ("date", Arg::from(date)),
    ];
    let name = t_args(if unread { "azmail-row-name-unread" } else { "azmail-row-name-read" }, &args);
    if flagged {
        t_args("azmail-row-name-flagged", &[("name", Arg::from(name))])
    } else {
        name
    }
}

/// What AzMail keeps of a folder's messages besides the server's flags: the read marks and
/// flags the user set here, by UID. A mark here wins over the server's flag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalFlags {
    pub format: String,
    pub version: u64,
    /// UID -> read (`true`) or unread (`false`).
    #[serde(default)]
    pub read: BTreeMap<u32, bool>,
    /// UID -> flagged for follow-up or not.
    #[serde(default)]
    pub flagged: BTreeMap<u32, bool>,
}

impl LocalFlags {
    pub fn create() -> LocalFlags {
        LocalFlags {
            format: FLAGS_FORMAT.to_string(),
            version: FLAGS_VERSION,
            read: BTreeMap::new(),
            flagged: BTreeMap::new(),
        }
    }

    /// The file's contents (pretty JSON, ending in a newline).
    pub fn to_json(&self) -> String {
        // Numbers and strings only: serializing cannot fail.
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Reads a flags file; `None` for anything that is not one this AzMail reads.
    pub fn from_json(text: &str) -> Option<LocalFlags> {
        let flags: LocalFlags = serde_json::from_str(text).ok()?;
        (flags.format == FLAGS_FORMAT && (1..=FLAGS_VERSION).contains(&flags.version))
            .then_some(flags)
    }

    /// Whether `entry` is read: AzMail's mark, else the server's `\Seen`.
    pub fn is_read(&self, entry: &IndexEntry) -> bool {
        self.read
            .get(&entry.uid)
            .copied()
            .unwrap_or_else(|| has_flag(entry, "\\Seen"))
    }

    /// Whether `entry` is flagged: AzMail's mark, else the server's `\Flagged`.
    pub fn is_flagged(&self, entry: &IndexEntry) -> bool {
        self.flagged
            .get(&entry.uid)
            .copied()
            .unwrap_or_else(|| has_flag(entry, "\\Flagged"))
    }
}

/// The messages of `entries` that are not read.
pub fn unread_count(entries: &[IndexEntry], flags: &LocalFlags) -> usize {
    entries.iter().filter(|e| !flags.is_read(e)).count()
}

/// Whether `entry` matches the search bar's text: every word of `query` is in its sender, recipients
/// or subject, ignoring case and diacritics (the PIM apps' rule, `azul_pim::search`). An empty
/// query matches everything.
pub fn matches_search(entry: &IndexEntry, query: &str) -> bool {
    azul_pim::search::Query::parse(query)
        .matches(&format!("{} {} {}", entry.from, entry.to, entry.subject))
}

/// `entries` by date (RFC 3339 sorts as text), newest first unless `newest_first` is false;
/// equal dates by UID the same way.
pub fn sort_by_date(entries: &mut [IndexEntry], newest_first: bool) {
    entries.sort_by(|a, b| {
        let order = (&a.date, a.uid).cmp(&(&b.date, b.uid));
        if newest_first {
            order.reverse()
        } else {
            order
        }
    });
}

/// One row of the list: a date group's header, or a message (its UID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    Group(DateGroup),
    Message(u32),
}

/// The list's rows: `entries` (already sorted) under their date groups in `tz`, a header before
/// the first message of each group. A message without a date is in Older.
pub fn grouped_rows<Tz: TimeZone>(entries: &[IndexEntry], today: NaiveDate, tz: &Tz) -> Vec<ListRow> {
    let mut rows = Vec::with_capacity(entries.len() + 8);
    let mut current: Option<DateGroup> = None;
    for entry in entries {
        let group = local_day(&entry.date, tz).map_or(DateGroup::Older, |day| date_group(day, today));
        if current != Some(group) {
            rows.push(ListRow::Group(group));
            current = Some(group);
        }
        rows.push(ListRow::Message(entry.uid));
    }
    rows
}

/// The rows (by number, ascending) that show the messages `uids`: where a selection is after the list was
/// built anew. A message that is not listed any more has none.
#[must_use]
pub fn rows_of(rows: &[ListRow], uids: &[u32]) -> Vec<u64> {
    let uids: std::collections::HashSet<u32> = uids.iter().copied().collect();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, ListRow::Message(uid) if uids.contains(uid)))
        .map(|(index, _)| index as u64)
        .collect()
}

/// A synced folder as the navigation pane needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    /// The folder's key (`inbox`, `Work.Projects`).
    pub key: String,
    /// Its decoded name, the hierarchy shown with `/` (`Work/Projects`).
    pub display: String,
    pub role: Role,
    pub unread: usize,
}

/// The name of the mailbox of the mail written without an account (`account::LOCAL_ID`) in the
/// navigation pane.
pub const LOCAL_FOLDERS: &str = "Local Folders";

/// The Outbox in the folder pane: the mail waiting to be sent (SEND's `<mailbox>/outbox/`),
/// listed like a folder. Never a synced folder's key: `folders::safe_segment` turns every `*`
/// into `_`.
pub const OUTBOX_KEY: &str = "*outbox";

/// The numbers in `new` of the messages that have the numbers `uids` in `old`, found by their files: the
/// Outbox numbers its rows anew each time it is read.
pub fn same_files(old: &[IndexEntry], uids: &[u32], new: &[IndexEntry]) -> Vec<u32> {
    let files: std::collections::HashSet<&str> = old
        .iter()
        .filter(|entry| uids.contains(&entry.uid))
        .map(|entry| entry.path.as_str())
        .collect();
    new.iter()
        .filter(|entry| files.contains(entry.path.as_str()))
        .map(|entry| entry.uid)
        .collect()
}

/// The Outbox as the folder pane shows it: its count is how many mails wait in it (Outlook's
/// "Outbox [1]").
pub fn outbox_folder(waiting: usize) -> FolderInfo {
    FolderInfo {
        key: OUTBOX_KEY.to_string(),
        display: String::from("Outbox"),
        role: Role::Other,
        unread: waiting,
    }
}

/// Local Folders show Drafts and Sent Items from the start - where mail written without an
/// account goes - also before anything is saved there.
pub fn with_local_folders(list: &mut Vec<FolderInfo>) {
    for role in [Role::Drafts, Role::Sent] {
        let Some(key) = role.key() else {
            continue;
        };
        if !list.iter().any(|f| f.key == key) {
            list.push(FolderInfo {
                key: key.to_string(),
                display: role.label().unwrap_or(key).to_string(),
                role,
                unread: 0,
            });
        }
    }
}

/// A folder in the tree: its key, its label, its unread count and the folders under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderNode {
    pub key: String,
    pub label: String,
    pub unread: usize,
    pub children: Vec<FolderNode>,
}

/// The name Outlook gives a special folder ("Sent Items", "Deleted Items", "Junk E-mail" - in
/// the window's language: `azmail-folder-<role>`, the English without the resources), or the
/// last segment of the folder's own name.
pub fn folder_label(role: Role, display: &str) -> String {
    let (what, special) = match role {
        Role::Inbox => ("folder-inbox", "Inbox"),
        Role::Drafts => ("folder-drafts", "Drafts"),
        Role::Sent => ("folder-sent", "Sent Items"),
        Role::Trash => ("folder-trash", "Deleted Items"),
        Role::Spam => ("folder-junk", "Junk E-mail"),
        Role::Archive => ("folder-archive", "Archive"),
        Role::All => ("folder-all", "All Mail"),
        Role::Flagged => ("folder-flagged", "Flagged"),
        Role::Other => {
            let last = display.rsplit('/').next().unwrap_or(display);
            return if last.is_empty() { display } else { last }.to_string();
        }
    };
    azul_appkit::l10n::app_word("AzMail", what, special)
}

/// The Outbox's name in the folder pane (in the window's language).
#[must_use]
pub fn outbox_label() -> String {
    azul_appkit::l10n::app_word("AzMail", "folder-outbox", "Outbox")
}

/// [`LOCAL_FOLDERS`] in the window's language.
#[must_use]
pub fn local_folders() -> String {
    azul_appkit::l10n::app_word("AzMail", "local-folders", LOCAL_FOLDERS)
}

/// A folder's name in the pane: the Outbox's, a special folder's, or its own.
#[must_use]
pub fn label_of(folder: &FolderInfo) -> String {
    if folder.key == OUTBOX_KEY {
        outbox_label()
    } else {
        folder_label(folder.role, &folder.display)
    }
}

/// Outlook's order for the special folders: Inbox, Drafts, Sent Items, Deleted Items, Junk
/// E-mail, Archive, All Mail, Flagged; every other folder after them, by name.
pub fn role_rank(role: Role) -> u8 {
    match role {
        Role::Inbox => 0,
        Role::Drafts => 1,
        Role::Sent => 2,
        Role::Trash => 3,
        Role::Spam => 4,
        Role::Archive => 5,
        Role::All => 6,
        Role::Flagged => 7,
        Role::Other => 8,
    }
}

/// The folders as a tree: `A/B` (key `A.B`) under `A` when `A` is synced too, else at the top
/// level under its full name; siblings in Outlook's order ([`role_rank`], then by label).
pub fn folder_tree(folders: &[FolderInfo]) -> Vec<FolderNode> {
    // Each folder's parent: its nearest ancestor key (`A.B.C` -> `A.B`, else `A`) that is synced.
    let parent_of = |folder: &FolderInfo| -> Option<(usize, String)> {
        if folder.role != Role::Other {
            return None;
        }
        let segments: Vec<&str> = folder.key.split('.').collect();
        (1..segments.len()).rev().find_map(|depth| {
            let candidate = segments[..depth].join(".");
            folders
                .iter()
                .position(|f| f.key == candidate)
                .map(|at| (at, segments[depth..].join("/")))
        })
    };
    let mut children: BTreeMap<Option<usize>, Vec<(usize, String)>> = BTreeMap::new();
    for (i, folder) in folders.iter().enumerate() {
        let (parent, label) = match parent_of(folder) {
            Some((at, rest)) => {
                // The part of the name below the parent, as the display spells it.
                let shown: Vec<&str> = folder.display.split('/').collect();
                let depth = rest.split('/').count();
                let label = if shown.len() >= depth {
                    shown[shown.len() - depth..].join("/")
                } else {
                    rest
                };
                (Some(at), label)
            }
            None if folder.key == OUTBOX_KEY => (None, outbox_label()),
            None if folder.role == Role::Other => (None, folder.display.clone()),
            None => (None, folder_label(folder.role, &folder.display)),
        };
        children.entry(parent).or_default().push((i, label));
    }
    fn build(
        parent: Option<usize>,
        folders: &[FolderInfo],
        children: &BTreeMap<Option<usize>, Vec<(usize, String)>>,
    ) -> Vec<FolderNode> {
        let mut nodes: Vec<FolderNode> = children
            .get(&parent)
            .map(|list| {
                list.iter()
                    .map(|(i, label)| FolderNode {
                        key: folders[*i].key.clone(),
                        label: label.clone(),
                        unread: folders[*i].unread,
                        children: build(Some(*i), folders, children),
                    })
                    .collect()
            })
            .unwrap_or_default();
        nodes.sort_by(|a, b| {
            let rank = |n: &FolderNode| {
                folders
                    .iter()
                    .find(|f| f.key == n.key)
                    .map_or(u8::MAX, |f| role_rank(f.role))
            };
            (rank(a), a.label.to_lowercase()).cmp(&(rank(b), b.label.to_lowercase()))
        });
        nodes
    }
    build(None, folders, &children)
}

/// The keys of `nodes` in depth-first order: the tree view numbers its rows that way, the
/// account's own row (the root) first, so row `i` is `keys[i - 1]`.
pub fn preorder_keys(nodes: &[FolderNode]) -> Vec<String> {
    let mut keys = Vec::new();
    fn walk(nodes: &[FolderNode], keys: &mut Vec<String>) {
        for node in nodes {
            keys.push(node.key.clone());
            walk(&node.children, keys);
        }
    }
    walk(nodes, &mut keys);
    keys
}

/// Outlook's Favorites: the Inbox and Sent Items, when they are synced.
pub fn favorites(folders: &[FolderInfo]) -> Vec<FolderNode> {
    [Role::Inbox, Role::Sent]
        .into_iter()
        .filter_map(|role| {
            folders.iter().find(|f| f.role == role).map(|f| FolderNode {
                key: f.key.clone(),
                label: folder_label(role, &f.display),
                unread: f.unread,
                children: Vec::new(),
            })
        })
        .collect()
}

/// What the Outbox's row says of a mail in it instead of its date: why it waits and when it
/// goes - "Next try 14:05 (2 tries)" while some recipients are pending (`now` past the next
/// try: it goes with the next Send / Receive), "Not sent (3 tries)" once nobody got it, and who did
/// not get it when others did.
pub fn outbox_line<Tz: TimeZone>(
    entry: &crate::send::OutboxEntry,
    now: i64,
    today: NaiveDate,
    tz: &Tz,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    use azul_appkit::l10n::{t, t_args, Arg};
    let refused: Vec<&str> = entry.refused().map(|r| r.address.as_str()).collect();
    if let Some(first) = refused.first().filter(|_| refused.len() < entry.recipients.len()) {
        return t_args(
            "azmail-outbox-refused",
            &[("count", Arg::from(refused.len())), ("who", Arg::from(*first))],
        );
    }
    match entry.state {
        // Everyone has it, the copy in Sent Items is missing.
        crate::send::OutboxState::Failed if refused.is_empty() => t("azmail-outbox-unfiled"),
        crate::send::OutboxState::Failed => {
            t_args("azmail-outbox-failed", &[("attempts", Arg::from(entry.attempts))])
        }
        crate::send::OutboxState::Queued if entry.next_attempt <= now => t("azmail-outbox-next-sync"),
        crate::send::OutboxState::Queued => t_args(
            "azmail-outbox-next-try",
            &[
                (
                    "when",
                    Arg::from(list_date(
                        &crate::message::rfc3339_utc(entry.next_attempt),
                        today,
                        tz,
                    )),
                ),
                ("attempts", Arg::from(entry.attempts)),
            ],
        ),
    }
}

#[cfg(test)]
#[path = "listing_selection_test.rs"]
mod listing_selection_test;

#[cfg(test)]
mod tests {
    use chrono::Weekday;

    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn entry(uid: u32, date: &str, flags: &[&str]) -> IndexEntry {
        IndexEntry {
            uid,
            message_id: format!("m{uid}@example.org"),
            date: date.to_string(),
            from: format!("Sender {uid} <s{uid}@example.org>"),
            to: String::from("ada@example.org"),
            subject: format!("Subject {uid}"),
            flags: flags.iter().map(|f| f.to_string()).collect(),
            size: 100,
            path: format!("mail/inbox/2026/09/{uid}.eml"),
            remote: String::new(),
            on_drive_since: None,
            references: Vec::new(),
            vouch: None,
        }
    }

    fn info(key: &str, display: &str, unread: usize) -> FolderInfo {
        FolderInfo {
            key: key.to_string(),
            display: display.to_string(),
            role: Role::of_key(key),
            unread,
        }
    }

    // Thursday, 1 October 2026.
    const TODAY: (i32, u32, u32) = (2026, 10, 1);

    fn today() -> NaiveDate {
        day(TODAY.0, TODAY.1, TODAY.2)
    }

    #[test]
    fn the_date_groups_follow_outlook_from_today_back() {
        let t = today();
        assert_eq!(date_group(t, t), DateGroup::Today);
        assert_eq!(date_group(day(2026, 10, 2), t), DateGroup::Today, "a clock ahead");
        assert_eq!(date_group(day(2026, 9, 30), t), DateGroup::Yesterday);
        // This week started on Monday 28 September.
        assert_eq!(date_group(day(2026, 9, 29), t), DateGroup::Weekday(Weekday::Tue));
        assert_eq!(date_group(day(2026, 9, 28), t), DateGroup::Weekday(Weekday::Mon));
        assert_eq!(date_group(day(2026, 9, 27), t), DateGroup::LastWeek);
        assert_eq!(date_group(day(2026, 9, 21), t), DateGroup::LastWeek);
        assert_eq!(date_group(day(2026, 9, 20), t), DateGroup::TwoWeeksAgo);
        assert_eq!(date_group(day(2026, 9, 14), t), DateGroup::TwoWeeksAgo);
        assert_eq!(date_group(day(2026, 9, 13), t), DateGroup::ThreeWeeksAgo);
        assert_eq!(date_group(day(2026, 9, 7), t), DateGroup::ThreeWeeksAgo);
        assert_eq!(date_group(day(2026, 9, 6), t), DateGroup::LastMonth);
        assert_eq!(date_group(day(2026, 9, 1), t), DateGroup::LastMonth);
        assert_eq!(date_group(day(2026, 8, 31), t), DateGroup::Older);
        assert_eq!(date_group(day(1999, 1, 1), t), DateGroup::Older);
    }

    #[test]
    fn on_a_monday_yesterday_is_last_week_s_sunday_and_no_weekday_group_exists() {
        let monday = day(2026, 9, 28);
        assert_eq!(date_group(day(2026, 9, 27), monday), DateGroup::Yesterday);
        assert_eq!(date_group(day(2026, 9, 26), monday), DateGroup::LastWeek);
    }

    #[test]
    fn the_group_labels_are_outlooks() {
        assert_eq!(DateGroup::Today.label(), "Today");
        assert_eq!(DateGroup::Yesterday.label(), "Yesterday");
        assert_eq!(DateGroup::Weekday(Weekday::Mon).label(), "Monday");
        assert_eq!(DateGroup::Weekday(Weekday::Wed).label(), "Wednesday");
        assert_eq!(DateGroup::LastWeek.label(), "Last Week");
        assert_eq!(DateGroup::TwoWeeksAgo.label(), "Two Weeks Ago");
        assert_eq!(DateGroup::ThreeWeeksAgo.label(), "Three Weeks Ago");
        assert_eq!(DateGroup::LastMonth.label(), "Last Month");
        assert_eq!(DateGroup::Older.label(), "Older");
    }

    #[test]
    fn the_date_column_shows_the_time_today_the_weekday_this_week_and_the_date_before() {
        let _words = crate::l10n::in_english();
        let berlin = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let t = today();
        assert_eq!(list_date("2026-10-01T08:42:00Z", t, &berlin), "10:42");
        assert_eq!(list_date("2026-09-30T19:12:00Z", t, &berlin), "Wed 21:12");
        assert_eq!(list_date("2026-09-28T06:00:00Z", t, &berlin), "Mon 08:00");
        // The old rows said "2026-09-27" here; the short dates have their own test below.
        assert_eq!(list_date("2026-09-27T06:00:00Z", t, &berlin), "Sun 27");
        // 23:30 UTC on the 30th is already the 1st in Berlin: today.
        assert_eq!(list_date("2026-09-30T23:30:00Z", t, &berlin), "01:30");
        assert_eq!(list_date("", t, &berlin), "");
        assert_eq!(list_date("soon", t, &berlin), "soon");
        assert_eq!(local_day("2026-09-30T23:30:00Z", &berlin), Some(day(2026, 10, 1)));
        assert_eq!(local_day("nope", &berlin), None);
    }

    /// Today is Thursday 1 October 2026: this week began on Monday 28 September.
    #[test]
    fn the_date_column_is_a_short_date_before_this_week_in_english() {
        let _words = crate::l10n::in_english();
        let utc = chrono::Utc;
        let t = today();
        // Last Week: the weekday and the day.
        assert_eq!(list_date("2026-09-27T06:00:00Z", t, &utc), "Sun 27");
        assert_eq!(list_date("2026-09-21T06:00:00Z", t, &utc), "Mon 21", "the first day of last week");
        // Before that: the day and the month, with no year in this year.
        assert_eq!(list_date("2026-09-20T06:00:00Z", t, &utc), "20 Sep");
        assert_eq!(list_date("2026-01-07T06:00:00Z", t, &utc), "7 Jan");
        // Another year: with the year.
        assert_eq!(list_date("2025-12-07T06:00:00Z", t, &utc), "7 Dec 2025");
        // The ISO date is gone from every row.
        for date in ["2026-09-27T06:00:00Z", "2026-09-20T06:00:00Z", "2025-12-07T06:00:00Z"] {
            assert!(!list_date(date, t, &utc).contains('-'), "{date}");
        }
    }

    #[test]
    fn the_date_column_is_a_short_date_before_this_week_in_german() {
        let utc = chrono::Utc;
        let _words = crate::l10n::in_english();
        let _language = azul_appkit::l10n::set_locale("de-DE");
        let t = today();
        assert_eq!(list_date("2026-10-01T08:42:00Z", t, &utc), "08:42");
        assert_eq!(list_date("2026-09-30T19:12:00Z", t, &utc), "Mi 19:12");
        assert_eq!(list_date("2026-09-27T06:00:00Z", t, &utc), "So. 27.");
        assert_eq!(list_date("2026-09-20T06:00:00Z", t, &utc), "20. Sept.");
        assert_eq!(list_date("2025-12-07T06:00:00Z", t, &utc), "7. Dez. 2025");
        let _language = azul_appkit::l10n::set_locale("en-US");
    }

    #[test]
    fn the_spoken_date_has_the_names_in_full_and_the_stamp_has_the_whole_date() {
        let _words = crate::l10n::in_english();
        let berlin = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let t = today();
        assert_eq!(list_date_spoken("2026-10-01T08:42:00Z", t, &berlin), "10:42");
        assert_eq!(list_date_spoken("2026-09-30T19:12:00Z", t, &berlin), "Wednesday 21:12");
        assert_eq!(list_date_spoken("2026-09-27T06:00:00Z", t, &berlin), "Sunday 27");
        assert_eq!(list_date_spoken("2026-09-20T06:00:00Z", t, &berlin), "20 September");
        assert_eq!(list_date_spoken("2025-12-07T06:00:00Z", t, &berlin), "7 December 2025");
        assert_eq!(list_date_spoken("soon", t, &berlin), "soon");
        assert_eq!(
            list_date_stamp("2026-09-27T06:00:00Z", &berlin).as_deref(),
            Some("Sunday, 27 September 2026, 08:00")
        );
        assert_eq!(list_date_stamp("soon", &berlin), None);
        let _language = azul_appkit::l10n::set_locale("de-DE");
        assert_eq!(list_date_spoken("2026-09-27T06:00:00Z", t, &berlin), "Sonntag, 27.");
        assert_eq!(
            list_date_stamp("2026-09-27T06:00:00Z", &berlin).as_deref(),
            Some("Sonntag, 27. September 2026, 08:00 Uhr")
        );
        let _language = azul_appkit::l10n::set_locale("en-US");
    }

    #[test]
    fn a_rows_name_keeps_who_what_when_and_whether_it_is_unread_or_flagged() {
        let _words = crate::l10n::in_english();
        assert_eq!(
            row_name(true, false, "Iris Takahashi", "Planning meeting moved to 14:00", "Thursday 4"),
            "unread, Iris Takahashi, Planning meeting moved to 14:00, Thursday 4"
        );
        assert_eq!(
            row_name(false, false, "Iris Takahashi", "Planning meeting moved to 14:00", "Thursday 4"),
            "Iris Takahashi, Planning meeting moved to 14:00, Thursday 4"
        );
        assert_eq!(
            row_name(true, true, "Iris", "Hello", "10:42"),
            "unread, Iris, Hello, 10:42, flagged"
        );
        let _language = azul_appkit::l10n::set_locale("de-DE");
        assert_eq!(
            row_name(true, true, "Iris", "Hallo", "10:42"),
            "ungelesen, Iris, Hallo, 10:42, markiert"
        );
        let _language = azul_appkit::l10n::set_locale("en-US");
    }

    #[test]
    fn the_rows_are_the_messages_under_a_header_per_date_group() {
        let utc = chrono::Utc;
        let mut entries = vec![
            entry(1, "2026-09-01T10:00:00Z", &[]),
            entry(2, "2026-10-01T09:00:00Z", &[]),
            entry(3, "2026-09-30T09:00:00Z", &[]),
            entry(4, "2026-10-01T07:00:00Z", &[]),
            entry(5, "", &[]),
        ];
        sort_by_date(&mut entries, true);
        assert_eq!(
            entries.iter().map(|e| e.uid).collect::<Vec<_>>(),
            vec![2, 4, 3, 1, 5],
            "newest first, a message without a date last"
        );
        assert_eq!(
            grouped_rows(&entries, today(), &utc),
            vec![
                ListRow::Group(DateGroup::Today),
                ListRow::Message(2),
                ListRow::Message(4),
                ListRow::Group(DateGroup::Yesterday),
                ListRow::Message(3),
                ListRow::Group(DateGroup::LastMonth),
                ListRow::Message(1),
                ListRow::Group(DateGroup::Older),
                ListRow::Message(5),
            ]
        );
        sort_by_date(&mut entries, false);
        assert_eq!(
            entries.iter().map(|e| e.uid).collect::<Vec<_>>(),
            vec![5, 1, 3, 4, 2],
            "oldest first"
        );
        assert!(grouped_rows(&[], today(), &utc).is_empty());
    }

    #[test]
    fn a_local_mark_wins_over_the_servers_flag() {
        let seen = entry(1, "", &["\\Seen"]);
        let unseen = entry(2, "", &[]);
        let flagged = entry(3, "", &["\\Flagged", "\\Seen"]);
        let mut flags = LocalFlags::create();
        assert!(flags.is_read(&seen) && !flags.is_read(&unseen));
        assert!(flags.is_flagged(&flagged) && !flags.is_flagged(&seen));
        assert_eq!(unread_count(&[seen.clone(), unseen.clone(), flagged.clone()], &flags), 1);
        flags.read.insert(2, true);
        flags.read.insert(1, false);
        flags.flagged.insert(3, false);
        flags.flagged.insert(1, true);
        assert!(flags.is_read(&unseen), "opened here");
        assert!(!flags.is_read(&seen), "marked unread here");
        assert!(!flags.is_flagged(&flagged) && flags.is_flagged(&seen));
        assert_eq!(unread_count(&[seen, unseen, flagged], &flags), 1);
    }

    #[test]
    fn the_local_flags_file_round_trips_and_rejects_other_files() {
        let mut flags = LocalFlags::create();
        flags.read.insert(7, true);
        flags.flagged.insert(9, true);
        let text = flags.to_json();
        assert!(text.contains("\"azmail.flags\"") && text.ends_with('\n'), "{text}");
        assert_eq!(LocalFlags::from_json(&text), Some(flags));
        assert_eq!(LocalFlags::from_json("{}"), None);
        assert_eq!(LocalFlags::from_json("not json"), None);
        assert_eq!(
            LocalFlags::from_json(r#"{"format":"azmail.flags","version":99}"#),
            None,
            "a newer version is not read"
        );
        assert_eq!(flags_key("inbox"), "mail/inbox/flags.json");
    }

    #[test]
    fn the_search_box_matches_every_word_in_sender_recipients_or_subject() {
        let e = IndexEntry {
            from: String::from("Ben Okafor <ben@example.org>"),
            to: String::from("ada@example.org"),
            subject: String::from("Re: Garden plan for October"),
            ..entry(1, "", &[])
        };
        assert!(matches_search(&e, ""));
        assert!(matches_search(&e, "garden"));
        assert!(matches_search(&e, "OKAFOR october"));
        assert!(matches_search(&e, "ada@"));
        assert!(!matches_search(&e, "garden november"));
    }

    #[test]
    fn the_search_box_ignores_diacritics_as_the_address_book_does() {
        // AzContacts finds "Krüger" for "kruger"; the message list did not.
        let e = IndexEntry {
            from: String::from("Jürgen Krüger <jk@example.org>"),
            to: String::from("ada@example.org"),
            subject: String::from("Café opening"),
            ..entry(1, "", &[])
        };
        assert!(matches_search(&e, "kruger"));
        assert!(matches_search(&e, "JURGEN cafe"));
        assert!(matches_search(&e, "Krüger"));
        assert!(!matches_search(&e, "kruger closing"));
    }

    #[test]
    fn special_folders_take_outlooks_names_and_order() {
        let _words = crate::l10n::in_english();
        assert_eq!(folder_label(Role::Inbox, "INBOX"), "Inbox");
        assert_eq!(folder_label(Role::Sent, "Sent"), "Sent Items");
        assert_eq!(folder_label(Role::Trash, "Trash"), "Deleted Items");
        assert_eq!(folder_label(Role::Spam, "Spam"), "Junk Email");
        assert_eq!(folder_label(Role::Drafts, "Entwürfe"), "Drafts");
        assert_eq!(folder_label(Role::Other, "Work/Projects"), "Projects");
        assert_eq!(folder_label(Role::Other, "Receipts"), "Receipts");
        assert!(role_rank(Role::Inbox) < role_rank(Role::Drafts));
        assert!(role_rank(Role::Drafts) < role_rank(Role::Sent));
        assert!(role_rank(Role::Sent) < role_rank(Role::Trash));
        assert!(role_rank(Role::Trash) < role_rank(Role::Spam));
        assert!(role_rank(Role::Flagged) < role_rank(Role::Other));
    }

    #[test]
    fn the_folder_tree_nests_children_and_orders_like_outlook() {
        let _words = crate::l10n::in_english();
        let folders = vec![
            info("Work.Projects", "Work/Projects", 1),
            info("spam", "Spam", 4),
            info("Receipts", "Receipts", 0),
            info("sent", "Sent", 0),
            info("Work", "Work", 2),
            info("inbox", "INBOX", 3),
            info("Lonely.Child", "Lonely/Child", 0),
            info("drafts", "Drafts", 0),
        ];
        let tree = folder_tree(&folders);
        let top: Vec<(&str, &str, usize)> = tree
            .iter()
            .map(|n| (n.key.as_str(), n.label.as_str(), n.unread))
            .collect();
        assert_eq!(
            top,
            vec![
                ("inbox", "Inbox", 3),
                ("drafts", "Drafts", 0),
                ("sent", "Sent Items", 0),
                ("spam", "Junk Email", 4),
                ("Lonely.Child", "Lonely/Child", 0),
                ("Receipts", "Receipts", 0),
                ("Work", "Work", 2),
            ]
        );
        let work = tree.iter().find(|n| n.key == "Work").unwrap();
        assert_eq!(
            work.children,
            vec![FolderNode {
                key: String::from("Work.Projects"),
                label: String::from("Projects"),
                unread: 1,
                children: Vec::new(),
            }]
        );
        assert_eq!(
            preorder_keys(&tree),
            vec!["inbox", "drafts", "sent", "spam", "Lonely.Child", "Receipts", "Work", "Work.Projects"]
        );
    }

    #[test]
    fn the_favorites_are_the_inbox_and_sent_items() {
        let _words = crate::l10n::in_english();
        let folders = vec![info("sent", "Sent", 0), info("Work", "Work", 2), info("inbox", "INBOX", 5)];
        let fav = favorites(&folders);
        assert_eq!(
            fav.iter().map(|n| (n.key.as_str(), n.label.as_str(), n.unread)).collect::<Vec<_>>(),
            vec![("inbox", "Inbox", 5), ("sent", "Sent Items", 0)]
        );
        assert!(favorites(&[info("Work", "Work", 0)]).is_empty());
    }

    /// Local Folders show Drafts and Sent Items before anything is saved there, and the Outbox
    /// with the count of the mail waiting in it, after the special folders.
    #[test]
    fn local_folders_list_drafts_sent_items_and_the_outbox() {
        let _words = crate::l10n::in_english();
        let mut list = Vec::new();
        with_local_folders(&mut list);
        list.push(outbox_folder(2));
        let tree = folder_tree(&list);
        assert_eq!(
            tree.iter()
                .map(|n| (n.key.as_str(), n.label.as_str(), n.unread))
                .collect::<Vec<_>>(),
            vec![("drafts", "Drafts", 0), ("sent", "Sent Items", 0), (OUTBOX_KEY, "Outbox", 2)]
        );
        // A saved draft's folder (with its unread count) is not listed twice.
        let mut saved = vec![info("drafts", "Drafts", 1)];
        with_local_folders(&mut saved);
        assert_eq!(saved.iter().filter(|f| f.key == "drafts").count(), 1);
        assert_eq!(saved[0].unread, 1);
        // No synced folder can take the Outbox's key.
        assert_ne!(crate::folders::safe_segment(OUTBOX_KEY), OUTBOX_KEY);
        assert_eq!(Role::of_key(OUTBOX_KEY), Role::Other);
    }

    /// The Outbox says of each mail why it waits and when it goes, not when it was written.
    #[test]
    fn an_outbox_mail_says_why_it_waits_and_when_it_goes() {
        let _words = crate::l10n::in_english();
        let today = day(2026, 10, 19);
        let noon = chrono::Utc.with_ymd_and_hms(2026, 10, 19, 12, 0, 0).unwrap().timestamp();
        let mut entry: crate::send::OutboxEntry = serde_json::from_value(serde_json::json!({
            "format": "azmail-outbox", "version": 1, "id": "a", "message_id": "m@x",
            "from": "ada@example.org", "subject": "Hi", "created": noon - 600, "attempts": 2,
            "last_attempt": noon - 60, "next_attempt": noon + 3600, "state": "queued",
            "recipients": []
        }))
        .unwrap();
        let line = outbox_line(&entry, noon, today, &chrono::Utc);
        assert!(line.contains("13:00") && line.contains('2'), "{line}");
        assert_eq!(
            outbox_line(&entry, noon + 3600, today, &chrono::Utc),
            azul_appkit::l10n::t("azmail-outbox-next-sync")
        );
        entry.state = crate::send::OutboxState::Failed;
        let recipient = |address: &str, state: &str| -> crate::send::RecipientState {
            serde_json::from_value(serde_json::json!({ "address": address, "state": state })).unwrap()
        };
        entry.recipients = vec![recipient("ben@example.org", "failed")];
        assert!(outbox_line(&entry, noon, today, &chrono::Utc).contains('2'), "nobody got it");
        entry.recipients.push(recipient("cleo@example.org", "sent"));
        assert_eq!(outbox_line(&entry, noon, today, &chrono::Utc), "Not delivered to ben@example.org");
        entry.recipients.remove(0);
        assert_eq!(outbox_line(&entry, noon, today, &chrono::Utc), "Sent, copy missing");
    }
}
