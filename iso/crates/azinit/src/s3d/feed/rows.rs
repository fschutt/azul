//! The table `feed` in `meta.db`, and every question of the feed to that database.
//!
//! A row is one event of the registry, in the bytes in which it goes to a device. Two rows never say the same
//! thing twice: the team log has a new entry, and an hour later one more. A device that slept through both
//! reads the log from where it stopped, so the second row takes the place of the first ([`key_of`]). That
//! way the table has one row for each device, space or key that something was said about, and not one for
//! each thing that ever happened.
//!
//! Only what was taken back has no such end: one row for each device that was ever thrown out. Of these the
//! newest [`ENDED_MOST`] of an account stay, and `feed_floor` says up to which place some are gone. Whoever comes with an
//! older one hears "read everything again" ([`page`]).

use azlin_content::pack::pack_name;
use azlin_proto::hex_decode;
use azlin_proto::outcome::Read;
use azlin_regbase::{
    AccountId, DeviceId, LogIndex, MemberId, MetaGroupEpoch, MetaGroupId, PeerAddress, SpaceId,
};
use azlin_registry::events::{Audience, DerivedEvent, EventKind, EventSubject, LogSubject};
use azlin_wire::body::Body;
use azlin_wire::ids::{HeadNumber, ObjectName, RequestId};
use azlin_wire::values::Amount;
use azlin_wire::verbs::{Ended, KeyOwner, News, ObjectClass, Position, Subject, WatchNews};
use rusqlite::{params, Connection, OptionalExtension};

use super::{Part, Parts, Scope};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::native::mark::Mark;
use crate::s3d::native::names::{what_lies_at, Lies, Place, Shelf};

/// `until` is the end of an address, null for everything else.
pub const SCHEMA: &str = "
create table if not exists feed(
  scope blob not null, same blob not null, idx integer not null, account blob not null, whom blob not null,
  ended integer not null, until integer, news blob not null,
  primary key(scope, same)) without rowid;
create index if not exists feed_idx on feed(idx, scope);
create index if not exists feed_scope on feed(scope, idx);
create index if not exists feed_ended on feed(scope, idx) where ended = 1;
create index if not exists feed_until on feed(until) where until is not null;
create index if not exists feed_account on feed(account);
create table if not exists feed_floor(scope blob primary key not null, idx integer not null) without rowid;
";

/// How many rows about something that was taken back an account keeps.
pub const ENDED_MOST: u32 = 1_000;

/// How many rows of one scope are read at a time. Rows of one entry are never torn apart.
const ROWS_MOST: u32 = 256;

/// How many versions of objects a round reads at a time.
pub const VERSIONS_MOST: u32 = 4_096;

type Result<T> = std::result::Result<T, MetaError>;

fn to_sql(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

fn from_sql(number: i64) -> LogIndex {
    LogIndex::new(u64::try_from(number).unwrap_or(0))
}

fn damaged(what: &str) -> MetaError {
    MetaError::Encoding(format!("the table feed: {what}"))
}

// ---- writing ----

/// Whether a newer row takes the place of this one, or a certain number of them stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stays {
    UntilTheNextOne,
    /// One of the last [`ENDED_MOST`].
    AsOneOfMany,
}

/// A row that is about to be written.
struct Line {
    scope: Scope,
    whom: Audience,
    news: News,
}

/// Writes down what the devices are to hear of an entry. It has to run in the transaction of that entry: a server
/// that stopped between the two would have the change, and would never tell it.
///
/// # Errors
/// The database did not take it. The caller gives up the whole transaction.
pub fn write(tx: &Connection, events: &[DerivedEvent]) -> Result<()> {
    for event in events {
        for line in lines_of(event) {
            put(tx, event, &line)?;
        }
    }
    Ok(())
}

/// Takes out everything about an account that is gone for good.
///
/// # Errors
/// The database did not take it.
pub fn forget(tx: &Connection, account: &AccountId) -> Result<()> {
    tx.execute(
        "delete from feed where account = ?1",
        params![account.as_bytes()],
    )?;
    tx.execute(
        "delete from feed_floor where scope = ?1",
        params![bytes_of(&Scope::Account(*account))],
    )?;
    Ok(())
}

