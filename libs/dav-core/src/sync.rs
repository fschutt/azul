//! The sync of one collection: first what changed on the server comes here, then what waits here goes there.
//!
//! What it promises:
//!
//! - No change is lost. Every write says which version it changes (`If-Match`) or that it is new
//!   (`If-None-Match`); a version nobody here has seen is fetched and put together with the change
//!   ([`crate::merge`]). Where both changed the same thing, both are kept: the server's entry as it is, and
//!   this device's version beside it as an entry of its own.
//! - A change wins over a deletion, on both sides: an entry deleted here and changed there comes back, an
//!   entry deleted there and changed here is made again.
//! - No entry is doubled. An entry has one name on the server from the moment it is made here. What is sent is
//!   noted before it is sent ([`Item::sending`]) and stays noted until the server's version is seen: when an answer
//!   is lost, the next sync knows this device's own change again, also when the person went on meanwhile. (A
//!   server that wrote the changed property in a way of its own cannot be told from another person: both are
//!   kept then.) The second entry of a conflict has a name made of what it says: made twice, it is the same one.
//! - It can stop anywhere: at every request, at every file. What was done counts, the rest is done next time.
//!   The token that says "all up to here is here" is written after the entries it speaks of.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    client::{About, Changes, Client, DavError, Fetched, Kind, When},
    limits::{BATCH, ITEMS_MAX, PAGES_MAX},
    merge::{merge, merge_sent, same, Merged},
    shelf::{id_of, Item, Refusal, Shelf, ShelfError, State},
    url::Url,
};

/// How often one entry is sent in one sync before it waits for the next (somebody changes it all the time).
const TRIES: usize = 6;
/// From how many entries on a server that takes more than half of all away is asked a second time.
const MANY: usize = 10;

/// Why a sync stopped.
#[derive(Debug)]
pub enum SyncError {
    Dav(DavError),
    Shelf(ShelfError),
    /// Another program syncs this collection now.
    Running,
    /// The person stopped it, or the program closes.
    Stopped,
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Dav(e) => e.fmt(f),
            SyncError::Shelf(e) => e.fmt(f),
            SyncError::Running => f.write_str("another program is syncing it"),
            SyncError::Stopped => f.write_str("stopped"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<DavError> for SyncError {
    fn from(e: DavError) -> SyncError {
        SyncError::Dav(e)
    }
}

impl From<ShelfError> for SyncError {
    fn from(e: ShelfError) -> SyncError {
        SyncError::Shelf(e)
    }
}

impl From<std::io::Error> for SyncError {
    fn from(e: std::io::Error) -> SyncError {
        SyncError::Shelf(ShelfError::Io(e))
    }
}

/// What a sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Entries that came or changed here.
    pub received: usize,
    /// Entries that are gone here because they are gone there.
    pub removed: usize,
    /// Changes the server took.
    pub sent: usize,
    /// Entries changed on both sides in the same place: the id of the server's and of the one beside it.
    pub kept_both: Vec<(String, String)>,
    /// Entries deleted on one side and changed on the other: they stay.
    pub came_back: Vec<String>,
    /// Entries whose change the server does not take.
    pub refused: Vec<String>,
    /// Entries that cannot be read.
    pub unusable: usize,
    /// Changes that still wait.
    pub waiting: usize,
    /// What the collection says of itself now.
    pub about: Option<About>,
}

/// How a sync is done.
pub struct Options<'a> {
    /// Send changes again that the server refused before: the person asked for it.
    pub retry_refused: bool,
    /// The title of this device's version of an event that was changed on both sides, made of its title.
    pub copy_title: &'a (dyn Fn(&str) -> String + Sync),
    /// Whether to stop now.
    pub stop: &'a (dyn Fn() -> bool + Sync),
}

/// One sync at work.
struct Run<'a> {
    client: &'a Client,
    shelf: &'a Shelf,
    /// The collection as it was chosen: what the entries are known by here.
    collection: Url,
    /// Where it is now: a server may have moved it. Every request goes there.
    at: Url,
    kind: Kind,
    options: &'a Options<'a>,
    report: Report,
}

