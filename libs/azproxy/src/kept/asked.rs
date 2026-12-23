//! What follows from how many visitors ask for an address ([`super::crowd`]).
//!
//! - An address with a query that nobody links to is a page once several visitors ask for it ([`Kept::missed`]).
//! - When memory is short, the pages go that are worth least, and none goes for one that is worth less ([`Worth`]).
//! - A page that many ask for is made again right after a write, before the next visitor ([`super::Reason::Many`]), and the pages that it links to are
//!   made ahead when the app has nothing else to do ([`Links`]).
//! - The owner sees what is asked for most, and for each address that is not answered from memory why ([`Kept::most_asked`]).

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet, VecDeque},
    net::IpAddr,
    path::Path,
    sync::{atomic::Ordering, Arc, PoisonError},
};

use azdrive_cli::tools::{exit::Failure, perm};
use serde_json::{json, Value};

use super::{
    ask::{address, name_of, Class, Door},
    copy::Copy,
    crowd::{self, Crowd, Standing, Visitor},
    marks::Marks,
    pick,
    rules::Says,
    why::Why,
    Due, End, Id, Inner, Kept, Reason,
};
use crate::numbers::people;

/// The most addresses without a page, and the most names of cookies, whose visitors are counted one by one.
const MOST_ASKED: usize = 1_024;
const MOST_COOKIES: usize = 32;
/// So many pages of a site are made again after a write before anybody asks.
const MOST_MANY: usize = 64;
/// The links that wait, the ones that are taken from one page, and the time between two looks for more.
const MOST_WAITING: usize = 256;
const MOST_OF_A_PAGE: usize = 32;
const LINKS_MS: u64 = 2_000;
/// The most pages of which it is known that their links were read, and the most kinds of addresses that were tried.
const MOST_READ: usize = 1_024;
/// How often the file for the status is written, and the lines of it: so many from memory, and so many that the app answers.
const SAVE_SECONDS: u64 = 30;
const MOST_ROWS: usize = 20;
const MOST_FILE: u64 = 256 * 1024;

/// What a copy is worth when memory is short, the least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// Only visitors said that it is a page, and they are gone.
    Passed,
    Rare,
    Shared,
    /// The owner named it.
    Named,
    Popular,
}

/// [`Rank`], then the visitors where there are several, then the last request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Worth {
    rank: Rank,
    visitors: u32,
    asked: u64,
    says: Says,
}

impl Worth {
    pub(super) fn of(copy: &Copy, now: u64) -> Worth {
        let visitors = copy.visitors(now);
        let rank = match (Standing::of(visitors), copy.made.says) {
            (Standing::Popular, _) => Rank::Popular,
            (Standing::Shared | Standing::Rare, Says::Owner) => Rank::Named,
            (Standing::Shared, Says::Site | Says::Visitors) => Rank::Shared,
            (Standing::Rare, Says::Site) => Rank::Rare,
            (Standing::Rare, Says::Visitors) => Rank::Passed,
        };
        Worth { rank, visitors: if Standing::of(visitors) == Standing::Rare { 0 } else { visitors }, asked: copy.asked().max(copy.made.at), says: copy.made.says }
    }

    /// Whether the page is one of the so many that a path may have with other queries. The ones that many ask for are not: a shop may have all its products
    /// at one path. Only visitors speak for nothing but their number, so theirs always count.
    pub(super) fn counts_for_the_path(self) -> bool {
        self.rank != Rank::Popular || self.is_of_visitors()
    }

    pub(super) fn is_of_visitors(self) -> bool {
        self.says == Says::Visitors
    }

    /// Whether `have` may go for a page of this worth.
    pub(super) fn goes_before(self, have: &Worth) -> bool {
        (have.rank, have.visitors) <= (self.rank, self.visitors)
    }
}

/// An address whose visitors are counted though there is no page of it, or was none when they came.
#[derive(Clone, Debug)]
pub(super) struct Asked {
    pub(super) crowd: Arc<Crowd>,
    role: Role,
    /// Why the app answered the last visitor who did not get it from memory.
    why: Why,
}

