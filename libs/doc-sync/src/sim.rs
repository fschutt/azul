//! A world for the tests: some people with a device each, one log, one store, connections that lose,
//! double, delay and reorder, partitions, crashes, wrong clocks, and random edits. Every character that is
//! typed is another one, so it can be found again wherever it ends up.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

use crate::{
    id::Person,
    model::{Block, Grid, Node},
    op::{Attrs, Kind, Owner, Place, Value},
    replica::Replica,
    session::{Added, Pace, Device, Journal, LinkError, Links, Log, Peers, Session, Standing, Store},
    state::Role,
    Entry, On, Rights,
};

#[derive(Clone, Debug)]
pub(crate) struct Rng(pub u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

pub(crate) fn person(n: u8) -> Person {
    Person([n + 1; 16])
}

/// The signed list of members: what everybody's role was after each entry.
#[derive(Clone, Debug, Default)]
pub(crate) struct Members {
    pub entries: Vec<BTreeMap<Person, Role>>,
    /// How many lines stay before a snapshot. 0 in most worlds: a test about text that goes would need hundreds of lines else.
    pub history: u64,
    pub released_level: u16,
}

impl Rights for Members {
    fn latest(&self) -> u64 {
        self.entries.len() as u64 - 1
    }

    fn role(&self, who: Person, at: u64) -> Option<Role> {
        self.entries.get(at as usize).map(|e| e.get(&who).copied().unwrap_or(Role::None))
    }

    fn released_level(&self) -> u16 {
        self.released_level
    }

    fn history(&self) -> u64 {
        self.history
    }
}

pub(crate) fn members(n: u8) -> Members {
    let all = (0..n).map(|i| (person(i), if i == 0 { Role::Manage } else { Role::Edit })).collect();
    Members { entries: vec![all], history: 0, released_level: 0 }
}

#[derive(Default)]
pub(crate) struct Shared {
    pub log: Vec<Entry>,
    pub store: BTreeMap<String, Vec<u8>>,
    pub inbox: Vec<VecDeque<(Person, Vec<u8>)>>,
    /// The partition each site is in, for the peers.
    pub island: Vec<u64>,
    pub log_up: Vec<bool>,
    pub now: u64,
    pub members: Members,
    pub rng: Option<Rng>,
    /// One message in so many is lost, doubled, or overtakes others; 0: none.
    pub noise: u64,
    /// One call in so many fails; an added line may be there all the same.
    pub faults: u64,
    /// So many of the next lines of each site say nothing to anybody.
    pub void: Vec<u64>,
    pub became: Vec<Added>,
    /// How many lines were handed out, and which files were opened.
    pub lines_read: usize,
    pub opened: Vec<String>,
}

impl Shared {
    fn chance(&mut self, n: u64) -> bool {
        n > 0 && self.rng.as_mut().is_some_and(|r| r.one_in(n))
    }
}

pub(crate) struct Wire {
    pub shared: Rc<RefCell<Shared>>,
    pub site: usize,
    pub skew: i64,
    pub rng: Rng,
}

impl Clone for Wire {
    fn clone(&self) -> Wire {
        Wire { shared: Rc::clone(&self.shared), site: self.site, skew: self.skew, rng: self.rng.clone() }
    }
}

impl Log for Wire {
    fn read(&mut self, from: u64, most: usize) -> Result<Vec<Entry>, LinkError> {
        let mut s = self.shared.borrow_mut();
        let faults = s.faults;
        if !s.log_up[self.site] || s.chance(faults) {
            return Err(LinkError("no log".into()));
        }
        let page: Vec<Entry> = s.log.iter().skip(from as usize - 1).take(most).cloned().collect();
        s.lines_read += page.len();
        Ok(page)
    }

    fn add(&mut self, line: &[u8]) -> Result<(), LinkError> {
        let mut s = self.shared.borrow_mut();
        let faults = s.faults;
        if !s.log_up[self.site] || s.chance(faults * 2) {
            return Err(LinkError("no log".into()));
        }
        let number = s.log.len() as u64 + 1;
        let entry = if s.void[self.site] == 0 {
            Entry { number, by: person(self.site as u8), rights: s.members.latest(), body: line.to_vec() }
        } else {
            s.void[self.site] -= 1;
            s.became[self.site] = Added::SaysNothing;
            Entry { number, by: Person::default(), rights: 0, body: Vec::new() }
        };
        s.log.push(entry);
        // The line is there, and its author does not learn it.
        if s.chance(faults * 2) { Err(LinkError("no answer".into())) } else { Ok(()) }
    }

    fn added(&mut self) -> Added {
        std::mem::take(&mut self.shared.borrow_mut().became[self.site])
    }
}

impl Peers for Wire {
    fn send(&mut self, message: &[u8]) {
        let mut s = self.shared.borrow_mut();
        let from = person(self.site as u8);
        for to in 0..s.inbox.len() {
            if to == self.site || s.island[to] != s.island[self.site] {
                continue;
            }
            let noise = s.noise;
            if s.chance(noise) {
                continue;
            }
            let times = if s.chance(noise) { 2 } else { 1 };
            for _ in 0..times {
                let len = s.inbox[to].len() as u64;
                let back = if s.chance(noise) { s.rng.as_mut().map_or(0, |r| r.below(len + 1)) } else { 0 };
                s.inbox[to].insert((len - back) as usize, (from, message.to_vec()));
            }
        }
    }

    fn next(&mut self) -> Option<(Person, Vec<u8>)> {
        self.shared.borrow_mut().inbox[self.site].pop_front()
    }
}

impl Store for Wire {
    fn list(&mut self) -> Result<Vec<String>, LinkError> {
        Ok(self.shared.borrow().store.keys().cloned().collect())
    }

    fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>, LinkError> {
        let mut s = self.shared.borrow_mut();
        s.opened.push(name.to_string());
        Ok(s.store.get(name).cloned())
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), LinkError> {
        let mut s = self.shared.borrow_mut();
        let faults = s.faults;
        if s.chance(faults) {
            return Err(LinkError("no store".into()));
        }
        s.store.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), LinkError> {
        self.shared.borrow_mut().store.remove(name);
        Ok(())
    }
}

impl Device for Wire {
    fn now(&self) -> u64 {
        self.shared.borrow().now.saturating_add_signed(self.skew)
    }

    fn random(&mut self) -> u64 {
        self.rng.next()
    }
}

/// The two files of a device; `cut` makes the next so many saves fail.
#[derive(Clone, Default)]
pub(crate) struct Files {
    pub state: Option<Vec<u8>>,
    pub steps: Option<Vec<u8>>,
    pub saves: u64,
    pub fail: bool,
}

impl Journal for Files {
    fn load(&mut self) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), LinkError> {
        Ok((self.state.clone(), self.steps.clone()))
    }

    fn save_state(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        if self.fail {
            return Err(LinkError("disk full".into()));
        }
        self.state = Some(bytes.to_vec());
        self.saves += 1;
        Ok(())
    }

    fn save_steps(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        if self.fail {
            return Err(LinkError("disk full".into()));
        }
        self.steps = Some(bytes.to_vec());
        self.saves += 1;
        Ok(())
    }
}