/// What is told of an event, and where.
fn lines_of(event: &DerivedEvent) -> Vec<Line> {
    let told = |news: News| {
        vec![Line {
            scope: Scope::Account(event.account),
            whom: event.audience,
            news,
        }]
    };
    match &event.subject {
        // one sign-in of a device was ended. The device hears it when it renews its credential, and the
        // connection that is open ends by itself: the right is asked again before each piece of news
        EventSubject::Family(_) => Vec::new(),
        // no device erases itself because a server says so. It reads the signed entry that takes it out
        EventSubject::Device(_) if event.kind == EventKind::WipeRequested => Vec::new(),
        EventSubject::Device(device) => told(News::Revoked {
            what: Ended::Device { device: *device },
        }),
        EventSubject::Member(member) => told(News::Revoked {
            what: Ended::Member { member: *member },
        }),
        EventSubject::TeamLog { seq, op, subject } => told(News::TeamLog {
            account: event.account,
            seq: *seq,
            op: op.clone(),
            subject: match subject {
                LogSubject::Account => Subject::Account,
                LogSubject::Member(member) => Subject::Member { member: *member },
                LogSubject::Device(device) => Subject::Device { device: *device },
            },
        }),
        EventSubject::Space(space) => of_space(event, *space),
        EventSubject::SpaceKey { space, epoch } => told(News::KeyEpoch {
            of: KeyOwner::Space { space: *space },
            epoch: *epoch,
        }),
        EventSubject::GroupKey { group, epoch } => told(News::KeyEpoch {
            of: KeyOwner::Group { group: *group },
            epoch: *epoch,
        }),
        EventSubject::Policy(epoch) => told(News::PolicyChanged { epoch: *epoch }),
        EventSubject::Peer(address) => told(News::PeerOnline {
            address: address.clone(),
        }),
        EventSubject::Link {
            space,
            link,
            downloads,
        } => vec![Line {
            scope: Scope::Space(*space),
            whom: Audience::AllDevicesOfAccount,
            news: News::LinkUsed {
                link: *link,
                downloads: Amount::of(*downloads),
            },
        }],
    }
}

/// An event of a space goes to whoever listens to the space. When it is about certain people, they hear it
/// as well when they do not know the space yet: Bob was let into it a second ago.
fn of_space(event: &DerivedEvent, space: SpaceId) -> Vec<Line> {
    let by_itself = [
        EventKind::HeadChanged,
        EventKind::ObjectsWritten,
        EventKind::InboxItem,
    ];
    if by_itself.contains(&event.kind) {
        // the object that was written says it, and says it better: with its number
        return Vec::new();
    }
    let news = News::SpaceLog { space };
    let mut lines = vec![Line {
        scope: Scope::Space(space),
        whom: Audience::AllDevicesOfAccount,
        news: news.clone(),
    }];
    match event.audience {
        Audience::AllDevicesOfAccount => {}
        Audience::AccountAdmins
        | Audience::MemberDevices(_)
        | Audience::Device(_)
        | Audience::AdminsAndMemberDevices(_) => lines.push(Line {
            scope: Scope::Account(event.account),
            whom: event.audience,
            news,
        }),
    }
    lines
}