/// What the visitors of an address say about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Nothing: they are counted.
    Counted,
    /// They make it a page, as a link of the site would, for as long as several of them come.
    Page,
}

impl Asked {
    pub(super) fn is_a_page(&self, now: u64) -> bool {
        match self.role {
            Role::Page => self.crowd.standing(now) != Standing::Rare,
            Role::Counted => false,
        }
    }

    /// There is a copy of it now. When it is gone one day, then for a page that is asked for more.
    pub(super) fn has_copy(&mut self) {
        self.why = Why::NoRoom;
    }
}

/// What a request does after it was counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Then {
    /// The address is a page from now on: the request is judged once more.
    Again,
    /// The app is asked.
    App,
}

/// A page whose time is over or that a write touched.
pub(super) struct Candidate {
    id: Id,
    class: Class,
    says: Says,
    at: u64,
    is_wanted: bool,
    visitors: u32,
    bits: u64,
}

impl Candidate {
    pub(super) fn new(id: Id, copy: &Copy, visitors: u32, bits: u64) -> Candidate {
        Candidate { id, class: copy.class, says: copy.made.says, at: copy.made.at, is_wanted: copy.is_wanted(), visitors, bits }
    }

    pub(super) fn is_popular(&self) -> bool {
        Standing::of(self.visitors) == Standing::Popular
    }
}

/// The pages that are due with the tables that made them so, in the order in which they are made. `least`: the visitors of the last one that is made
/// before anybody asks ([`Inner::least_of_many`]).
pub(super) fn in_order(found: Vec<Candidate>, least: u32) -> Vec<(Due, u64)> {
    // The pages for which only their visitors speak come behind the ones of the site: whoever has many addresses could bring them.
    let mut all: Vec<(Reason, bool, Reverse<u32>, u64, Candidate)> = found
        .into_iter()
        .map(|one| {
            let reason = match (one.is_popular() && one.visitors >= least, one.is_wanted, one.says) {
                (true, _, _) => Reason::Many,
                (false, true, _) => Reason::Asked,
                (false, false, Says::Owner) => Reason::Named,
                (false, false, Says::Site | Says::Visitors) => Reason::Rest,
            };
            (reason, one.says == Says::Visitors, Reverse(if reason == Reason::Many { one.visitors } else { 0 }), one.at, one)
        })
        .collect();
    all.sort_by_key(|(reason, of_visitors, visitors, at, _)| (*reason, *of_visitors, *visitors, *at));
    all.into_iter().map(|(reason, _, _, _, one)| (Due { id: one.id, class: one.class, reason }, one.bits)).collect()
}

/// The links of the pages that many ask for.
#[derive(Debug, Default)]
pub(super) struct Links {
    waiting: VecDeque<(Door, Arc<str>)>,
    /// The pages whose links were read, by the digest of the copy.
    read: HashMap<Arc<str>, [u8; 32]>,
    /// How many addresses of a kind ([`kind_of`]) made a page, and how many did not.
    tried: HashMap<String, (u32, u32)>,
    /// The addresses that made none: they are not tried again in this version.
    none: HashSet<Arc<str>>,
    /// The ones that were made ahead and that nobody asked for yet ([`Links::is_unasked`]).
    ahead: HashSet<Arc<str>>,
    /// Until when nobody looks for more.
    until_ms: u64,
}

/// Addresses that most likely do the same: the ones of one folder, or the ones of one path with the same names in the query.
fn kind_of(text: &str) -> String {
    match text.split_once('?') {
        Some((path, query)) => format!("{path}?{}", query.split('&').map(name_of).collect::<Vec<_>>().join("&")),
        None => {
            let path = text.trim_end_matches('/');
            path[..path.rfind('/').map_or(0, |at| at + 1)].to_string()
        }
    }
}