pub(crate) struct Site {
    pub wire: Wire,
    pub files: Files,
    pub session: Session,
    /// Typed since the device saved: a crash may lose it.
    pub unsaved: Vec<String>,
}

pub(crate) struct World {
    pub shared: Rc<RefCell<Shared>>,
    pub sites: Vec<Site>,
    pub rng: Rng,
    pub pace: Pace,
    next_char: u32,
    /// Everything that was typed, one character or one value each.
    pub typed: BTreeSet<String>,
    typed_by: Vec<(usize, String)>,
    /// What somebody who saw it removed or replaced, or its author took back, or a crash took.
    pub gone: BTreeSet<String>,
    pub trace: Vec<String>,
    /// Look after each tick, too.
    pub loud: bool,
    /// Nobody gets the right to write back at the end.
    pub roles_stay: bool,
    /// Snapshots gone on from, own steps done again, horizons that moved, people who came late.
    pub counts: [u64; 3],
}

pub(crate) fn tick(site: &mut Site) -> crate::Report {
    // Whatever somebody says how far the others have read, the document is the same.
    let line = site.session.replica.line();
    site.session.floor = (site.wire.rng.one_in(2)).then(|| line - site.wire.rng.below(4).min(line));
    let (mut log, mut peers, mut store, mut device) =
        (site.wire.clone(), site.wire.clone(), site.wire.clone(), site.wire.clone());
    let members = site.wire.shared.borrow().members.clone();
    let mut links = Links {
        log: &mut log,
        rights: &members,
        peers: &mut peers,
        store: &mut store,
        journal: &mut site.files,
        device: &mut device,
    };
    let report = site.session.tick(&mut links);
    site.wire.rng = device.rng;
    if !matches!(report.standing, Standing::NotSaved(_)) {
        site.unsaved.clear();
    }
    report
}

/// Which parts of two states are not the same.
fn difference(a: &crate::state::State, b: &crate::state::State) -> String {
    let mut out = vec![format!("line {} {}, horizon {} {}, high {} {}", a.line, b.line, a.horizon, b.horizon, a.high, b.high)];
    if a.next != b.next {
        out.push(format!("next {:?}\n{:?}", a.next, b.next));
    }
    if a.recs != b.recs {
        out.push(format!("recs {:?}\n{:?}", a.recs, b.recs));
    }
    if a.undone != b.undone {
        out.push(format!("undone {:?}\n{:?}", a.undone, b.undone));
    }
    if a.marks != b.marks {
        out.push(format!("marks {:?}\n{:?}", a.marks, b.marks));
    }
    let keys: BTreeSet<_> = a.regs.keys().chain(b.regs.keys()).collect();
    for key in keys {
        let sorted = |s: &crate::state::State| {
            let mut w = s.regs.get(key).cloned();
            w.iter_mut().for_each(|w| w.sort_by_key(|w| w.id));
            w
        };
        if sorted(a) != sorted(b) {
            out.push(format!("field {key:?}: {:?}\n{:?}", sorted(a), sorted(b)));
        }
    }
    let places: BTreeSet<_> = a.places.keys().chain(b.places.keys()).collect();
    for place in places {
        let spans = |s: &crate::state::State| -> Vec<String> {
            let seq = s.places.get(place).map(|q| q.iter().cloned().collect::<Vec<_>>()).unwrap_or_default();
            let one = |s: &crate::seq::Span| (0..s.len).map(move |k| s.id.plus(k)).collect::<Vec<_>>();
            seq.iter()
                .flat_map(|s| one(s).into_iter().map(move |id| (id, s)))
                .map(|(id, s)| {
                    let head = if id == s.id { format!("{:?} {:?} {:?}", s.parent, s.side, s.key) } else { "chain".into() };
                    let head = if s.chained() { "chain".to_string() } else { head };
                    format!("{id:?} {head} dels {:?} dead {} shown {} attrs {:?}", s.dels, s.dead, s.shown, s.attrs)
                })
                .collect()
        };
        let (x, y) = (spans(a), spans(b));
        if x != y {
            let at = x.iter().zip(&y).position(|(p, q)| p != q).unwrap_or(x.len().min(y.len()));
            out.push(format!("place {place:?} at {at} of {} {}: {:?}\n{:?}", x.len(), y.len(), x.get(at), y.get(at)));
        }
    }
    out.join("\n  ")
}