fn put(tx: &Connection, event: &DerivedEvent, line: &Line) -> Result<()> {
    let Some((same, stays)) = key_of(&line.news, &line.whom) else {
        return Err(damaged("news that is not kept"));
    };
    let mut until = None;
    if let News::PeerOnline { address } = &line.news {
        clear_addresses(tx, address)?;
        until = Some(to_sql(address.until.as_secs()));
    }
    let news = WatchNews {
        at: place(event.index, MetaGroupEpoch::ZERO),
        news: line.news.clone(),
    };
    let news = news
        .write()
        .map_err(|why| damaged(&format!("news that cannot be written: {why}")))?;
    let scope = bytes_of(&line.scope);
    tx.execute(
        "insert or replace into feed(scope, same, idx, account, whom, ended, until, news) values(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            scope,
            same,
            to_sql(event.index.get()),
            event.account.as_bytes(),
            whom_to_bytes(&line.whom),
            matches!(stays, Stays::AsOneOfMany),
            until,
            news
        ],
    )?;
    match stays {
        Stays::UntilTheNextOne => Ok(()),
        Stays::AsOneOfMany => shorten(tx, &scope),
    }
}

/// Takes out the addresses whose time is over. The registry takes no address that counts for more than an hour from
/// now, so whatever ended an hour before the end of the new one has ended.
fn clear_addresses(tx: &Connection, new: &PeerAddress) -> Result<()> {
    let over = new
        .until
        .as_secs()
        .saturating_sub(PeerAddress::MOST.as_secs());
    tx.execute("delete from feed where until <= ?1", params![to_sql(over)])?;
    Ok(())
}

/// Keeps the newest [`ENDED_MOST`] rows of what was taken back, and writes down where the others ended.
fn shorten(tx: &Connection, scope: &[u8]) -> Result<()> {
    let last_to_go: Option<i64> = tx
        .query_row(
            "select idx from feed where scope = ?1 and ended = 1 order by idx desc limit 1 offset ?2",
            params![scope, ENDED_MOST],
            |row| row.get(0),
        )
        .optional()?;
    let Some(last_to_go) = last_to_go else {
        return Ok(());
    };
    tx.execute(
        "delete from feed where scope = ?1 and ended = 1 and idx <= ?2",
        params![scope, last_to_go],
    )?;
    tx.execute(
        "insert into feed_floor(scope, idx) values(?1, ?2) on conflict(scope) do update set idx = max(idx, excluded.idx)",
        params![scope, last_to_go],
    )?;
    Ok(())
}

/// Which older row this one makes needless. `None`: it is no news of the registry.
///
/// Whom it is for belongs to it. Bob's phone was taken in, and then Carol's: whoever forgot the first row for
/// the second would never tell Bob.
fn key_of(news: &News, whom: &Audience) -> Option<(Vec<u8>, Stays)> {
    use Stays::{AsOneOfMany, UntilTheNextOne};
    let (kind, about, stays): (u8, Vec<u8>, Stays) = match news {
        News::TeamLog { .. } => (2, Vec::new(), UntilTheNextOne),
        News::SpaceLog { space } => (3, space.as_bytes().to_vec(), UntilTheNextOne),
        News::Revoked { what } => match what {
            Ended::Device { device } => (4, device.as_bytes().to_vec(), AsOneOfMany),
            Ended::Member { member } => (5, member.as_bytes().to_vec(), AsOneOfMany),
        },
        News::KeyEpoch { of, .. } => match of {
            KeyOwner::Space { space } => (6, space.as_bytes().to_vec(), UntilTheNextOne),
            KeyOwner::Group { group } => (7, group.as_bytes().to_vec(), UntilTheNextOne),
        },
        News::PolicyChanged { .. } => (8, Vec::new(), UntilTheNextOne),
        News::PeerOnline { address } => (9, address.device.as_bytes().to_vec(), UntilTheNextOne),
        News::LinkUsed { link, .. } => (10, link.to_string().into_bytes(), UntilTheNextOne),
        News::HeadChanged { .. }
        | News::InboxItem { .. }
        | News::ObjectsWritten { .. }
        | News::Resync
        | News::Differ { .. }
        | News::Alive => return None,
    };
    let key = [vec![kind], about, whom_to_bytes(whom)].concat();
    Some((key, stays))
}

fn bytes_of(scope: &Scope) -> Vec<u8> {
    match scope {
        Scope::Account(account) => [&[1], account.as_bytes().as_slice()].concat(),
        Scope::Space(space) => [&[2], space.as_bytes().as_slice()].concat(),
    }
}