impl Links {
    /// Whether an address of this kind may be asked for though nobody wants it. One that turned out to be no page for everybody (it sets a cookie, it
    /// leads elsewhere) may do something, and the others of its kind do the same: with a query the first one ends it, else the third.
    fn may(&self, text: &str) -> bool {
        // What cannot be noted is not tried.
        if self.none.contains(text) || self.none.len() >= MOST_READ || self.ahead.len() >= MOST_READ {
            return false;
        }
        match self.tried.get(&kind_of(text)) {
            Some((made, not)) => *not < if text.contains('?') { 1 } else { 3 } || not <= made,
            None => self.tried.len() < MOST_READ,
        }
    }

    /// Notes what became of an address that was made ahead. Returns the reason when it was the one that ends it for its kind.
    fn tried(&mut self, text: &Arc<str>, end: &End) -> Option<String> {
        let before = self.may(text);
        let (made, not) = self.tried.entry(kind_of(text)).or_default();
        let why = match end {
            End::Kept(_) => {
                *made += 1;
                self.ahead.insert(Arc::clone(text));
                return None;
            }
            // There is no room for it now, which says nothing of its kind.
            End::Passes(_) => return None,
            End::Private(why) => why.to_string(),
            End::Public(_) => "has another answer than a page".to_string(),
            // The app may be on its way up: that says nothing of its kind.
            End::Failed { .. } => {
                self.none.insert(Arc::clone(text));
                return None;
            }
            End::OverTime => Why::OverTime.to_string(),
        };
        *not += 1;
        let is_new = self.none.insert(Arc::clone(text));
        let (made, not) = (*made, *not);
        let goes_on = not < if text.contains('?') { 1 } else { 3 } || not <= made;
        (before && is_new && !goes_on).then_some(why)
    }

    /// Whether the page was made ahead and nobody asked for it since: it is not made again, and its next chance is a link of a page that has changed.
    pub(super) fn is_unasked(&self, text: &str, copy: &Copy) -> bool {
        copy.asked() == 0 && self.ahead.contains(text)
    }
}

impl Inner {
    /// The visitors of the last page that is made again before anybody asks: of the [`MOST_MANY`] that are asked for most.
    pub(super) fn least_of_many(&self, now: u64) -> u32 {
        let mut all: Vec<u32> = self.sets.iter().flat_map(|set| set.pages.iter()).filter_map(|(_, page)| page.crowd()).map(|crowd| crowd.visitors(now)).filter(|visitors| *visitors >= crowd::POPULAR_FROM).collect();
        all.sort_unstable_by_key(|visitors| Reverse(*visitors));
        all.get(MOST_MANY - 1).copied().unwrap_or(crowd::POPULAR_FROM)
    }

    /// What is known of the visitors goes over to the version `root`, before it is live or when it becomes it. The pages that many ask for are the first
    /// that it makes.
    pub(super) fn hand_over(&mut self, root: Option<[u8; 32]>, now: u64) {
        let Some(from) = self.live().filter(|set| Some(set.site.root) != root) else { return };
        let mut asked: Vec<(Arc<str>, Asked)> = from.asked.iter().map(|(text, asked)| (Arc::clone(text), asked.clone())).collect();
        let mut many: Vec<(u32, Door, Arc<str>)> = Vec::new();
        for (text, page) in from.pages.iter() {
            let Some((crowd, door)) = page.crowd().zip(page.copies.first().map(|copy| copy.class.door)) else { continue };
            let visitors = crowd.visitors(now);
            asked.push((Arc::clone(text), Asked { crowd, role: Role::Page, why: Why::NoRoom }));
            if Standing::of(visitors) == Standing::Popular {
                many.push((visitors, door, Arc::clone(text)));
            }
        }
        let left_alone = from.left_alone.clone();
        let Some(to) = root.and_then(|root| self.set_mut(&root)) else { return };
        to.left_alone.extend(left_alone);
        let mut asked: Vec<(u32, Arc<str>, Asked)> = asked.into_iter().map(|(text, one)| (one.crowd.visitors(now), text, one)).filter(|(visitors, _, _)| Standing::of(*visitors) != Standing::Rare).collect();
        asked.sort_by_key(|(visitors, _, _)| Reverse(*visitors));
        for (_, text, one) in asked.into_iter().take(MOST_ASKED) {
            to.asked.entry(text).or_insert(one);
        }
        many.sort_by_key(|(visitors, _, _)| Reverse(*visitors));
        for (_, door, text) in many.into_iter().take(MOST_MANY) {
            if to.pages.get(&text).is_none() && !to.links.waiting.iter().any(|(_, have)| *have == text) {
                to.links.waiting.push_back((door, text));
            }
        }
    }