/// The words in a value.
fn words(value: &Value) -> String {
    match value {
        Value::Text(t) => t.to_string(),
        Value::Formula(parts) => {
            parts.iter().filter_map(|p| if let crate::op::Part::Text(t) = p { Some(&**t) } else { None }).collect()
        }
        _ => String::new(),
    }
}

/// A document in a few lines, for a message.
pub(crate) fn brief(node: &Node) -> String {
    let mut out = String::new();
    for b in node.clone().without_ids().texts.values().flatten() {
        out.push_str(&format!("[{:?}{}]", b.node.fields, if b.node.grids.is_empty() { "" } else { " grid" }));
        for p in &b.pieces {
            out.push_str(&format!(" {}{:?}", p.text, p.attrs));
        }
        out.push('\n');
    }
    out
}

pub(crate) fn body() -> Place {
    Place::new(Owner::Root, Kind::Text, "body")
}

pub(crate) fn slides() -> Place {
    Place::new(Owner::Root, Kind::List, "slides")
}

fn open(wire: &mut Wire, files: &mut Files) -> Session {
    let (mut log, mut peers, mut store) = (wire.clone(), wire.clone(), wire.clone());
    let members = wire.shared.borrow().members.clone();
    let who = person(wire.site as u8);
    let mut device = wire.clone();
    let mut links = Links {
        log: &mut log,
        rights: &members,
        peers: &mut peers,
        store: &mut store,
        journal: files,
        device: &mut device,
    };
    let session = Session::open(who, &mut links).expect("the journal reads");
    wire.rng = device.rng;
    session
}

impl World {
    pub(crate) fn new(seed: u64, people: u8) -> World {
        let mut rng = Rng(seed);
        let n = usize::from(people);
        let shared = Rc::new(RefCell::new(Shared {
            inbox: vec![VecDeque::new(); n],
            island: vec![0; n],
            log_up: vec![true; n],
            void: vec![0; n],
            became: vec![Added::Counts; n],
            now: 1_700_000_000_000,
            members: members(people),
            rng: Some(Rng(rng.next())),
            ..Shared::default()
        }));
        let sites = (0..n).map(|site| {
            let skew = if site == 1 { 3_600_000 } else { 0 };
            let mut wire = Wire { shared: Rc::clone(&shared), site, skew, rng: Rng(rng.next()) };
            let mut files = Files::default();
            let session = open(&mut wire, &mut files);
            Site { wire, files, session, unsaved: Vec::new() }
        });
        let sites = sites.collect();
        World {
            shared,
            sites,
            rng,
            pace: Pace::default(),
            next_char: 0x4e00,
            typed: BTreeSet::new(),
            typed_by: Vec::new(),
            gone: BTreeSet::new(),
            trace: Vec::new(),
            loud: false,
            roles_stay: false,
            counts: [0; 3],
        }
    }

    /// Everybody writes and forgets at this pace from now on.
    pub(crate) fn set_pace(&mut self, pace: Pace) {
        self.pace = pace;
        self.sites.iter_mut().for_each(|s| s.session.pace = pace);
    }

    pub(crate) fn replica(&self, site: usize) -> &Replica {
        &self.sites[site].session.replica
    }

    pub(crate) fn now(&self, site: usize) -> u64 {
        self.sites[site].wire.now()
    }

    /// The program ends without a word and starts again.
    pub(crate) fn crash(&mut self, site: usize) {
        let s = &mut self.sites[site];
        self.gone.extend(s.unsaved.drain(..));
        self.counts[0] += s.session.replica.counts[0];
        self.counts[1] += s.session.replica.counts[1];
        s.session = open(&mut s.wire, &mut s.files);
        s.session.pace = self.pace;
    }

    pub(crate) fn char(&mut self, site: usize) -> char {
        loop {
            self.next_char += 1;
            if self.next_char == 0xa000 {
                self.next_char = 0x2_0000;
            }
            if let Some(c) = char::from_u32(self.next_char) {
                self.typed.insert(c.to_string());
                self.typed_by.push((site, c.to_string()));
                self.sites[site].unsaved.push(c.to_string());
                return c;
            }
        }
    }

    pub(crate) fn word(&mut self, site: usize) -> String {
        let n = 1 + self.rng.below(4);
        let word: String = (0..n).map(|_| self.char(site)).collect();
        self.trace.push(format!("{site} types {word} as {:?}", self.replica(site).me()));
        word
    }

    /// One value, found again as a whole: a character of its own in it is what counts.
    fn forget(&mut self, text: &str) {
        self.gone.extend(text.chars().map(|c| c.to_string()));
    }

    fn forget_node(&mut self, node: &Node) {
        self.forget(&node.all_text());
    }