fn scope_of(bytes: &[u8]) -> Result<Scope> {
    match tag_and_id(bytes)? {
        (1, Some(id)) => Ok(Scope::Account(AccountId::from_bytes(id))),
        (2, Some(id)) => Ok(Scope::Space(SpaceId::from_bytes(id))),
        _ => Err(damaged("a scope that nobody knows")),
    }
}

fn whom_to_bytes(whom: &Audience) -> Vec<u8> {
    match whom {
        Audience::AccountAdmins => vec![1],
        Audience::MemberDevices(member) => [&[2], member.as_bytes().as_slice()].concat(),
        Audience::Device(device) => [&[3], device.as_bytes().as_slice()].concat(),
        Audience::AdminsAndMemberDevices(member) => [&[4], member.as_bytes().as_slice()].concat(),
        Audience::AllDevicesOfAccount => vec![5],
    }
}

fn whom_of(bytes: &[u8]) -> Result<Audience> {
    match tag_and_id(bytes)? {
        (1, None) => Ok(Audience::AccountAdmins),
        (2, Some(id)) => Ok(Audience::MemberDevices(MemberId::from_bytes(id))),
        (3, Some(id)) => Ok(Audience::Device(DeviceId::from_bytes(id))),
        (4, Some(id)) => Ok(Audience::AdminsAndMemberDevices(MemberId::from_bytes(id))),
        (5, None) => Ok(Audience::AllDevicesOfAccount),
        _ => Err(damaged("an audience that nobody knows")),
    }
}

fn tag_and_id(bytes: &[u8]) -> Result<(u8, Option<[u8; 16]>)> {
    match bytes {
        [tag] => Ok((*tag, None)),
        [tag, id @ ..] => match <[u8; 16]>::try_from(id) {
            Ok(id) => Ok((*tag, Some(id))),
            Err(_) => Err(damaged("an id of another length")),
        },
        [] => Err(damaged("an empty key")),
    }
}

// ---- the place ----

/// A place in the log of this group.
#[must_use]
pub const fn place(index: LogIndex, epoch: MetaGroupEpoch) -> Position {
    Position {
        group: MetaGroupId::FIRST,
        epoch,
        index,
    }
}

/// Which life of the group its numbers belong to. A group that is founded anew, for example from a copy, gets
/// a new id and counts from the beginning; a place from its earlier life must not be taken for one of the
/// new. So the epoch is a number made of that id: two of them are the same or not, and none is later than
/// another.
///
/// # Errors
/// The id cannot be read.
pub fn epoch(db: &MetaDb) -> Result<MetaGroupEpoch> {
    match db.group_id() {
        Read::Found(id) => {
            let [a, b, c, d, e, f, g, h, ..] = *pack_name(id.as_bytes()).as_bytes();
            Ok(MetaGroupEpoch::new(u64::from_be_bytes([
                a, b, c, d, e, f, g, h,
            ])))
        }
        // a group from before there were ids
        Read::Absent => Ok(MetaGroupEpoch::ZERO),
        Read::Failed(why) => Err(MetaError::Unread(why)),
    }
}

/// The newest event of a scope that is not kept any more. `None`: all are kept.
fn floor(conn: &Connection, scope: &[u8]) -> Result<Option<LogIndex>> {
    let idx: Option<i64> = conn
        .prepare_cached("select idx from feed_floor where scope = ?1")?
        .query_row(params![scope], |row| row.get(0))
        .optional()?;
    Ok(idx.map(from_sql))
}

// ---- what is new ----

/// How far the table of the objects was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reached {
    /// Every version up to this one.
    Whole(LogIndex),
    /// Up to this row. The page ended in the middle of an entry.
    Row {
        version: LogIndex,
        bucket: String,
        key: String,
    },
}

/// Whether there is more to read at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum More {
    Yes,
    No,
}