    /// The addresses of the live version that many ask for, the most asked first.
    pub(super) fn popular(&self, root: &[u8; 32], now: u64) -> Vec<Arc<str>> {
        let Some(set) = self.set(root) else { return Vec::new() };
        let mut all: Vec<(u32, &Arc<str>)> = set.asked.iter().filter(|(_, asked)| asked.is_a_page(now)).map(|(text, asked)| (asked.crowd.visitors(now), text)).filter(|(visitors, _)| Standing::of(*visitors) == Standing::Popular).collect();
        all.sort_by_key(|(visitors, _)| Reverse(*visitors));
        all.into_iter().take(MOST_MANY).map(|(_, text)| Arc::clone(text)).collect()
    }

    /// The next link that is made ahead, when a quarter of the memory is free: nothing goes for it. `free`: what the proxy has left.
    pub(super) fn ahead(&mut self, now: u64, marks: &Marks, free: u64) -> Option<Due> {
        let (root, bytes) = (self.live?, self.bytes);
        let set = self.set_mut(&root)?;
        let rules = set.rules.clone()?;
        // An app on its way up answers nothing, and an address is tried once.
        if !set.ready || bytes > rules.most_bytes / 4 * 3 || free < rules.most_entry as u64 * 2 {
            return None;
        }
        while let Some((door, text)) = set.links.waiting.pop_front() {
            let is_refused = set.refusal(&text, marks, now).is_some();
            let is_full = text.split_once('?').is_some_and(|(path, _)| set.pages.iter().filter(|(have, _)| have.strip_prefix(path).is_some_and(|rest| rest.starts_with('?'))).count() >= rules.most_variants);
            if set.pages.get(&text).is_none() && !is_refused && !is_full && set.links.may(&text) {
                return Some(Due { id: Id { root, text, door }, class: Class { door, ..Class::default() }, reason: Reason::Ahead });
            }
        }
        None
    }
}

/// An address that is asked for by several visitors, for the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub page: String,
    /// About how many different visitors asked in the last half to whole hour.
    pub visitors: u32,
    pub from: From,
}

/// An address as the owner sees it: a value that looks made for one person is no matter of a list ([`people`]).
fn shown(text: &str) -> String {
    let (path, query) = text.split_once('?').unwrap_or((text, ""));
    let path = people::page_name(path).unwrap_or_else(|| "/*".to_string());
    if query.is_empty() { path } else { format!("{path}?{}", people::query_name(query)) }
}

/// Where the visitors get an address from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum From {
    Memory,
    App(Why),
}

/// What is asked for most, the first row the most.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MostAsked {
    pub rows: Vec<Row>,
    /// The cookies with which visitors come and that may be a sign-in, with the number of these visitors: they get every page from the app.
    pub cookies: Vec<(String, u32)>,
}

impl MostAsked {
    #[must_use]
    pub fn to_json(&self, now: u64) -> Value {
        let row = |row: &Row| {
            let mut out = json!({ "page": row.page, "visitors": row.visitors, "standing": Standing::of(row.visitors).word() });
            match &row.from {
                From::Memory => out["from"] = json!("memory"),
                From::App(why) => {
                    out["from"] = json!("app");
                    out["why"] = json!(why.word());
                    out["words"] = json!(why.to_string());
                    if let Some(name) = why.name() {
                        out["name"] = json!(name);
                    }
                }
            }
            out
        };
        json!({ "at": now, "pages": self.rows.iter().map(row).collect::<Vec<_>>(), "cookies": self.cookies.iter().map(|(name, visitors)| json!({ "name": name, "visitors": visitors })).collect::<Vec<_>>() })
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.cookies.is_empty()
    }
}