impl Run<'_> {
    /// Where the entry at `url` is asked for.
    fn there(&self, url: &Url) -> Url {
        self.at.same_entry(url)
    }

    /// What an entry the server names is known by here.
    fn here(&self, url: &Url) -> Url {
        self.collection.same_entry(url)
    }

    /// The entries at `urls`.
    fn fetch(&self, urls: &[Url]) -> Result<Vec<Fetched>, DavError> {
        let asked: Vec<Url> = urls.iter().map(|u| self.there(u)).collect();
        let got = self.client.fetch(&self.at, self.kind, &asked)?;
        Ok(got
            .into_iter()
            .map(|got| match got {
                Fetched::Entry { url, etag, text } => Fetched::Entry { url: self.here(&url), etag, text },
                Fetched::Gone(url) => Fetched::Gone(self.here(&url)),
                Fetched::Unusable(url) => Fetched::Unusable(self.here(&url)),
                Fetched::NotNow(url) => Fetched::NotNow(self.here(&url)),
            })
            .collect())
    }

    /// Every entry with its version.
    fn listing(&self) -> Result<Changes, DavError> {
        let all = self.client.listing(&self.at)?;
        Ok(Changes {
            changed: all.changed.into_iter().map(|(url, tag)| (self.here(&url), tag)).collect(),
            unclear: all.unclear.iter().map(|url| self.here(url)).collect(),
            ..Changes::default()
        })
    }

    fn go_on(&self) -> Result<(), SyncError> {
        if (self.options.stop)() {
            Err(SyncError::Stopped)
        } else {
            Ok(())
        }
    }

    fn beside(&self, item: &Item, mine: &str) -> (String, Url, String) {
        self.shelf.beside(&self.collection, &item.href, mine, self.options.copy_title)
    }

    /// The server's version `text` (`etag`) of the entry `id` meets what is here.
    fn meet(&mut self, id: &str, url: &Url, etag: &str, text: &str) -> Result<(), SyncError> {
        if self.is_unreadable(id)? {
            return Ok(());
        }
        let (mut received, mut came_back, mut kept) = (false, false, None);
        self.shelf.at_once(|shelf| {
            let Some(mut item) = shelf.read(id)? else {
                received = true;
                return Ok(shelf.write(id, Some(&Item::from_server(url, etag, text)))?);
            };
            let was = item.clone();
            let sent = was.on_its_way();
            // An entry made here is on the server under a name only this device knew: it was sent and it
            // arrived, whatever the server made of the text. So what was sent is what both started from.
            let known = was.base.as_ref().or(was.sent.last());
            let still_old = was.base.as_deref().is_some_and(|base| same(base, text));
            item.base = Some(text.to_string());
            item.etag = Some(etag.to_string());
            item.open = false;
            if was.sent_long_ago() {
                // the version that was deleted is still there: that request does not arrive any more
                item.sent_deletion = false;
            }
            if !still_old {
                // Another version: what was sent under the old one's tag cannot arrive any more.
                item.sent.clear();
                item.sent_deletion = false;
            }
            received = !known.is_some_and(|base| same(base, text));
            if item.deleted {
                // What was deleted is the version the person saw, or one this device sent itself.
                let ours = known.into_iter().chain(sent).any(|seen| same(seen, text));
                if !ours {
                    item.deleted = false;
                    item.mine = None;
                    item.refused = None;
                    came_back = true;
                }
                return Ok(shelf.write(id, Some(&item))?);
            }
            // A change that was sent and then taken back is a change to the old words.
            let taken_back = || was.base.clone().filter(|_| was.open || !sent.is_empty());
            if let Some(mine) = item.mine.take().or_else(taken_back) {
                item.refused = None;
                match merge_sent(known.map(String::as_str), sent, &mine, text) {
                    Merged::Theirs => received = false,
                    Merged::Both(both) => {
                        item.mine = Some(both);
                        item.edit += 1;
                    }
                    Merged::Conflict => {
                        // The version beside it is written first: stopped in between, nothing is lost, and
                        // the next time it is the same one.
                        let (copy, at, words) = self.beside(&was, &mine);
                        if shelf.read(&copy)?.is_none() {
                            shelf.write(&copy, Some(&Item { copy_of: Some(id.to_string()), ..Item::made_here(&at, &words) }))?;
                        }
                        kept = Some(copy);
                    }
                }
            }
            Ok(shelf.write(id, Some(&item))?)
        })?;
        self.report.received += usize::from(received);
        if came_back {
            self.report.came_back.push(id.to_string());
        }
        if let Some(copy) = kept {
            self.report.kept_both.push((id.to_string(), copy));
        }
        Ok(())
    }

    /// Whether the entry's file here cannot be read and has to stay (a newer program wrote it): the entry is
    /// left alone, and the others go on.
    fn is_unreadable(&mut self, id: &str) -> Result<bool, SyncError> {
        match self.shelf.read(id) {
            Err(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::Unsupported) => {
                self.report.unusable += 1;
                Ok(true)
            }
            Err(e) => Err(e.into()),
            Ok(_) => Ok(false),
        }
    }

    /// The entry `id` is not on the server (any more).
    fn lose(&mut self, id: &str) -> Result<(), SyncError> {
        if self.is_unreadable(id)? {
            return Ok(());
        }
        let (mut removed, mut came_back) = (false, false);
        self.shelf.update(id, |now| {
            Ok(now.and_then(|mut item| {
                if item.deleted {
                    return None;
                }
                let touched = item.mine.is_some() || item.open || item.deletion_on_its_way() || !item.on_its_way().is_empty();
                if !touched {
                    removed = true;
                    return None;
                }
                // Changed here, or a deletion that was taken back: it is made again. One that was never seen
                // there is still to be sent.
                if let Some(base) = item.base.take() {
                    came_back = true;
                    item.mine = item.mine.or(Some(base));
                    item.sent.clear();
                }
                item.etag = None;
                item.open = false;
                item.sent_deletion = false;
                Some(item)
            }))
        })?;
        self.report.removed += usize::from(removed);
        if came_back {
            self.report.came_back.push(id.to_string());
        }
        Ok(())
    }

    /// All pages of what changed since `token`, as one.
    fn all_changes(&self, token: Option<&str>) -> Result<Changes, SyncError> {
        let (mut changed, mut gone): (BTreeMap<String, (Url, String)>, BTreeMap<String, Url>) = Default::default();
        let mut unclear: BTreeMap<String, Url> = BTreeMap::new();
        let mut token = token.map(str::to_string);
        for _ in 0..PAGES_MAX {
            self.go_on()?;
            let page = self.client.changes(&self.at, token.as_deref())?;
            // the later word counts
            for (url, tag) in page.changed.into_iter().map(|(url, tag)| (self.here(&url), tag)) {
                gone.remove(&url.key());
                changed.insert(url.key(), (url, tag));
            }
            for url in page.unclear.iter().map(|url| self.here(url)) {
                gone.remove(&url.key());
                unclear.insert(url.key(), url);
            }
            for url in page.gone.iter().map(|url| self.here(url)) {
                changed.remove(&url.key());
                unclear.remove(&url.key());
                gone.insert(url.key(), url);
            }
            if changed.len() + gone.len() + unclear.len() > 2 * ITEMS_MAX {
                break;
            }
            let moved = page.token.is_some() && page.token != token;
            if page.token.is_some() {
                token = page.token;
            }
            if !page.more {
                return Ok(Changes { changed: changed.into_values().collect(), gone: gone.into_values().collect(), unclear: unclear.into_values().collect(), token, more: false });
            }
            if !moved {
                break;
            }
        }
        Err(DavError::Strange(String::from("the server's list of changes has no end")).into())
    }

    /// What changed on the server comes here.
    fn pull(&mut self) -> Result<(), SyncError> {
        let state = self.shelf.state();
        let about = self.client.about(&self.collection, self.kind)?;
        if let Some(at) = &about.url {
            self.at = at.as_folder();
        }
        let loaded = self.shelf.load()?;
        for id in &loaded.broken {
            // one that cannot be moved either is left out below; what waited in it is not sent, so it is said
            if self.shelf.set_aside(id).unwrap_or(false) {
                self.report.unusable += 1;
            }
        }
        let on_server: BTreeMap<String, &Item> = loaded
            .items
            .values()
            .filter(|i| i.base.is_some())
            .filter_map(|i| i.url().map(|u| (u.key(), i)))
            .collect();
        // A file that cannot be read may be any entry: all are compared.
        let token = state.token.clone().filter(|_| loaded.broken.is_empty() && about.can_sync);
        let mut full = token.is_none();
        let unchanged = !about.can_sync && about.ctag.is_some() && about.ctag == state.ctag && loaded.broken.is_empty();
        let Changes { changed, mut gone, unclear, token: mut new_token, .. } = if unchanged {
            full = false;
            Changes::default()
        } else if about.can_sync {
            let mut answer = self.all_changes(token.as_deref());
            if matches!(answer, Err(SyncError::Dav(DavError::TokenGone))) && token.is_some() {
                full = true;
                answer = self.all_changes(None);
            }
            match answer {
                Ok(all) => all,
                Err(SyncError::Dav(DavError::Unsupported | DavError::Refused(_) | DavError::Gone | DavError::TokenGone | DavError::Server(_) | DavError::Strange(_))) => {
                    full = true;
                    self.listing()?
                }
                Err(e) => return Err(e),
            }
        } else {
            self.listing()?
        };
        let named: BTreeSet<String> = changed.iter().map(|(u, _)| u.key()).chain(unclear.iter().map(Url::key)).collect();
        if full {
            gone = on_server
                .iter()
                .filter(|(key, _)| !named.contains(*key))
                .filter_map(|(_, item)| item.url())
                .collect();
        }
        let going = gone.iter().filter(|u| on_server.contains_key(&u.key())).count();
        if going >= MANY && going * 2 > on_server.len() {
            // Most of it is gone at once: a server that is being set up again says that too. The plain list,
            // asked for once more, decides.
            let list = self.listing()?;
            let there: BTreeSet<String> = list.changed.iter().map(|(u, _)| u.key()).chain(list.unclear.iter().map(Url::key)).collect();
            if gone.iter().any(|u| there.contains(&u.key())) {
                gone.retain(|u| !there.contains(&u.key()));
                new_token = None;
            }
        }
        let mut next = State {
            token: new_token,
            ctag: about.ctag.clone(),
            unusable: state.unusable.clone(),
            ..State::default()
        };
        let mut wanted: BTreeMap<String, Url> = BTreeMap::new();
        for (url, tag) in &changed {
            let key = url.key();
            let have = on_server.get(&key).and_then(|i| i.etag.as_deref()) == Some(tag.as_str());
            let looked_at = next.unusable.get(&key) == Some(tag);
            if !have && !looked_at {
                next.unusable.remove(&key);
                wanted.insert(key, url.clone());
            }
        }
        // named without a version: it is there, and only its text says what it is
        for url in unclear {
            wanted.entry(url.key()).or_insert(url);
        }
        for href in &state.owed {
            if let Ok(url) = Url::parse(href) {
                wanted.entry(url.key()).or_insert(url);
            }
        }
        let tags: BTreeMap<String, &String> = changed.iter().map(|(u, t)| (u.key(), t)).collect();
        let wanted: Vec<Url> = wanted.into_values().collect();
        for batch in wanted.chunks(BATCH) {
            self.go_on()?;
            let mut left: BTreeMap<String, &Url> = batch.iter().map(|u| (u.key(), u)).collect();
            for got in self.fetch(batch)? {
                match got {
                    Fetched::Entry { url, etag, text } => {
                        left.remove(&url.key());
                        self.meet(&id_of(&url), &url, &etag, &text)?;
                    }
                    Fetched::Gone(url) => {
                        left.remove(&url.key());
                        self.lose(&id_of(&url))?;
                    }
                    Fetched::Unusable(url) => {
                        left.remove(&url.key());
                        let tag = tags.get(&url.key()).map(|t| (*t).clone()).unwrap_or_default();
                        next.unusable.insert(url.key(), tag);
                    }
                    // It stays in `left`: asked for again next time, and the others go on.
                    Fetched::NotNow(_) => {}
                }
            }
            // named and not handed out: asked for again next time
            next.owed.extend(left.values().map(|u| u.to_string()));
        }
        for url in &gone {
            next.unusable.remove(&url.key());
            self.lose(&id_of(url))?;
        }
        self.report.unusable += next.unusable.len() + next.owed.len();
        self.report.about = Some(about);
        if unchanged {
            next = State { owed: next.owed, unusable: next.unusable, ..state };
        }
        // Last: everything up to the token is here.
        self.shelf.save_state(&next)?;
        Ok(())
    }

    /// The server took `text`, sent from `item`: `etag` is its version there.
    fn landed(&mut self, id: &str, item: &Item, etag: &str, text: &str) -> Result<(), SyncError> {
        self.shelf.update(id, |now| {
            Ok(now.map(|mut now| {
                let before = now.base.replace(text.to_string());
                now.etag = Some(etag.to_string());
                now.settled();
                if now.edit == item.edit {
                    now.mine = None;
                    now.refused = None;
                } else if !now.deleted {
                    // Changed again while it was sent. Back to what the server had is a change as well.
                    now.mine = now.mine.or(before).filter(|mine| mine != text);
                }
                now
            }))
        })?;
        self.report.sent += 1;
        Ok(())
    }

    fn refuse(&mut self, id: &str, item: &Item, why: Refusal) -> Result<(), SyncError> {
        self.shelf.update(id, |now| {
            Ok(now.map(|mut now| {
                // the server's answer is no: nothing of it is on its way
                now.settled();
                if now.edit == item.edit {
                    now.refused = Some(why);
                }
                now
            }))
        })?;
        self.report.refused.push(id.to_string());
        Ok(())
    }

    /// Fetches the entry at `url` as it is now and lets it meet what is here. `false` when what the server has
    /// cannot be used.
    fn look_again(&mut self, id: &str, url: &Url) -> Result<bool, SyncError> {
        // Asked for as a list of one, so that the entity tag is spelled as in every list; alone, when the
        // server does not answer that.
        let got = self.fetch(std::slice::from_ref(url))?.pop();
        let got = match got {
            Some(got) => got,
            None => self.client.get_or_not(&self.there(url))?,
        };
        match got {
            Fetched::Entry { etag, text, .. } => self.meet(id, url, &etag, &text)?,
            Fetched::Gone(_) => self.lose(id)?,
            Fetched::Unusable(_) | Fetched::NotNow(_) => return Ok(false),
        }
        Ok(true)
    }

    /// Notes on disk that `text` of `item` (a deletion: `None`) is sent now, before it is; `false` when the
    /// person changed the entry in this moment.
    fn sending(&self, id: &str, item: &Item, text: Option<&str>) -> Result<bool, SyncError> {
        let mut same_edit = false;
        self.shelf.update(id, |now| {
            Ok(now.map(|mut now| {
                same_edit = now.edit == item.edit;
                if same_edit {
                    now.sending(text);
                }
                now
            }))
        })?;
        Ok(same_edit)
    }

    /// Sends what waits of the entry `id`.
    fn push_one(&mut self, id: &str) -> Result<(), SyncError> {
        for _ in 0..TRIES {
            self.go_on()?;
            let Some(item) = self.shelf.read(id)?.filter(Item::waits) else {
                return Ok(());
            };
            let Some(url) = item.url() else { return Ok(()) };
            if item.open || (item.etag.is_none() && item.base.is_some()) {
                // The last request has no answer: what the server has says whether it arrived.
                if !self.look_again(id, &url)? {
                    return Ok(()); // not to be had now: it waits
                }
                continue;
            }
            let answer = match (&item.etag, item.deleted, &item.mine) {
                (None, true, _) => {
                    // the server does not have it
                    self.shelf.update(id, |now| Ok(now.filter(|now| now.edit != item.edit)))?;
                    return Ok(());
                }
                (Some(tag), true, _) => {
                    if !self.sending(id, &item, None)? {
                        continue;
                    }
                    match self.client.delete(&self.there(&url), tag) {
                        Ok(()) => {
                            self.shelf.update(id, |now| {
                                // taken back in this moment: it is made again
                                Ok(now.filter(|now| now.edit != item.edit).map(|mut now| {
                                    now.settled();
                                    Item { mine: now.mine.take().or(now.base.take()), etag: None, ..now }
                                }))
                            })?;
                            self.report.sent += 1;
                            return Ok(());
                        }
                        Err(e) => Err(e),
                    }
                }
                (tag, false, Some(text)) => {
                    if !self.sending(id, &item, Some(text))? {
                        continue;
                    }
                    let when = tag.as_deref().map_or(When::New, When::Still);
                    self.client.put(&self.there(&url), self.kind, text, &when).map(|tag| (tag, text))
                }
                (_, false, None) => return Ok(()),
            };
            match answer {
                Ok((Some(tag), text)) => return self.landed(id, &item, &tag, text),
                Ok((None, _)) => {
                    // The server wrote it in its own way, or does not say its version. It is not here for good
                    // before it was seen there: a "not there" means that it still has to be sent.
                    let received = self.report.received;
                    if !self.look_again(id, &url)? {
                        return Ok(());
                    }
                    self.report.received = received; // the person's own words
                    if !self.shelf.read(id)?.is_some_and(|now| now.waits()) {
                        self.report.sent += 1;
                        return Ok(());
                    }
                }
                Err(DavError::Changed) => {
                    if !self.look_again(id, &url)? {
                        return self.refuse(id, &item, Refusal::NotTaken);
                    }
                    // The very version that was named, and still "changed": the server compares its tags in
                    // a way of its own (`W/"1"`). It gets the bare tag.
                    let now = self.shelf.read(id)?;
                    if let Some(now) = now.filter(|now| now.waits() && now.etag.is_some() && now.etag == item.etag) {
                        let bare = now.etag.as_deref().and_then(|t| t.strip_prefix("W/")).map(str::to_string);
                        match bare {
                            Some(bare) => {
                                self.shelf.update(id, |now| Ok(now.map(|now| Item { etag: Some(bare), ..now })))?;
                            }
                            None => return self.refuse(id, &item, Refusal::NotTaken),
                        }
                    }
                }
                Err(DavError::Gone) => self.lose(id)?,
                Err(DavError::UidTaken(there)) => return self.uid_taken(id, &item, there),
                Err(DavError::Refused(403)) => return self.refuse(id, &item, Refusal::ReadOnly),
                Err(DavError::Full) => return self.refuse(id, &item, Refusal::Full),
                Err(DavError::Refused(_) | DavError::Unsupported) => return self.refuse(id, &item, Refusal::NotTaken),
                // One entry a server stumbles over does not hold up the others. Whether it was taken is not
                // known: the next sync looks first.
                Err(DavError::Server(500 | 501)) => {
                    self.shelf.update(id, |now| {
                        Ok(now.map(|now| if now.edit == item.edit { Item { refused: Some(Refusal::NotTaken), ..now } } else { now }))
                    })?;
                    self.report.refused.push(id.to_string());
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// The server has another entry with the UID of this new one (the same invitation, taken in twice): the
    /// two become one.
    fn uid_taken(&mut self, id: &str, item: &Item, there: Option<String>) -> Result<(), SyncError> {
        let url = there.and_then(|href| self.at.join(&href).ok()).filter(|u| self.at.holds(u)).map(|u| self.here(&u)).filter(|u| id_of(u) != id);
        let (Some(url), None, Some(mine)) = (url, &item.base, &item.mine) else {
            return self.refuse(id, item, Refusal::NotTaken);
        };
        let other = id_of(&url);
        if !self.look_again(&other, &url)? {
            return self.refuse(id, item, Refusal::NotTaken);
        }
        let mut kept = None;
        self.shelf.at_once(|shelf| {
            let Some(mut there) = shelf.read(&other)? else { return Ok(()) };
            if !shelf.read(id)?.is_some_and(|now| now.edit == item.edit) {
                return Ok(());
            }
            let theirs = there.text().unwrap_or_default().to_string();
            if there.deleted {
                // deleted here and taken in anew before the server heard of either
                there.deleted = false;
                there.refused = None;
                there.mine = Some(mine.clone());
                there.edit += 1;
                shelf.write(&other, Some(&there))?;
                return Ok(shelf.write(id, None)?);
            }
            match merge(None, mine, &theirs) {
                Merged::Theirs => {}
                Merged::Both(both) => {
                    there.mine = Some(both);
                    there.edit += 1;
                    shelf.write(&other, Some(&there))?;
                }
                Merged::Conflict => {
                    let (copy, at, words) = self.beside(&there, mine);
                    if shelf.read(&copy)?.is_none() {
                        shelf.write(&copy, Some(&Item { copy_of: Some(other.clone()), ..Item::made_here(&at, &words) }))?;
                    }
                    kept = Some(copy);
                }
            }
            Ok(shelf.write(id, None)?)
        })?;
        if let Some(copy) = kept {
            self.report.kept_both.push((other, copy));
        }
        Ok(())
    }

    /// What waits here goes to the server.
    fn push(&mut self) -> Result<(), SyncError> {
        let writable = self.report.about.as_ref().is_none_or(|a| a.writable);
        let mut done: BTreeSet<String> = BTreeSet::new();
        // twice: a conflict makes a new entry to send
        for _ in 0..2 {
            let loaded = self.shelf.load()?;
            let mut waiting: Vec<(&String, &Item)> = loaded.items.iter().filter(|(_, i)| i.waits()).collect();
            // what is deleted first: a new entry may have its UID
            waiting.sort_by_key(|(_, i)| !i.deleted);
            for (id, item) in waiting {
                if !done.insert(id.clone()) || (item.refused.is_some() && !self.options.retry_refused) {
                    continue;
                }
                if writable {
                    self.push_one(id)?;
                } else {
                    self.refuse(id, item, Refusal::ReadOnly)?;
                }
            }
        }
        Ok(())
    }
}

/// Syncs the collection at `collection` with `shelf`. The report says what was done, also of a sync that
/// stopped.
pub fn sync(client: &Client, shelf: &Shelf, collection: &Url, options: &Options<'_>) -> (Report, Result<(), SyncError>) {
    let held = match shelf.lock_sync() {
        Ok(held) => held,
        Err(ShelfError::Busy) => return (Report::default(), Err(SyncError::Running)),
        Err(e) => return (Report::default(), Err(e.into())),
    };
    let collection = collection.as_folder();
    let mut run = Run { client, shelf, at: collection.clone(), collection, kind: shelf.kind, options, report: Report::default() };
    let result = run.pull().and_then(|()| run.push());
    if let Ok((waiting, refused)) = shelf.waiting() {
        run.report.waiting = waiting - refused;
    }
    drop(held);
    (run.report, result)
}

#[cfg(test)]
#[path = "sync_test.rs"]
pub(crate) mod sync_test;
#[cfg(all(test, feature = "net"))]
#[path = "real_test.rs"]
mod real_test;