/// What happened since the last round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    pub epoch: MetaGroupEpoch,
    /// Every change up to here is in `marks`, of this round or of an earlier one.
    pub up_to: LogIndex,
    pub marks: Vec<(Scope, Part, LogIndex)>,
    /// Packs and other parts that somebody sent, for the devices that want to fetch them in advance.
    pub written: Vec<(SpaceId, ObjectName)>,
    pub reached: Reached,
    pub more: More,
}

/// Where the last round ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Since {
    /// There was none: the server has just started. What happened before is read by the place of each device.
    Start,
    Round {
        up_to: LogIndex,
        reached: Reached,
    },
}

/// What has happened since the last round, up to `applied`, the last entry in this state of the database.
///
/// # Errors
/// The database did not answer.
pub fn round(db: &MetaDb, applied: LogIndex, since: &Since) -> Result<Round> {
    let epoch = epoch(db)?;
    let (before, reached) = match since {
        Since::Round { up_to, reached } => (*up_to, reached),
        Since::Start => {
            return Ok(Round {
                epoch,
                up_to: applied,
                marks: Vec::new(),
                written: Vec::new(),
                reached: Reached::Whole(applied),
                more: More::No,
            })
        }
    };
    let rows = versions(&db.conn, applied, reached)?;
    let full = rows.len() >= VERSIONS_MOST as usize;
    let last = rows.last().cloned();
    let mut marks = Vec::new();
    let mut written = Vec::new();
    for (version, bucket, key) in &rows {
        match (what_lies_at(bucket, key), space_of(key)) {
            (Some(Lies::Head), Some(space)) => {
                marks.push((Scope::Space(space), Part::Head, *version));
            }
            (Some(Lies::Object(ObjectName::Drop { .. })), Some(space)) => {
                marks.push((Scope::Space(space), Part::Drops, *version));
            }
            (Some(Lies::Object(name)), Some(space)) => written.push((space, name)),
            // the old door put it there, or it is no object of a space
            (Some(_), None) | (None, _) => {}
        }
    }
    let (up_to, reached, more) = match last {
        Some((version, bucket, key)) if full => {
            // the next page can begin with a row of the same entry
            let whole = LogIndex::new(version.get().saturating_sub(1)).max(before);
            let reached = Reached::Row {
                version,
                bucket,
                key,
            };
            (whole, reached, More::Yes)
        }
        Some(_) | None => (applied, Reached::Whole(applied), More::No),
    };
    let mut ask = db.conn.prepare_cached(
        "select scope, min(idx) from feed where idx > ?1 and idx <= ?2 group by scope",
    )?;
    let rows = ask.query_map(params![to_sql(before.get()), to_sql(up_to.get())], |row| {
        Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (scope, idx) = row?;
        marks.push((scope_of(&scope)?, Part::Rows, from_sql(idx)));
    }
    Ok(Round {
        epoch,
        up_to,
        marks,
        written,
        reached,
        more,
    })
}

/// The next versions of objects, up to and with the entry `applied`.
fn versions(
    conn: &Connection,
    applied: LogIndex,
    reached: &Reached,
) -> Result<Vec<(LogIndex, String, String)>> {
    let (version, bucket, key) = match reached {
        // no bucket has an empty name, so this is before the first row of the next entry
        Reached::Whole(version) => (version.get().saturating_add(1), "", ""),
        Reached::Row {
            version,
            bucket,
            key,
        } => (version.get(), bucket.as_str(), key.as_str()),
    };
    let mut ask = conn.prepare_cached(
        "select version, bucket, key from objects where (version, bucket, key) > (?1, ?2, ?3) and version <= ?4 order by version, bucket, key limit ?5",
    )?;
    let rows = ask.query_map(
        params![
            to_sql(version),
            bucket,
            key,
            to_sql(applied.get()),
            VERSIONS_MOST
        ],
        |row| Ok((from_sql(row.get(0)?), row.get(1)?, row.get(2)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The space in a key: `s/<space>/...`.
fn space_of(key: &str) -> Option<SpaceId> {
    let (space, _) = key.strip_prefix("s/")?.split_once('/')?;
    space.parse().ok()
}

// ---- what a connection reads ----

/// What a connection wants to know of one scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub scope: Scope,
    /// The account that owns the space, or the account itself. The objects lie in its bucket.
    pub owner: AccountId,
    /// The first place that was not told yet.
    pub from: LogIndex,
    pub parts: Parts,
}

/// Which devices of the account may hear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whom {
    /// Whoever listens to the space.
    Listeners,
    Devices(Audience),
}

/// Which right somebody needs to hear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sees {
    /// Whoever may watch.
    Watchers,
    /// Whoever may read in the space.
    Readers(SpaceId),
    /// Whoever may write in the space. The address of a file request is all that one needs to send files there, and only these
    /// people get to see it.
    Writers(SpaceId),
}

/// One thing that happened, and who may hear it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub index: LogIndex,
    pub whom: Whom,
    pub sees: Sees,
    pub news: News,
}

/// What happened in a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub items: Vec<Item>,
    /// Where the rows go on. `None`: that was all.
    pub rest: Option<LogIndex>,
}