/// The lines for a person, of what [`MostAsked::to_json`] wrote.
#[must_use]
pub fn lines(of: &Value) -> Vec<String> {
    let rows = |key: &str| of[key].as_array().cloned().unwrap_or_default();
    let visitors = |row: &Value| row["visitors"].as_u64().unwrap_or(0);
    let mut out: Vec<String> = rows("pages")
        .iter()
        .map(|row| {
            let from = if row["from"] == "memory" { "from memory".to_string() } else { format!("from the app: {}", row["words"].as_str().unwrap_or("not known")) };
            format!("{} ({} visitors), {from}", row["page"].as_str().unwrap_or(""), visitors(row))
        })
        .collect();
    out.extend(rows("cookies").iter().map(|row| format!("{} visitors come with the cookie {} and get every page from the app", visitors(row), row["name"].as_str().unwrap_or(""))));
    out
}

/// What the running server wrote last; `None` when it wrote nothing yet.
#[must_use]
pub fn load(file: &Path) -> Option<Value> {
    serde_json::from_slice::<Value>(&perm::read_capped(file, MOST_FILE).ok()?).ok().filter(Value::is_object)
}

impl Kept {
    /// The visitor at `address`, as the counts see him.
    #[must_use]
    pub fn visitor(&self, address: Option<IpAddr>) -> Option<Visitor> {
        address.map(|address| self.lot.visitor(address))
    }