    /// Deletes, or replaces what the replica shows for `owner`: that and what is beside it is seen.
    fn forget_field(&mut self, site: usize, owner: Owner, field: &str) {
        let f = self.replica(site).state().field(owner, field);
        for v in std::iter::once(&f.shown).chain(f.beside.iter().map(|b| &b.1)) {
            self.forget(&words(v));
        }
    }

    /// What waits beside the fields of what is about to be deleted.
    fn forget_beside(&mut self, site: usize, inside: impl Fn(&Replica, Owner) -> bool) {
        let replica = self.replica(site);
        let mut texts = Vec::new();
        for c in replica.conflicts() {
            if inside(replica, c.owner) {
                texts.extend(c.others.iter().filter_map(|o| o.1.as_text().map(str::to_string)));
            }
        }
        for t in texts {
            self.forget(&t);
        }
    }

    pub(crate) fn edit(&mut self, site: usize) {
        let what = self.rng.below(100);
        let goes_on = self.rng.one_in(2);
        let now = self.now(site);
        if self.replica(site).stopped().is_some() || self.replica(site).is_waiting() {
            return;
        }
        self.trace.push(format!("{site}: edit {what}"));
        match what {
            // typing
            0..=34 => {
                let word = self.word(site);
                let r = &mut self.sites[site].session.replica;
                let len = r.state().places.get(&body()).map_or(0, |s| s.len());
                let at = self.rng.below(len + 1);
                let bold = self.rng.one_in(4);
                let attrs: Attrs =
                    if bold { Arc::new([(Arc::from("b"), Value::Bool(true))].into()) } else { Attrs::default() };
                r.edit(now, goes_on, |e| e.text(&body(), at, &word, &attrs)).expect("typing");
            }
            // a new paragraph, sometimes a table
            35..=42 => {
                let table = self.rng.one_in(4);
                let r = &mut self.sites[site].session.replica;
                let len = r.state().places.get(&body()).map_or(0, |s| s.len());
                let at = self.rng.below(len + 1);
                r.edit(now, goes_on, |e| {
                    let id = e.items(&body(), at, 1)?;
                    e.set_light(Owner::Item(id), "kind", Value::text(if table { "table" } else { "p" }))?;
                    if table {
                        let grid = Grid { rows: Some(3), cols: Some(2), cells: BTreeMap::new() };
                        e.become_node(Owner::Item(id), &Node::default().with_grid("t", grid))?;
                    }
                    Ok(())
                })
                .expect("a paragraph");
            }
            // deleting
            43..=57 => {
                let replica = self.replica(site);
                let len = replica.state().places.get(&body()).map_or(0, |s| s.len());
                if len == 0 {
                    return;
                }
                let at = self.rng.below(len);
                let most = if self.rng.one_in(8) { 40 } else { 4 };
                let count = (1 + self.rng.below(most)).min(len - at);
                self.forget_text(site, &body(), at, count);
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| e.delete(&body(), at, count)).expect("deleting");
            }
            // formats
            58..=62 => {
                let r = &mut self.sites[site].session.replica;
                let len = r.state().places.get(&body()).map_or(0, |s| s.len());
                if len == 0 {
                    return;
                }
                let at = self.rng.below(len);
                let count = 1 + self.rng.below(len - at);
                let key = if self.rng.one_in(2) { "b" } else { "i" };
                let value = if self.rng.one_in(3) { Value::Null } else { Value::Int(self.rng.below(3) as i64) };
                r.edit(now, goes_on, |e| e.format(&body(), at, count, key, value)).expect("a format");
            }
            // tables: cells, rows, columns
            63..=74 => self.edit_grid(site, now, goes_on),
            // slides and objects
            75..=86 => self.edit_slides(site, now, goes_on),
            87..=91 => {
                let others = self.words_of_others(site);
                let undone = self.sites[site].session.replica.undo(now);
                if undone {
                    let left = self.words_of_others(site);
                    // (An item somebody deleted knowing all in it, and that stayed for the step that is taken
                    // back now, goes with that step.)
                    let word = |c: &&char| self.typed.contains(&c.to_string()) && !self.gone.contains(&c.to_string());
                    let lost: Vec<&char> = others.difference(&left).filter(word).collect();
                    assert!(lost.is_empty(), "undo took away what others wrote: {lost:?}");
                    self.after_undo(site);
                }
            }
            92..=93 => {
                self.sites[site].session.replica.redo(now);
                // A deletion that is done again was seen when it was made; what came since is not its.
            }
            94..=96 => self.edit_comments(site, now),
            _ => self.edit_whole(site, now),
        }
    }

    /// What other sessions wrote and this copy shows, in the document or beside a field.
    fn words_of_others(&self, site: usize) -> BTreeSet<char> {
        let mine = self.replica(site).me();
        let state = self.replica(site).state();
        let mut out = BTreeSet::new();
        for (_, seq) in state.places.iter().filter(|(p, _)| state.ancestors(p.owner).into_iter().all(|i| state.shows(i))) {
            for span in seq.iter().filter(|s| s.shown && s.id.actor != mine) {
                if let crate::seq::Stuff::Text(t) = &span.stuff {
                    out.extend(t.chars());
                }
            }
        }
        for ((owner, _), writes) in &state.regs {
            if state.ancestors(*owner).into_iter().all(|i| state.shows(i)) {
                let (shown, beside) = state.pick(writes);
                let seen = shown.into_iter().chain(beside).filter_map(|ix| writes.get(ix));
                seen.filter(|w| w.id.actor != mine).for_each(|w| out.extend(words(&w.value).chars()));
            }
        }
        out
    }

    /// What this copy would be after a start from its own snapshot: the same.
    pub(crate) fn check_snapshot(&self, site: usize) {
        let settled = self.replica(site).settled();
        let bytes = settled.encode();
        let again = crate::state::State::decode(&bytes).expect("its own bytes read");
        assert!(again.encode() == bytes, "site {site}: other bytes after a start");
        assert!(
            crate::model::read(&again, Owner::Root) == crate::model::read(settled, Owner::Root),
            "site {site}: another document after a start: {}",
            difference(&again, settled)
        );
        for seq in settled.places.values().chain(self.replica(site).state().places.values()) {
            assert!(seq.in_order(), "site {site}: a sequence is out of order");
        }
    }

    /// Somebody may only read, or only comment, for a while. (The first one always manages.)
    pub(crate) fn change_role(&mut self, site: usize, role: Role) {
        let mut s = self.shared.borrow_mut();
        let mut entry = s.members.entries.last().expect("members").clone();
        entry.insert(person(site as u8), role);
        s.members.entries.push(entry);
    }

    pub(crate) fn may_edit(&self, site: usize) -> bool {
        let s = self.shared.borrow();
        s.members.entries.last().and_then(|e| e.get(&person(site as u8))).is_some_and(|r| *r >= Role::Edit)
    }

    /// Every character this session typed that does not show now was taken back or removed. Undo hides
    /// only own characters; the test of undo checks that. Here they just stop counting as lost.
    fn after_undo(&mut self, site: usize) {
        let mine = self.replica(site).me();
        let state = self.replica(site).state();
        let mut hidden = String::new();
        for seq in state.places.values() {
            for span in seq.iter().filter(|s| s.id.actor == mine && !s.shown) {
                if let crate::seq::Stuff::Text(t) = &span.stuff {
                    hidden.push_str(t);
                }
            }
        }
        for writes in state.regs.values() {
            for w in writes.iter().filter(|w| state.is_undone(w.id)) {
                hidden.push_str(&words(&w.value));
            }
        }
        // What the same session wrote in an item whose insertion was taken back goes with it. (What others
        // wrote keeps the item.)
        let mut inside = String::new();
        let gone = |owner: Owner| state.ancestors(owner).into_iter().any(|i| !state.shows(i));
        for ((owner, _), writes) in state.regs.iter().filter(|((o, _), _)| gone(*o)) {
            let _ = owner;
            writes.iter().filter(|w| w.id.actor == mine).for_each(|w| inside.push_str(&words(&w.value)));
        }
        for (_, seq) in state.places.iter().filter(|(p, _)| gone(p.owner)) {
            for span in seq.iter().filter(|s| s.id.actor == mine) {
                if let crate::seq::Stuff::Text(t) = &span.stuff {
                    inside.push_str(t);
                }
            }
        }
        self.forget(&hidden);
        self.forget(&inside);
    }

    /// The characters `at..at + count` of a text, and what the blocks among them hold.
    fn forget_text(&mut self, site: usize, place: &Place, at: u64, count: u64) {
        let state = self.replica(site).state();
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut pos = 0;
        for seg in state.segments(place) {
            for k in 0..seg.len {
                if pos >= at && pos < at + count {
                    match seg.text {
                        Some(t) => text.extend(t.chars().nth(k as usize)),
                        None => marks.push(seg.item.plus(k)),
                    }
                }
                pos += 1;
            }
        }
        let nodes: Vec<Node> = marks.iter().map(|m| crate::model::read(state, Owner::Item(*m))).collect();
        self.forget(&text);
        nodes.iter().for_each(|n| self.forget_node(n));
        self.forget_beside(site, |r, owner| r.state().ancestors(owner).iter().any(|i| marks.contains(i)));
    }

    fn edit_grid(&mut self, site: usize, now: u64, goes_on: bool) {
        let state = self.replica(site).state();
        let grids: Vec<Place> = state
            .places
            .keys()
            .filter(|p| p.kind == Kind::Axis && p.name.ends_with(".r"))
            .filter(|p| state.ancestors(p.owner).into_iter().all(|i| state.shows(i)))
            .cloned()
            .collect();
        if grids.is_empty() {
            return;
        }
        let rows = grids[self.rng.below(grids.len() as u64) as usize].clone();
        let cols = Place { name: Arc::from(rows.name.replace(".r", ".c").as_str()), ..rows.clone() };
        let count = |r: &Replica, p: &Place| r.state().places.get(p).map_or(0, |s| s.len());
        let (n, m) = (count(self.replica(site), &rows), count(self.replica(site), &cols));
        let axis = if self.rng.one_in(3) { cols.clone() } else { rows.clone() };
        let len = count(self.replica(site), &axis);
        match self.rng.below(10) {
            0..=1 => {
                let at = self.rng.below(len + 1);
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| e.items(&axis, at, 1)).expect("a line");
            }
            2 if len > 1 => {
                let at = self.rng.below(len);
                let state = self.replica(site).state();
                let line = state.places[&axis].id_at(at).expect("the line");
                let cells = crate::model::cells_by_rows(state).remove(&rows).unwrap_or_default();
                let cells = cells.into_iter().filter(|c| c.0 == line || c.1 == line);
                let nodes: Vec<Node> =
                    cells.map(|(r, c)| crate::model::read(state, Owner::Cell(r, c))).collect();
                nodes.iter().for_each(|n| self.forget_node(n));
                self.forget_beside(site, |r, owner| r.state().ancestors(owner).contains(&line));
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| e.delete(&axis, at, 1)).expect("a line goes");
            }
            _ if n > 0 && m > 0 => {
                let (row, col) = (self.rng.below(n), self.rng.below(m));
                let state = self.replica(site).state();
                let row = state.places[&rows].id_at(row).expect("the row");
                let col = state.places[&cols].id_at(col).expect("the column");
                let cell = Owner::Cell(row, col);
                if self.rng.one_in(2) {
                    self.forget_field(site, cell, "v");
                    let word = self.word(site);
                    let value = if self.rng.one_in(3) { format!("=A1+B2*{word}") } else { word };
                    let r = &mut self.sites[site].session.replica;
                    r.edit(now, goes_on, |e| e.set(cell, "v", Value::text(&value))).expect("a value");
                } else {
                    let place = Place::new(cell, Kind::Text, "text");
                    let word = self.word(site);
                    let r = &mut self.sites[site].session.replica;
                    let len = count(r, &place);
                    let at = self.rng.below(len + 1);
                    r.edit(now, goes_on, |e| e.text(&place, at, &word, &Attrs::default())).expect("a cell's text");
                }
            }
            _ => {}
        }
    }

    fn edit_slides(&mut self, site: usize, now: u64, goes_on: bool) {
        let mut list = slides();
        let count = |r: &Replica, p: &Place| r.state().places.get(p).map_or(0, |s| s.len());
        let n = count(self.replica(site), &list);
        if n > 0 && self.rng.one_in(2) {
            // An object of a slide.
            let r = &mut self.sites[site].session.replica;
            let slide = r.edit(now, goes_on, |e| Ok(e.item_at(&slides(), 0))).expect("reads").expect("a slide");
            list = Place::new(Owner::Item(slide), Kind::List, "objects");
        }
        let n = count(self.replica(site), &list);
        match self.rng.below(10) {
            0..=2 => {
                let at = self.rng.below(n + 1);
                let word = self.word(site);
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| {
                    let id = e.items(&list, at, 1)?;
                    e.set(Owner::Item(id), "title", Value::text(&word))
                })
                .expect("an item");
            }
            3 if n > 0 => {
                let at = self.rng.below(n);
                let r = &mut self.sites[site].session.replica;
                let id = r.edit(now, goes_on, |e| Ok(e.item_at(&list, at))).expect("reads").expect("an item");
                let node = crate::model::read(self.replica(site).state(), Owner::Item(id));
                self.forget_node(&node);
                self.forget_beside(site, |r, owner| r.state().ancestors(owner).contains(&id));
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| e.delete(&list, at, 1)).expect("an item goes");
            }
            4..=5 if n > 1 => {
                let (at, to) = (self.rng.below(n), self.rng.below(n));
                let r = &mut self.sites[site].session.replica;
                r.edit(now, goes_on, |e| {
                    let id = e.item_at(&list, at).expect("an item");
                    e.move_item(&list, id, to)?;
                    assert_eq!(e.index_of_item(&list, id), Some(to), "a moved item is where it was put");
                    Ok(())
                })
                .expect("a move");
            }
            _ if n > 0 => {
                let at = self.rng.below(n);
                let r = &mut self.sites[site].session.replica;
                let id = r.edit(now, goes_on, |e| Ok(e.item_at(&list, at))).expect("reads").expect("an item");
                if self.rng.one_in(2) {
                    self.forget_field(site, Owner::Item(id), "title");
                    let word = self.word(site);
                    let r = &mut self.sites[site].session.replica;
                    r.edit(now, goes_on, |e| e.set(Owner::Item(id), "title", Value::text(&word))).expect("a title");
                } else {
                    let place = Place::new(Owner::Item(id), Kind::Text, "text");
                    let word = self.word(site);
                    let len = count(self.replica(site), &place);
                    let at = self.rng.below(len + 1);
                    let r = &mut self.sites[site].session.replica;
                    r.edit(now, goes_on, |e| e.text(&place, at, &word, &Attrs::default())).expect("an object's text");
                }
            }
            _ => {}
        }
    }

    fn edit_comments(&mut self, site: usize, now: u64) {
        let word = self.word(site);
        let threads = self.replica(site).threads();
        let len = self.replica(site).state().places.get(&body()).map_or(0, |s| s.len());
        let r = &mut self.sites[site].session.replica;
        if threads.is_empty() || self.rng.one_in(3) {
            if len == 0 {
                self.forget(&word);
                return;
            }
            let from = self.rng.below(len);
            let to = from + 1 + self.rng.below((len - from).min(8));
            let on = On::Text { place: body(), from, to: to.min(len) };
            r.edit(now, false, |e| e.comment(&on, &word)).expect("a comment");
        } else {
            let thread = &threads[self.rng.below(threads.len() as u64) as usize];
            let (id, done) = (thread.id, thread.done);
            r.edit(now, false, |e| {
                e.reply(id, &word)?;
                e.resolve(id, !done)
            })
            .expect("an answer");
        }
    }

    /// The app hands over a whole new version, as after a paste or a change it has no step for.
    fn edit_whole(&mut self, site: usize, now: u64) {
        let node = self.replica(site).read();
        let mut blocks: Vec<Block> = node.texts.get("body").cloned().unwrap_or_default();
        for b in &mut blocks {
            b.id = None;
            // An app names the fields it knows, also where there is none.
            b.node.fields.entry(Arc::from("kind")).or_default();
        }
        let word = self.word(site);
        if blocks.is_empty() {
            blocks.push(Block::plain(&word));
        } else {
            let at = self.rng.below(blocks.len() as u64) as usize;
            match self.rng.below(4) {
                0 => blocks.insert(at, Block::plain(&word).with("kind", Value::text("h"))),
                1 => {
                    self.forget(&word);
                    let block = blocks.remove(at);
                    let text = block.text();
                    self.forget(&text);
                    self.forget_node(&block.node);
                    let state = self.replica(site).state();
                    let ids: Vec<_> = node.texts["body"].get(at).and_then(|b| b.id).into_iter().collect();
                    let _ = state;
                    self.forget_beside(site, |r, owner| r.state().ancestors(owner).iter().any(|i| ids.contains(i)));
                }
                _ => match blocks[at].pieces.last_mut() {
                    Some(p) => p.text.push_str(&word),
                    None => blocks[at] = Block { node: blocks[at].node.clone(), ..Block::plain(&word) },
                },
            }
        }
        let target = Node::default().with_text("body", blocks);
        let was = brief(&Node::default().with_text("body", node.texts.get("body").cloned().unwrap_or_default()));
        let r = &mut self.sites[site].session.replica;
        let from = r.steps_from(0).iter().map(|c| c.end()).max().unwrap_or(0);
        r.edit(now, false, |e| e.become_node(Owner::Root, &target)).expect("a whole version");
        let now = self.replica(site).read();
        let shown = Node::default().with_text("body", now.texts.get("body").cloned().unwrap_or_default());
        assert!(
            shown.same(&target),
            "the document is the version it was given\nwas {was}\n{}\n{}\n{:?}",
            brief(&shown),
            brief(&target),
            self.replica(site).steps_from(from)
        );
    }

    /// Everybody is connected, nothing fails, and time goes on until nothing moves any more.
    pub(crate) fn settle(&mut self) {
        {
            let mut s = self.shared.borrow_mut();
            (s.noise, s.faults) = (0, 0);
            s.island.iter_mut().for_each(|i| *i = 0);
            s.log_up.iter_mut().for_each(|u| *u = true);
        }
        for s in &mut self.sites {
            s.files.fail = false;
        }
        for site in (1..self.sites.len()).filter(|s| !self.roles_stay && !self.may_edit(*s)).collect::<Vec<_>>() {
            self.change_role(site, Role::Edit);
        }
        for round in 0..400 {
            self.shared.borrow_mut().now += 5_000;
            for ix in 0..self.sites.len() {
                let before = brief(&self.replica(ix).read());
                let state = |w: &World| {
                    let r = w.replica(ix);
                    format!("{:?} line {} pending {:?} live {:?}", r.me(), r.line(), r.steps_from(0), r.oldest_live())
                };
                let was = if self.loud { state(self) } else { String::new() };
                tick(&mut self.sites[ix]);
                if self.loud {
                    self.trace = vec![format!("round {round}\nwas {was}\nnow {}\n{before}", state(self))];
                    self.own_there(ix);
                }
            }
            let lines = self.shared.borrow().log.len() as u64;
            let quiet = self.sites.iter().all(|s| {
                let r = &s.session.replica;
                r.is_saved() && r.line() == lines && r.oldest_live().is_none()
            });
            if quiet && round > 2 {
                return;
            }
        }
        let who: Vec<_> = self
            .sites
            .iter()
            .map(|s| (s.session.replica.line(), s.session.replica.is_saved(), s.session.replica.oldest_live(), s.session.replica.stopped()))
            .collect();
        panic!("the world does not come to rest: {who:?} of {} lines", self.shared.borrow().log.len());
    }

    /// All copies are equal, a new reader has the same, and nothing that was typed is lost.
    pub(crate) fn check(&mut self) {
        let first = self.replica(0);
        let bytes = first.settled().encode();
        for (ix, s) in self.sites.iter().enumerate() {
            let r = &s.session.replica;
            let of = |a: &Replica| a.settled().clone();
            assert!(
                r.settled().encode() == bytes,
                "site {ix} has another document than site 0: {}",
                difference(&of(r), &of(first))
            );
            assert!(
                r.state().encode() == bytes,
                "the screen of site {ix} is not what the log says: {}",
                difference(r.state(), &of(first))
            );
        }
        let members = self.shared.borrow().members.clone();
        let mut fresh = Replica::new(person(0), 77);
        for entry in &self.shared.borrow().log {
            fresh.fold(entry, &members).expect("a line");
        }
        assert!(fresh.settled().encode() == bytes, "who reads the log from the start has another document");
        let again = crate::state::State::decode(&bytes).expect("the snapshot reads");
        assert!(again.encode() == bytes, "a snapshot is not the state it was made of");
        assert!(
            crate::model::read(&again, Owner::Root) == first.read(),
            "a snapshot shows something else: {}",
            difference(&again, first.settled())
        );
        for seq in first.settled().places.values() {
            assert!(seq.in_order(), "a sequence is out of order");
        }
        self.nothing_lost();
        // Somebody who never had the document opens it, from a snapshot if there is one.
        let mut wire = Wire { rng: Rng(99), ..self.sites[1].wire.clone() };
        let mut files = Files::default();
        let mut session = open(&mut wire, &mut files);
        session.pace = self.pace;
        let mut late = Site { wire, files, session, unsaved: Vec::new() };
        for _ in 0..3 {
            tick(&mut late);
        }
        let theirs = late.session.replica.settled();
        assert!(
            theirs.encode() == bytes,
            "who comes late has another document: {}",
            difference(theirs, &crate::state::State::decode(&bytes).expect("reads"))
        );
        self.counts[0] += late.session.replica.counts[0];
        for s in &self.sites {
            self.counts[0] += s.session.replica.counts[0];
            self.counts[1] += s.session.replica.counts[1];
        }
        self.counts[2] += self.replica(0).settled().horizon;
    }

    /// What this copy shows, in the document or beside it.
    pub(crate) fn there(&self, site: usize) -> BTreeSet<char> {
        let r = self.replica(site);
        let mut there: BTreeSet<char> = r.read().all_text().chars().collect();
        for c in r.conflicts() {
            for v in std::iter::once(&c.shown).chain(c.others.iter().map(|o| &o.1)) {
                there.extend(v.as_text().unwrap_or_default().chars());
            }
        }
        r.kept().iter().for_each(|k| there.extend(k.text.chars()));
        r.threads().iter().flat_map(|t| &t.notes).for_each(|n| there.extend(n.text.chars()));
        there
    }

    /// The person's own words, right after an edit or a tick.
    pub(crate) fn own_there(&self, site: usize) {
        let there = self.there(site);
        let own = self.typed_by.iter().filter(|(s, t)| *s == site && !self.gone.contains(t));
        let lost: Vec<&String> = own.map(|(_, t)| t).filter(|t| !t.chars().all(|c| there.contains(&c))).collect();
        let last = self.shared.borrow().log.last().map(|e| (e.number, e.by, crate::op::Line::decode(&e.body)));
        assert!(
            lost.is_empty(),
            "site {site} does not see its own {lost:?}: {}\n{}\nLAST {last:?}",
            self.trace.join("; "),
            lost.iter().take(1).map(|t| self.explain(t)).collect::<String>()
        );
    }

    pub(crate) fn nothing_lost(&self) {
        let there = self.there(0);
        let lost: Vec<&String> =
            self.typed.iter().filter(|t| !self.gone.contains(*t) && !t.chars().all(|c| there.contains(&c))).collect();
        assert!(
            lost.is_empty(),
            "typed and nowhere: {lost:?} of {}\n{}",
            self.typed.len(),
            lost.iter().take(3).map(|t| self.explain(t)).collect::<Vec<_>>().join("\n")
        );
    }

    /// Where a character went: what happened when it was typed, and what is left of it.
    fn explain(&self, text: &str) -> String {
        let state = self.replica(0).settled();
        let mut out = vec![format!("{text}:")];
        out.extend(self.trace.iter().filter(|t| t.contains(text)).cloned());
        let shared = self.shared.borrow();
        let mut fresh = crate::state::State::new();
        for entry in &shared.log {
            let folded = fresh.fold(entry, &shared.members);
            if format!("{:?}", crate::op::Line::decode(&entry.body)).contains(text) {
                out.push(format!("line {}: {:?}", entry.number, crate::op::Line::decode(&entry.body)));
                out.push(format!("refused: {:?}", folded.map(|f| (f.refused, f.why))));
            }
        }
        for (place, seq) in &state.places {
            for s in seq.iter() {
                if matches!(&s.stuff, crate::seq::Stuff::Text(t) if t.contains(text)) {
                    let dels: Vec<_> = s.dels.iter().map(|d| (*d, state.is_undone(*d))).collect();
                    let around: Vec<_> = state
                        .ancestors(place.owner)
                        .into_iter()
                        .map(|i| {
                            let seq = state.home_of(i).and_then(|p| state.places.get(p));
                            let s = seq.and_then(|q| q.find(i).map(|(ix, _)| q.span(ix)));
                            let dels: Vec<_> = s.iter().flat_map(|s| &s.dels).map(|d| (*d, state.is_undone(*d), state.rec_of(*d))).collect();
                            (i, state.shows(i), state.is_undone(i), s.map(|s| s.dead), dels)
                        })
                        .collect();
                    out.push(format!("typed in {:?}", state.rec_of(s.id)));
                    out.push(format!(
                        "in {place:?}: {:?} shown {} undone {} dels {dels:?} in {around:?}",
                        s.id,
                        s.shown,
                        state.is_undone(s.id)
                    ));
                }
            }
        }
        for ((owner, name), writes) in &state.regs {
            for w in writes.iter().filter(|w| w.value.as_text().is_some_and(|t| t.contains(text)) || format!("{:?}", w.value).contains(text)) {
                let around: Vec<_> = state.ancestors(*owner).into_iter().map(|i| (i, state.shows(i))).collect();
                let field = state.field(*owner, name);
                out.push(format!("field {name} of {owner:?}: {w:?} undone {} in {around:?} shows {field:?}", state.is_undone(w.id)));
                for x in writes {
                    let (from, rec) = state.rec_of(x.id).map_or((None, None), |(f, r)| (Some(f), Some(r)));
                    out.push(format!("   write {x:?} undone {} of the change {from:?} {rec:?}", state.is_undone(x.id)));
                }
            }
        }
        out.join("\n   ")
    }
}