/// Reads what happened in one scope since a place.
///
/// # Errors
/// The database did not answer, or a row in it is damaged. It is never an empty page then.
pub fn page(db: &MetaDb, wanted: &Wanted) -> Result<Page> {
    let mut page = Page {
        items: Vec::new(),
        rest: None,
    };
    if wanted.parts.has(Part::Rows) {
        page = told_by_the_registry(&db.conn, wanted)?;
    }
    if let Scope::Space(space) = wanted.scope {
        if wanted.parts.has(Part::Head) {
            page.items.extend(head(&db.conn, wanted, space)?);
        }
        if wanted.parts.has(Part::Drops) {
            page.items.extend(drops(&db.conn, wanted, space)?);
        }
    }
    Ok(page)
}

fn told_by_the_registry(conn: &Connection, wanted: &Wanted) -> Result<Page> {
    let scope = bytes_of(&wanted.scope);
    let from = to_sql(wanted.from.get());
    // the entry in which a page ends is read to its end
    let last: Option<i64> = conn
        .prepare_cached(
            "select idx from feed where scope = ?1 and idx >= ?2 order by idx limit 1 offset ?3",
        )?
        .query_row(params![scope, from, ROWS_MOST - 1], |row| row.get(0))
        .optional()?;
    let mut ask = conn.prepare_cached(
        "select idx, whom, news from feed where scope = ?1 and idx >= ?2 and idx <= ?3 order by idx",
    )?;
    let rows = ask.query_map(params![scope, from, last.unwrap_or(i64::MAX)], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Vec<u8>>(1)?,
            row.get::<_, Vec<u8>>(2)?,
        ))
    })?;
    let mut items = Vec::new();
    if floor(conn, &scope)?.is_some_and(|floor| floor >= wanted.from) {
        // rows that this device has not heard of are gone
        items.push(Item {
            index: wanted.from,
            whom: Whom::Listeners,
            sees: Sees::Watchers,
            news: News::Resync,
        });
    }
    for row in rows {
        let (index, whom, news) = row?;
        let WatchNews { news, .. } = WatchNews::read(&news)
            .map_err(|why| damaged(&format!("news that cannot be read: {why}")))?;
        items.push(Item {
            index: from_sql(index),
            whom: match wanted.scope {
                Scope::Account(_) => Whom::Devices(whom_of(&whom)?),
                Scope::Space(_) => Whom::Listeners,
            },
            sees: sees(&wanted.scope, &news),
            news,
        });
    }
    let rest = last.map(|last| from_sql(last.saturating_add(1)));
    Ok(Page { items, rest })
}