    /// Counts a visitor who asked for `text` and is not answered from memory because of `why`. What a few ask for leaves nothing but bits in a sketch of
    /// a fixed size; what several ask for is known by its address from then on.
    pub(crate) fn missed(&self, root: &[u8; 32], text: &str, visitor: Option<Visitor>, why: Why, now: u64) -> Then {
        let Some(visitor) = visitor else { return Then::App };
        self.newest.fetch_max(now, Ordering::Relaxed);
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return Then::App };
        if let Some(asked) = set.asked.get_mut(text) {
            asked.crowd.saw(visitor, now);
            let (then, standing) = (asked.is_now(why, now), asked.crowd.standing(now));
            return if set.has_risen(text, standing) { Then::Again } else { then };
        }
        let bits = inner.strangers.asked(&self.lot, (root, text), visitor, now);
        let visitors = crowd::visitors_of(bits);
        if Standing::of(visitors) == Standing::Rare {
            return Then::App;
        }
        let Some(set) = inner.set_mut(root) else { return Then::App };
        if set.asked.len() >= MOST_ASKED {
            set.asked.retain(|_, asked| asked.crowd.standing(now) != Standing::Rare);
        }
        if set.asked.len() >= MOST_ASKED {
            // One that has no copy and is asked for no more than the new one makes room.
            let least = set.asked.iter().filter(|(text, _)| set.pages.get(text).is_none()).map(|(text, asked)| (asked.crowd.visitors(now), text)).min().filter(|(least, _)| *least <= visitors).map(|(_, text)| Arc::clone(text));
            let Some(least) = least else { return Then::App };
            set.asked.remove(&least);
        }
        let mut asked = Asked { crowd: Arc::new(Crowd::of(bits, now)), role: Role::Counted, why: Why::NobodyLinks };
        let then = asked.is_now(why, now);
        set.asked.insert(Arc::from(text), asked);
        if set.has_risen(text, Standing::of(visitors)) { Then::Again } else { then }
    }

    /// Notes why an address is not kept after all, for a visitor who is counted already.
    pub(crate) fn is_not(&self, root: &[u8; 32], text: &str, why: Why) {
        if let Some(asked) = self.lock().set_mut(root).and_then(|set| set.asked.get_mut(text)) {
            asked.why = why;
        }
    }

    /// Another server of the network keeps `text` for its visitors, or this one did before it was started again: it is a page here as well.
    pub(crate) fn vouch(&self, root: &[u8; 32], text: &str, now: u64) {
        self.newest.fetch_max(now, Ordering::Relaxed);
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return };
        let is_full = set.asked.len() >= MOST_ASKED;
        if let Some(asked) = set.asked.get_mut(text) {
            asked.role = Role::Page;
            asked.crowd.vouch(now);
        } else if !is_full {
            set.asked.insert(Arc::from(text), Asked { crowd: Arc::new(Crowd::vouched(now)), role: Role::Page, why: Why::NoRoom });
        }
    }

    /// Counts a visitor who comes with a cookie that may be a sign-in, and so gets the page from the app.
    pub(crate) fn came_with(&self, cookie: &str, visitor: Option<Visitor>, now: u64) {
        let Some(visitor) = visitor else { return };
        let name = super::why::name(cookie);
        let mut inner = self.lock();
        if let Some(crowd) = inner.cookies.get(&name) {
            return crowd.saw(visitor, now);
        }
        let bits = inner.strangers.asked(&self.lot, (&[0; 32], &name), visitor, now);
        let visitors = crowd::visitors_of(bits);
        if Standing::of(visitors) == Standing::Rare {
            return;
        }
        if inner.cookies.len() >= MOST_COOKIES {
            // One that no more visitors have makes room.
            let least = inner.cookies.iter().map(|(name, crowd)| (crowd.visitors(now), name)).min().filter(|(least, _)| *least <= visitors).map(|(_, name)| Arc::clone(name));
            let Some(least) = least else { return };
            inner.cookies.remove(&least);
        }
        inner.cookies.insert(name, Crowd::of(bits, now));
    }

    /// The addresses that many ask for in the live version, for the version `root`, which knows of the visitors from now on.
    pub(crate) fn popular_for(&self, root: &[u8; 32], now: u64) -> Vec<Arc<str>> {
        let mut inner = self.lock();
        inner.hand_over(Some(*root), now);
        inner.popular(root, now)
    }

    /// Looks for a page that many ask for and whose links were not read yet, and puts them in the line of the pages that are made ahead. The page is read
    /// outside the lock.
    pub fn read_links(&self, now: u64, now_ms: u64) {
        let (host, root, text, copy, rules) = {
            let mut inner = self.lock();
            let (host, Some(root)) = (Arc::clone(&inner.host), inner.live) else { return };
            let Some(set) = inner.set_mut(&root) else { return };
            if now_ms < set.links.until_ms || !set.links.waiting.is_empty() {
                return;
            }
            set.links.until_ms = now_ms.saturating_add(LINKS_MS);
            let pages = &set.pages;
            set.links.ahead.retain(|text| pages.get(text).is_some_and(|page| page.copies.iter().all(|copy| copy.asked() == 0)));
            let fresh = |(text, page): (&Arc<str>, &super::table::Page)| {
                let copy = page.copies.first().filter(|copy| copy.parts.content_type.starts_with("text/html") && set.links.read.get(text) != Some(&copy.digest))?;
                let visitors = copy.visitors(now);
                (Standing::of(visitors) == Standing::Popular).then(|| (visitors, Arc::clone(text), Arc::clone(copy)))
            };
            let Some((_, text, copy)) = set.pages.iter().filter_map(fresh).max_by_key(|(visitors, _, _)| *visitors) else { return };
            let Some(rules) = set.rules.clone() else { return };
            if set.links.read.len() >= MOST_READ {
                set.links.read.clear();
            }
            set.links.read.insert(Arc::clone(&text), copy.digest);
            (host, root, text, copy, rules)
        };
        let Ok(html) = std::str::from_utf8(&copy.parts.plain) else { return };
        let mut one = String::new();
        let mut links: Vec<Arc<str>> = Vec::new();
        for (_, link) in pick::links(&host, &text, html).pages {
            if links.len() >= MOST_OF_A_PAGE {
                break;
            }
            let (path, query) = link.split_once('?').unwrap_or((&link, ""));
            if !address(&rules.ignored, path, query, &mut one) || links.iter().any(|have| **have == *one) {
                continue;
            }
            let (path, query) = one.split_once('?').unwrap_or((&one, ""));
            if self.keeps(&root, path, query).is_ok() {
                links.push(Arc::from(one.as_str()));
            }
        }
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(&root) else { return };
        for link in links {
            if set.links.waiting.len() < MOST_WAITING && set.pages.get(&link).is_none() {
                set.links.waiting.push_back((copy.class.door, link));
            }
        }
    }

    /// Notes what became of a page that was made ahead.
    pub(crate) fn went_ahead(&self, id: &Id, end: &End) {
        let mut inner = self.lock();
        let ends = inner.set_mut(&id.root).and_then(|set| set.links.tried(&id.text, end));
        if let Some(why) = ends {
            inner.note(format!("pages: links like {} are not made ahead any more: it {why}", id.text));
        }
    }

    /// What several visitors ask for in the live version: the pages that memory answers, and the addresses that the app does, each with its reason.
    #[must_use]
    pub fn most_asked(&self, now: u64) -> MostAsked {
        let inner = self.lock();
        let Some(set) = inner.live() else { return MostAsked::default() };
        let several = |crowd: &Crowd| Some(crowd.visitors(now)).filter(|visitors| Standing::of(*visitors) != Standing::Rare);
        let kept = set.pages.iter().filter_map(|(text, page)| Some(Row { page: shown(text), visitors: several(&*page.crowd()?)?, from: From::Memory }));
        let not = set.asked.iter().filter(|(text, _)| set.pages.get(text).is_none()).filter_map(|(text, asked)| {
            Some(Row { page: shown(text), visitors: several(&asked.crowd)?, from: From::App(asked.why.clone()) })
        });
        let first = |mut rows: Vec<Row>| {
            rows.sort_by(|a, b| (b.visitors, &a.page).cmp(&(a.visitors, &b.page)));
            rows.truncate(MOST_ROWS);
            rows
        };
        let mut rows = first(kept.collect());
        rows.extend(first(not.collect()));
        rows.sort_by(|a, b| (b.visitors, &a.page).cmp(&(a.visitors, &b.page)));
        let mut cookies: Vec<(String, u32)> = inner.cookies.iter().filter_map(|(name, crowd)| Some((name.to_string(), several(crowd)?))).collect();
        cookies.sort_by(|a, b| (b.1, &a.0).cmp(&(a.1, &b.0)));
        MostAsked { rows, cookies }
    }

    /// Writes [`Kept::most_asked`] for `azproxy status`, at most every half minute, and nothing as long as there is nothing to say.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save_most_asked(&self, file: &Path, now: u64) -> Result<(), Failure> {
        if now.saturating_sub(self.said.load(Ordering::Relaxed)) < SAVE_SECONDS {
            return Ok(());
        }
        self.said.store(now, Ordering::Relaxed);
        let most = self.most_asked(now);
        if most.is_empty() && !file.exists() {
            return Ok(());
        }
        perm::write_file(file, most.to_json(now).to_string().as_bytes(), 0o600, true)
    }

    /// What the memory of the whole proxy has left for this site.
    pub(super) fn free(&self) -> u64 {
        let (budget, host) = {
            let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            (inner.budget.clone(), Arc::clone(&inner.host))
        };
        budget.map_or(u64::MAX, |budget| budget.free(&host))
    }
}

impl Asked {
    /// Takes in why the address was not answered from memory just now.
    fn is_now(&mut self, why: Why, now: u64) -> Then {
        if why == Why::NobodyLinks && self.crowd.standing(now) != Standing::Rare {
            self.role = Role::Page;
            return Then::Again;
        }
        self.why = why;
        Then::App
    }
}

#[cfg(test)]
#[path = "asked_test.rs"]
mod tests;