/// Which right a row needs. In the scope of a space it is always about that space.
fn sees(scope: &Scope, news: &News) -> Sees {
    match (scope, news) {
        (Scope::Space(space), _) => Sees::Readers(*space),
        (
            Scope::Account(_),
            News::SpaceLog { space }
            | News::HeadChanged { space, .. }
            | News::ObjectsWritten { space, .. }
            | News::KeyEpoch {
                of: KeyOwner::Space { space },
                ..
            },
        ) => Sees::Readers(*space),
        (
            Scope::Account(_),
            News::KeyEpoch {
                of: KeyOwner::Group { .. },
                ..
            }
            | News::TeamLog { .. }
            | News::Revoked { .. }
            | News::PolicyChanged { .. }
            | News::InboxItem { .. }
            | News::PeerOnline { .. }
            | News::LinkUsed { .. }
            | News::Resync
            | News::Differ { .. }
            | News::Alive,
        ) => Sees::Watchers,
    }
}

fn head(conn: &Connection, wanted: &Wanted, space: SpaceId) -> Result<Option<Item>> {
    let Some((version, number)) = head_now(conn, &wanted.owner, &space)? else {
        return Ok(None);
    };
    Ok((version >= wanted.from).then_some(Item {
        index: version,
        whom: Whom::Listeners,
        sees: Sees::Readers(space),
        news: News::HeadChanged { space, number },
    }))
}

/// The head of a space, and the entry that wrote it.
fn head_now(
    conn: &Connection,
    owner: &AccountId,
    space: &SpaceId,
) -> Result<Option<(LogIndex, HeadNumber)>> {
    let place = Place::head(owner, space);
    let row: Option<(i64, String)> = conn
        .prepare_cached(
            "select version, etag from objects where bucket = ?1 and key = ?2 and deleted_at is null",
        )?
        .query_row(params![place.bucket().as_str(), place.key()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    let Some((version, mark)) = row else {
        return Ok(None);
    };
    match Mark::parse(&mark) {
        Some(Mark::Head { number, .. }) => Ok(Some((from_sql(version), number))),
        Some(Mark::Pack { .. }) | None => Err(damaged("the head of a space has another mark")),
    }
}

/// The file requests of a space into which something came since a place, each with how many files lie there now.
fn drops(conn: &Connection, wanted: &Wanted, space: SpaceId) -> Result<Vec<Item>> {
    let shelf = Shelf::of(&wanted.owner, &space, ObjectClass::Drop);
    let from = shelf.prefix();
    // `0` is the character after `/`, so this ends behind the last key of the shelf
    let to = format!("{}0", from.trim_end_matches('/'));
    let mut ask = conn.prepare_cached(
        "select substr(key, ?3, 32), count(*), max(version) from objects where bucket = ?1 and key >= ?2 and key < ?4 and deleted_at is null group by 1 having max(version) >= ?5",
    )?;
    let begins = i64::try_from(from.len())
        .unwrap_or(i64::MAX)
        .saturating_add(1);
    let rows = ask.query_map(
        params![
            shelf.bucket().as_str(),
            from,
            begins,
            to,
            to_sql(wanted.from.get())
        ],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    let mut items = Vec::new();
    for row in rows {
        let (request, waiting, version) = row?;
        let request = hex_decode(&request).and_then(|id| <[u8; 16]>::try_from(id).ok());
        // a key without a request in it was not written through this door
        let Some(request) = request else { continue };
        items.push(Item {
            index: from_sql(version),
            whom: Whom::Listeners,
            sees: Sees::Writers(space),
            news: News::InboxItem {
                request: RequestId::from_bytes(request),
                waiting: Amount::of(from_sql(waiting).get()),
            },
        });
    }
    Ok(items)
}

/// The numbers of the heads of these spaces, in their order. `None`: the space has none.
///
/// # Errors
/// The database did not answer.
pub fn heads(
    db: &MetaDb,
    spaces: &[(AccountId, SpaceId)],
) -> Result<Vec<(SpaceId, Option<HeadNumber>)>> {
    spaces
        .iter()
        .map(|(owner, space)| {
            let head = head_now(&db.conn, owner, space)?;
            Ok((*space, head.map(|(_, number)| number)))
        })
        .collect()
}

#[cfg(test)]
#[path = "rows_test.rs"]
mod tests;
