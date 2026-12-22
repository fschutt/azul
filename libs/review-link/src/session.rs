//! Several AzReviews on one local network in one session. A pure state machine over a [`Link`] and a [`Discovery`]: no window, no app state.
//! The app polls it with a clock, tells it what its screens show, and gets [`SessionEvent`]s back.
//!
//! WHO IS THERE. Every computer announces the project it reviews (a hash, never a path). The ones with the same project are
//! [`Session::nearby`]; nothing is sent to them and nothing comes from them until somebody presses Join.
//!
//! JOINING NEEDS A YES ON BOTH SIDES. Both screens show the same six digits (`session_join.rs`), and each person says what the other
//! computer is to him: his own, or another person's. Until both have said yes nothing but the greeting is sent. An own computer that was
//! joined once joins by itself from then on (its key is known); a person is asked about each time, and the answer holds until one of the two
//! leaves or the program ends. One question at a time, a no holds for five minutes, and after three of them nobody new may ask for as long.
//!
//! WHAT IS SHARED: which file and page each screen shows, and who drives it. Nothing else.
//!
//! WHO DRIVES A SCREEN is `claims.rs`: a page is shown on a screen here only for the computer that holds it. An own computer gets a screen at
//! once, a person after a yes, and the one in front of it takes it back whenever he likes. FOLLOWING needs nobody's leave: this side goes where
//! the other one goes, by what that one shares anyway. A move of one's own ends it.
//!
//! Every frame is held to its caps by the wire; what a stranger may send is counted (`limits.rs`), and a frame that says it may do what it may
//! not is dropped with a [`SessionEvent::Diagnostic`].

use std::collections::{BTreeMap, BTreeSet};

use crate::access::{PeerKind, ScreenId, TrustGroup, TrustRecord};
use crate::advert::clean;
use crate::claims::{Claim, Claims};
use crate::discovery::{Discovery, Nearby};
use crate::frame::Role;
use crate::limits::{
    CONFIRM_TIMEOUT_MS, DECLINED_MS, HELLO_TIMEOUT_MS, JOIN_DIAL_MS, MAX_DECLINED, MAX_KNOWN, MAX_MEMBERS, MAX_SCREENS, MAX_SESSION_LINKS, MAX_STRANGERS,
    MAX_STRANGER_FRAMES, ORDERS_PER_SECOND, PEER_TIMEOUT_MS, PING_INTERVAL_MS, PLACE_MAX_HZ, REJOIN_FIRST_MS, REJOIN_MAX_MS, SESSION_MIN_PROTOCOL,
    SESSION_PROTOCOL, STRANGER_IDLE_MS,
};
use crate::link::{Delivery, Link, LinkEvent, Millis, PeerHandle};
use crate::pace::Pacer;
use crate::pairing::Entropy;
use crate::session_frame::{Greeting, Hold, Refused, ScreenCard, Talk};
use crate::session_join::{code_of, keeps_promise, new_number, promise_of, Number};
use crate::session_wire::{decode, encode};
use crate::wire::DecodeError;

/// How many frames that are none (or that may not come yet) are forgiven before a connection ends.
const GARBAGE_FORGIVEN: u32 = 3;
/// How often the list of the neighbours is read even when nothing was heard of a change.
const LOOK_EVERY_MS: Millis = 2_000;
/// How long after a page was shown for somebody a change of the page is still that one's: the strip settles where it can stand.
const SETTLE_MS: Millis = 1_000;

/// Who this computer is to the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub computer: String,
    pub user: String,
    pub app_version: String,
    /// The project hash (`advert::project_hash`).
    pub project: String,
}

/// Another computer, by its key and by what it calls itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub id: String,
    pub computer: String,
    pub user: String,
}

/// A computer on the network that reviews the same project and is not in the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    pub who: Who,
    /// What it was when it was joined before.
    pub known: Option<TrustGroup>,
}

/// What the person at this computer is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Is the code the same there, and whose computer is it? ([`Session::answer`])
    Join { who: Who, code: u32, known: bool, we_asked: bool },
    /// This side said yes; the other one is looking at the same code. (There is only "Cancel".)
    Waiting { who: Who, code: Option<u32> },
    /// May this person drive the screen? ([`Session::answer_claim`])
    Claim { who: Who, screen: ScreenId },
}

/// What the person says to a joining.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It is a computer of mine: from now on it joins by itself and may drive the screens here.
    Mine,
    /// It is another person's.
    Person,
    No,
}

/// A computer of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub who: Who,
    /// This side counts it among the own ones.
    pub mine: bool,
    /// It counts this computer among its own: its screens are driven without a question.
    pub lets_us: bool,
    pub screens: Vec<ScreenCard>,
}

/// Which screen of another computer this one drives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lead {
    None,
    Asked { id: String, screen: ScreenId },
    Held { id: String, screen: ScreenId },
}

/// Why a computer is not in the session any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// It left, or this side did.
    Left,
    /// The connection ended; it comes back by itself when it is there again.
    Lost,
}

/// What a screen of this computer shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Here {
    pub id: ScreenId,
    pub role: Role,
    pub file: String,
    pub page: u32,
    pub pages: u32,
}

/// What the session tells the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Something that is shown is another: the neighbours, a question, a member's screens, who drives what.
    Changed,
    Joined(Who),
    Gone(Who, Gone),
    /// A joining came to nothing.
    NotJoined(Who, Refused),
    /// [`Session::known`] is to be kept.
    Keep,
    /// Show this page on the screen.
    Show { screen: ScreenId, file: String, page: u32 },
    /// The screen this side drove (or asked for) is not this side's: it was refused, taken back, or lost.
    LeadEnded(Who),
    /// For the log.
    Diagnostic(String),
}

/// How far the numbers of a joining have got.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbers {
    None,
    /// This side asked: its number, that it has promised.
    Promised(Number),
    /// The other one asked: its promise, and this side's number.
    Given { promise: [u8; 32], number: Number },
    Code(u32),
}

struct Peer {
    handle: PeerHandle,
    id: String,
    greeting: Option<Greeting>,
    greeted: bool,
    since: Millis,
    last_rx: Millis,
    next_ping_at: Millis,
    frames: u32,
    garbage: u32,
    numbers: Numbers,
    we_asked: bool,
    /// This side's yes, and what the other computer is to it.
    mine: Option<TrustGroup>,
    /// The other side's yes, and whether it counts this computer among its own.
    theirs: Option<bool>,
    /// When the question about it was opened.
    asked_at: Option<Millis>,
    joined: bool,
    screens: Vec<ScreenCard>,
    place: Pacer<Vec<ScreenCard>>,
    sent: Option<Vec<ScreenCard>>,
    order: Pacer<(ScreenId, String, u32)>,
    orders: Vec<Millis>,
}

impl Peer {
    fn who(&self) -> Who {
        let (computer, user) = self.greeting.as_ref().map_or((String::new(), String::new()), |g| (g.computer.clone(), g.user.clone()));
        Who { id: self.id.clone(), computer, user }
    }
}

/// Where the last page that was shown for somebody is.
struct Shown {
    file: String,
    page: u32,
    at: Millis,
}

/// The session of this computer.
pub struct Session<L: Link> {
    link: L,
    discovery: Box<dyn Discovery>,
    entropy: Box<dyn Entropy>,
    me: Me,
    id: String,
    known: Vec<TrustRecord>,
    peers: Vec<Peer>,
    nearby: Vec<Nearby>,
    looked_at: Option<Millis>,
    /// The clock at the last poll (what a call that carries no time uses).
    now: Millis,
    /// The computers somebody pressed Join for, and when.
    wanted: BTreeMap<String, Millis>,
    /// "Not now": not offered again in this run.
    not_now: BTreeSet<String>,
    /// The ones this side left or turned down: they come back when this side says so.
    left: BTreeSet<String>,
    /// The ones that left or that turned this side down: they are not dialed, and are welcome when they come (an own computer whose program
    /// ended says the same as one whose person pressed Leave).
    went: BTreeSet<String>,
    /// The yes to a person, for this run.
    consent: BTreeMap<String, TrustGroup>,
    declined: Vec<(String, Millis)>,
    /// When a computer that should be here is dialed again, and the wait after that.
    redial: BTreeMap<String, (Millis, u64)>,
    claims: Claims,
    here: Vec<Here>,
    lead: Lead,
    following: Option<(String, ScreenId)>,
    shown: Option<Shown>,
    events: Vec<SessionEvent>,
}

impl<L: Link> Session<L> {
    /// A session with nobody in it.
    pub fn new(link: L, discovery: Box<dyn Discovery>, me: Me, entropy: Box<dyn Entropy>) -> Self {
        let id = link.local_id();
        Session {
            link,
            discovery,
            entropy,
            me: Me { computer: clean(&me.computer), user: clean(&me.user), ..me },
            id,
            known: Vec::new(),
            peers: Vec::new(),
            nearby: Vec::new(),
            looked_at: None,
            now: 0,
            wanted: BTreeMap::new(),
            not_now: BTreeSet::new(),
            left: BTreeSet::new(),
            went: BTreeSet::new(),
            consent: BTreeMap::new(),
            declined: Vec::new(),
            redial: BTreeMap::new(),
            claims: Claims::default(),
            here: Vec::new(),
            lead: Lead::None,
            following: None,
            shown: None,
            events: Vec::new(),
        }
    }

    // ---- what a screen shows

    /// The computers that were joined before, as the app kept them.
    pub fn load_known(&mut self, records: Vec<TrustRecord>) {
        self.known = records.into_iter().take(MAX_KNOWN).collect();
    }

    /// The computers and people that were joined, for the app to keep and to show.
    #[must_use]
    pub fn known(&self) -> &[TrustRecord] {
        &self.known
    }

    /// Who reviews the same project and could be joined.
    #[must_use]
    pub fn neighbours(&self) -> Vec<Neighbour> {
        self.nearby
            .iter()
            .filter(|n| !self.not_now.contains(&n.endpoint_id) && !self.wanted.contains_key(&n.endpoint_id))
            .filter(|n| !self.peers.iter().any(|p| p.id == n.endpoint_id && (p.joined || p.asked_at.is_some() || p.mine.is_some())))
            .map(|n| Neighbour { who: self.who_nearby(n), known: self.group_of(&n.endpoint_id) })
            .collect()
    }

    /// What waits for this person's word, the oldest first.
    #[must_use]
    pub fn questions(&self) -> Vec<Question> {
        let mut out: Vec<Question> = Vec::new();
        for p in self.peers.iter().filter(|p| !p.joined && p.asked_at.is_some()) {
            out.push(match (p.mine, p.numbers) {
                (None, Numbers::Code(code)) => Question::Join { who: p.who(), code, known: self.group_of(&p.id).is_some(), we_asked: p.we_asked },
                (_, Numbers::Code(code)) => Question::Waiting { who: p.who(), code: Some(code) },
                _ => continue,
            });
        }
        for id in self.wanted.keys().filter(|id| !self.peers.iter().any(|p| p.id == **id && matches!(p.numbers, Numbers::Code(_)))) {
            let who = self.nearby.iter().find(|n| n.endpoint_id == *id).map_or_else(|| Who { id: id.clone(), computer: String::new(), user: String::new() }, |n| self.who_nearby(n));
            out.push(Question::Waiting { who, code: None });
        }
        if let Some((screen, peer)) = self.claims.question() {
            if let Some(p) = self.peers.iter().find(|p| p.id == peer) {
                out.push(Question::Claim { who: p.who(), screen });
            }
        }
        out
    }

    /// The computers in the session.
    #[must_use]
    pub fn members(&self) -> Vec<Member> {
        self.peers
            .iter()
            .filter(|p| p.joined)
            .map(|p| Member { who: p.who(), mine: p.mine == Some(TrustGroup::MyDevices), lets_us: p.theirs == Some(true), screens: p.screens.clone() })
            .collect()
    }

    /// Which screen elsewhere this side drives.
    #[must_use]
    pub fn lead(&self) -> &Lead {
        &self.lead
    }

    /// Whom this side follows.
    #[must_use]
    pub fn following(&self) -> Option<(&str, ScreenId)> {
        self.following.as_ref().map(|(id, screen)| (id.as_str(), *screen))
    }

    /// Who drives `screen` of this computer (`None`: the person in front of it).
    #[must_use]
    pub fn driver_of(&self, screen: ScreenId) -> Option<Who> {
        let holder = self.claims.holder(screen)?;
        self.peers.iter().find(|p| p.id == holder).map(Peer::who)
    }

    fn who_nearby(&self, n: &Nearby) -> Who {
        let (computer, user) = n.advert.as_ref().map_or((String::new(), String::new()), |a| (a.name.clone(), a.user.clone()));
        Who { id: n.endpoint_id.clone(), computer, user }
    }

    fn group_of(&self, id: &str) -> Option<TrustGroup> {
        self.known.iter().find(|r| r.peer == id).map(|r| r.group)
    }

    // ---- what the person does

    /// "Join": the computer `id` is dialed (or asked, when a connection to it is there).
    pub fn join(&mut self, now: Millis, id: &str) {
        self.left.remove(id);
        self.went.remove(id);
        self.not_now.remove(id);
        if self.peers.iter().any(|p| p.id == id && p.joined) {
            return;
        }
        self.wanted.insert(id.to_string(), now);
        match self.peers.iter().position(|p| p.id == id && p.greeting.is_some()) {
            Some(index) => self.ask(now, index),
            None => {
                if let Err(why) = self.link.connect(now, id) {
                    self.wanted.remove(id);
                    self.events.push(SessionEvent::Diagnostic(format!("a computer could not be dialed: {why}")));
                    let who = self.nearby.iter().find(|n| n.endpoint_id == id).map(|n| self.who_nearby(n));
                    self.events.extend(who.map(|who| SessionEvent::NotJoined(who, Refused::NoAnswer)));
                }
            }
        }
        self.events.push(SessionEvent::Changed);
    }

    /// "Not now": `id` is not offered again in this run.
    pub fn not_now(&mut self, id: &str) {
        self.not_now.insert(id.to_string());
        self.events.push(SessionEvent::Changed);
    }

    /// The person's word about the computer `id` (the question [`Question::Join`]; `No` also ends one that is waited for).
    pub fn answer(&mut self, now: Millis, id: &str, answer: Answer) {
        self.events.push(SessionEvent::Changed);
        let open = self.peers.iter().position(|p| p.id == id && !p.joined && p.asked_at.is_some());
        let group = match answer {
            Answer::Mine => TrustGroup::MyDevices,
            Answer::Person => TrustGroup::Collaborator,
            Answer::No => {
                self.wanted.remove(id);
                if let Some(index) = open {
                    if !self.peers[index].we_asked {
                        self.declined.push((id.to_string(), now));
                    }
                    self.left.insert(id.to_string());
                    let handle = self.peers[index].handle;
                    self.send(now, handle, &Talk::No(Refused::Declined));
                    self.drop_peer(now, handle, Gone::Left);
                }
                return;
            }
        };
        // (a yes is one to the code that is shown: none is taken before there is one)
        if let Some(index) = open.filter(|i| matches!(self.peers[*i].numbers, Numbers::Code(_)) && self.peers[*i].mine.is_none()) {
            self.say_yes(now, index, group);
        }
    }

    /// This computer leaves the session: every other one is told, nothing is held, driven or followed any more, and nobody comes back by itself.
    pub fn leave(&mut self, now: Millis) {
        for id in self.peers.iter().map(|p| p.id.clone()).collect::<Vec<_>>() {
            self.part(now, &id);
        }
        self.wanted.clear();
        self.consent.clear();
        self.events.push(SessionEvent::Changed);
    }

    /// The computer `id` is not in the session any more.
    pub fn part(&mut self, now: Millis, id: &str) {
        self.left.insert(id.to_string());
        self.consent.remove(id);
        self.wanted.remove(id);
        for handle in self.peers.iter().filter(|p| p.id == id).map(|p| p.handle).collect::<Vec<_>>() {
            self.send(now, handle, &Talk::Leave);
            self.drop_peer(now, handle, Gone::Left);
        }
    }

    /// The computer `id` is not known any more: it leaves, and is a stranger next time.
    pub fn forget(&mut self, now: Millis, id: &str) {
        self.part(now, id);
        let before = self.known.len();
        self.known.retain(|r| r.peer != id);
        if self.known.len() != before {
            self.events.push(SessionEvent::Keep);
        }
        self.events.push(SessionEvent::Changed);
    }

    /// Goes where `screen` of `id` goes from now on (`None`: nowhere but where the person goes).
    pub fn follow(&mut self, whom: Option<(&str, ScreenId)>) {
        self.following = whom.map(|(id, screen)| (id.to_string(), screen)).filter(|(id, _)| self.peers.iter().any(|p| p.id == *id && p.joined));
        if let Some((id, screen)) = self.following.clone() {
            // one direction at a time: a screen that is driven from here is not followed
            if matches!(&self.lead, Lead::Asked { id: led, .. } | Lead::Held { id: led, .. } if *led == id) {
                self.release(self.now);
            }
            self.go_after(&id, screen);
        }
        self.offer_places();
        self.events.push(SessionEvent::Changed);
    }

    /// "Drive this screen": at once where the other computer counts this one among its own, after a yes elsewhere.
    pub fn claim(&mut self, now: Millis, id: &str, screen: ScreenId) {
        if self.lead != Lead::None {
            self.release(now);
        }
        if self.following.as_ref().is_some_and(|(f, _)| f == id) {
            self.following = None;
        }
        // what it drives here goes back first: two computers that drive each other chase each other
        for freed in self.claims.gone(id) {
            self.send_to(now, id, &Talk::TakenBack { screen: freed });
        }
        if self.send_to(now, id, &Talk::Claim { screen }) {
            self.lead = Lead::Asked { id: id.to_string(), screen };
        }
        self.offer_places();
        self.events.push(SessionEvent::Changed);
    }

    /// The page this side is at is shown on `screen` of `id` once, and the screen is its own again. Only where the other computer counts this one
    /// among its own, and nobody else drives the screen. Whether it was sent.
    pub fn show_there(&mut self, now: Millis, id: &str, screen: ScreenId) -> bool {
        if self.lead == (Lead::Held { id: id.to_string(), screen }) {
            self.order_place();
            return true;
        }
        let free = self.peers.iter().any(|p| p.id == id && p.joined && p.theirs == Some(true) && p.screens.iter().any(|c| c.id == screen && c.hold != Hold::Another));
        let Some(here) = self.here.first().filter(|h| free && !h.file.is_empty()).cloned() else {
            return false;
        };
        self.send_to(now, id, &Talk::Claim { screen })
            && self.send_to(now, id, &Talk::Show { screen, file: here.file, page: here.page })
            && self.send_to(now, id, &Talk::Release { screen })
    }

    /// The screen that is driven from here is let go of.
    pub fn release(&mut self, now: Millis) {
        if let Lead::Asked { id, screen } | Lead::Held { id, screen } = std::mem::replace(&mut self.lead, Lead::None) {
            self.send_to(now, &id, &Talk::Release { screen });
            self.events.push(SessionEvent::Changed);
        }
    }

    /// The word of the person at this computer about [`Question::Claim`].
    pub fn answer_claim(&mut self, now: Millis, yes: bool) {
        if let Some((screen, peer)) = self.claims.answer(yes) {
            self.send_to(now, &peer, &Talk::Claimed { screen, granted: yes });
            self.offer_places();
            self.events.push(SessionEvent::Changed);
        }
    }

    /// "Take it back": the person in front of `screen` drives it again.
    pub fn take_back(&mut self, now: Millis, screen: ScreenId) {
        if let Some(peer) = self.claims.take_back(screen) {
            self.send_to(now, &peer, &Talk::TakenBack { screen });
            self.offer_places();
            self.events.push(SessionEvent::Changed);
        }
    }

    /// What the screens of this computer show now, the one the person works at first. A move of his own ends the following, and goes to the
    /// screen that is driven from here.
    pub fn set_here(&mut self, now: Millis, here: Vec<Here>) {
        self.now = now;
        if self.here == here {
            return;
        }
        let place = |here: &[Here]| here.first().map(|h| (h.file.clone(), h.page));
        let (before, after) = (place(&self.here), place(&here));
        self.here = here;
        self.here.truncate(MAX_SCREENS);
        let ids: Vec<ScreenId> = self.here.iter().map(|h| h.id).collect();
        self.claims.keep_only(&ids);
        if let (Some((file, page)), true) = (after.clone(), before != after) {
            let for_somebody = self.shown.as_ref().is_some_and(|s| s.file == file && (s.page == page || now.saturating_sub(s.at) <= SETTLE_MS));
            if !for_somebody {
                self.shown = None;
                if self.following.take().is_some() {
                    self.events.push(SessionEvent::Changed);
                }
                self.order_place();
            }
        }
        self.offer_places();
    }

    /// Lets the session work: what came is taken, what is due is sent, what waited too long ends. What happened.
    pub fn poll(&mut self, now: Millis) -> Vec<SessionEvent> {
        self.now = now;
        for event in self.link.poll(now) {
            match event {
                LinkEvent::Ready { .. } => {}
                LinkEvent::Connected { peer, id } => self.on_connected(now, peer, id),
                LinkEvent::Disconnected { peer, .. } => self.drop_peer(now, peer, Gone::Lost),
                LinkEvent::Received { peer, bytes, .. } => self.on_received(now, peer, &bytes),
                LinkEvent::Failed { text } => self.events.push(SessionEvent::Diagnostic(format!("the network said: {text}"))),
            }
        }
        self.look_round(now);
        self.tick(now);
        std::mem::take(&mut self.events)
    }

    /// Ends the session and its endpoint: the others are told.
    pub fn close(&mut self, now: Millis) {
        self.leave(now);
        self.link.close();
    }
}

// ---- the inside

impl<L: Link> Session<L> {
    fn send(&mut self, now: Millis, handle: PeerHandle, talk: &Talk) -> bool {
        match encode(talk) {
            Ok(bytes) => self.link.send(now, handle, &bytes, Delivery::Reliable),
            Err(why) => {
                self.events.push(SessionEvent::Diagnostic(format!("a {} could not be sent: {why}", talk.name())));
                false
            }
        }
    }

    /// To a member (`false`: it is none).
    fn send_to(&mut self, now: Millis, id: &str, talk: &Talk) -> bool {
        match self.peers.iter().find(|p| p.id == id && p.joined).map(|p| p.handle) {
            Some(handle) => self.send(now, handle, talk),
            None => false,
        }
    }

    fn greet(&mut self, now: Millis, index: usize) {
        self.peers[index].greeted = true;
        let greeting = Greeting {
            protocol: SESSION_PROTOCOL,
            min_protocol: SESSION_MIN_PROTOCOL,
            app_version: self.me.app_version.clone(),
            computer: self.me.computer.clone(),
            user: self.me.user.clone(),
            project: self.me.project.clone(),
        };
        let handle = self.peers[index].handle;
        self.send(now, handle, &Talk::Greeting(greeting));
    }

    fn on_connected(&mut self, now: Millis, handle: PeerHandle, id: String) {
        let expected = self.group_of(&id).is_some() || self.wanted.contains_key(&id) || self.consent.contains_key(&id);
        let strangers = self.peers.iter().filter(|p| !p.joined).count();
        if self.peers.len() >= MAX_SESSION_LINKS || (!expected && strangers >= MAX_STRANGERS) {
            self.link.disconnect(handle);
            self.events.push(SessionEvent::Diagnostic("a connection was closed: there are as many as there may be".to_string()));
            return;
        }
        let old = self.peers.iter().find(|p| p.id == id).map(|p| (p.handle, now.saturating_sub(p.last_rx) > PING_INTERVAL_MS + 500));
        if let Some((old, silent)) = old {
            // Both may have dialed at once. The computer with the smaller key keeps the connection it saw first (or the new one, when the old one has
            // gone silent); the other one says nothing on a second until it is spoken to there, or the first ends.
            if self.id < id {
                if silent {
                    self.drop_peer(now, old, Gone::Lost);
                } else {
                    self.link.disconnect(handle);
                    return;
                }
            }
        }
        let second = self.peers.iter().any(|p| p.id == id);
        self.peers.push(Peer {
            handle,
            id,
            greeting: None,
            greeted: false,
            since: now,
            last_rx: now,
            next_ping_at: now + PING_INTERVAL_MS,
            frames: 0,
            garbage: 0,
            numbers: Numbers::None,
            we_asked: false,
            mine: None,
            theirs: None,
            asked_at: None,
            joined: false,
            screens: Vec::new(),
            place: Pacer::new(PLACE_MAX_HZ),
            sent: None,
            order: Pacer::new(PLACE_MAX_HZ),
            orders: Vec::new(),
        });
        if !second {
            self.greet(now, self.peers.len() - 1);
        }
    }

    /// The connection is over: what the computer held is free, what it was asked is not asked any more.
    fn drop_peer(&mut self, now: Millis, handle: PeerHandle, why: Gone) {
        let Some(index) = self.peers.iter().position(|p| p.handle == handle) else {
            return;
        };
        let peer = self.peers.remove(index);
        self.link.disconnect(handle);
        if let Some(rest) = self.peers.iter().position(|p| p.id == peer.id) {
            // the other connection to the same computer takes over
            if !self.peers[rest].greeted {
                self.greet(now, rest);
            }
        }
        if peer.joined {
            self.claims.gone(&peer.id);
            if matches!(&self.lead, Lead::Asked { id, .. } | Lead::Held { id, .. } if *id == peer.id) {
                self.lead = Lead::None;
                self.events.push(SessionEvent::LeadEnded(peer.who()));
            }
            if self.following.as_ref().is_some_and(|(id, _)| *id == peer.id) {
                self.following = None;
            }
            self.events.push(SessionEvent::Gone(peer.who(), why));
            self.redial.insert(peer.id.clone(), (now + REJOIN_FIRST_MS, REJOIN_FIRST_MS));
            self.offer_places();
        } else if peer.asked_at.is_some() && why == Gone::Lost {
            self.wanted.remove(&peer.id);
            self.events.push(SessionEvent::NotJoined(peer.who(), Refused::NoAnswer));
        }
        self.events.push(SessionEvent::Changed);
    }

    fn garbage(&mut self, now: Millis, index: usize, what: &str) {
        let name = self.peers[index].who().computer;
        self.events.push(SessionEvent::Diagnostic(format!("{} {what}", if name.is_empty() { "a computer" } else { &name })));
        self.peers[index].garbage += 1;
        if self.peers[index].garbage > GARBAGE_FORGIVEN {
            let handle = self.peers[index].handle;
            self.drop_peer(now, handle, Gone::Lost);
        }
    }

    fn on_received(&mut self, now: Millis, handle: PeerHandle, bytes: &[u8]) {
        let Some(index) = self.peers.iter().position(|p| p.handle == handle) else {
            return;
        };
        self.peers[index].last_rx = now;
        if !self.peers[index].joined {
            self.peers[index].frames += 1;
            if self.peers[index].frames > MAX_STRANGER_FRAMES {
                self.events.push(SessionEvent::Diagnostic("a computer that has not joined sent too much: its connection was closed".to_string()));
                self.drop_peer(now, handle, Gone::Lost);
                return;
            }
        }
        let talk = match decode(bytes) {
            Ok(talk) => talk,
            // a newer AzReview says more than this one understands
            Err(DecodeError::UnknownTag(_)) if self.peers[index].joined => return,
            Err(why) => return self.garbage(now, index, &format!("sent what is no frame ({why})")),
        };
        if !self.peers[index].joined && !talk.is_before_joining() {
            return self.garbage(now, index, &format!("sent a {} before it joined", talk.name()));
        }
        if self.peers[index].greeting.is_none() && !matches!(talk, Talk::Greeting(_) | Talk::Ping | Talk::Pong | Talk::No(_) | Talk::Leave) {
            return self.garbage(now, index, &format!("sent a {} before its greeting", talk.name()));
        }
        match talk {
            Talk::Greeting(greeting) => self.on_greeting(now, index, greeting),
            Talk::Ping => {
                self.send(now, handle, &Talk::Pong);
            }
            Talk::Pong => {}
            Talk::Ask { promise } => self.on_ask(now, index, promise),
            Talk::Number { number } => self.on_number(now, index, &number),
            Talk::Reveal { number } => self.on_reveal(now, index, &number),
            Talk::Yes { own } => {
                self.peers[index].theirs = Some(own);
                self.try_join(now, index);
            }
            Talk::No(why) => {
                let (who, was_open) = (self.peers[index].who(), self.peers[index].asked_at.take().is_some() || self.wanted.contains_key(&self.peers[index].id));
                self.wanted.remove(&who.id);
                self.went.insert(who.id.clone());
                self.drop_peer(now, handle, Gone::Left);
                if was_open {
                    self.events.push(SessionEvent::NotJoined(who, why));
                }
            }
            Talk::Leave => {
                let id = self.peers[index].id.clone();
                self.went.insert(id.clone());
                self.consent.remove(&id);
                self.drop_peer(now, handle, Gone::Left);
            }
            Talk::Screens(cards) => {
                self.peers[index].screens = cards;
                self.events.push(SessionEvent::Changed);
                if let Some((id, screen)) = self.following.clone().filter(|(id, _)| *id == self.peers[index].id) {
                    self.go_after(&id, screen);
                }
            }
            Talk::Claim { screen } => self.on_claim(now, index, screen),
            Talk::Claimed { screen, granted } => {
                let id = self.peers[index].id.clone();
                if self.lead == (Lead::Asked { id: id.clone(), screen }) {
                    if granted {
                        self.lead = Lead::Held { id, screen };
                        self.order_place();
                    } else {
                        self.lead = Lead::None;
                        self.events.push(SessionEvent::LeadEnded(self.peers[index].who()));
                    }
                    self.events.push(SessionEvent::Changed);
                }
            }
            Talk::Release { screen } => {
                let id = self.peers[index].id.clone();
                self.claims.release(screen, &id);
                self.offer_places();
                self.events.push(SessionEvent::Changed);
            }
            Talk::TakenBack { screen } => {
                let id = &self.peers[index].id;
                if matches!(&self.lead, Lead::Asked { id: led, screen: s } | Lead::Held { id: led, screen: s } if led == id && *s == screen) {
                    self.lead = Lead::None;
                    self.events.push(SessionEvent::LeadEnded(self.peers[index].who()));
                    self.events.push(SessionEvent::Changed);
                }
            }
            Talk::Show { screen, file, page } => self.on_show(now, index, screen, file, page),
        }
    }

    fn on_greeting(&mut self, now: Millis, index: usize, greeting: Greeting) {
        if self.peers[index].greeting.is_some() {
            return;
        }
        let refusal = if greeting.protocol < SESSION_MIN_PROTOCOL || greeting.min_protocol > SESSION_PROTOCOL {
            Some(Refused::Version)
        } else if greeting.project != self.me.project {
            Some(Refused::OtherProject)
        } else {
            None
        };
        // (its names are text from the network)
        let greeting = Greeting { computer: clean(&greeting.computer), user: clean(&greeting.user), ..greeting };
        self.peers[index].greeting = Some(greeting);
        let handle = self.peers[index].handle;
        if let Some(why) = refusal {
            let who = self.peers[index].who();
            self.send(now, handle, &Talk::No(why));
            let wanted = self.wanted.remove(&who.id).is_some();
            self.left.insert(who.id.clone());
            self.drop_peer(now, handle, Gone::Left);
            if wanted {
                self.events.push(SessionEvent::NotJoined(who, why));
            }
            return;
        }
        if !self.peers[index].greeted {
            self.greet(now, index);
        }
        let id = self.peers[index].id.clone();
        // of two connections to one computer the one it speaks on counts (a computer that has come back has forgotten the other)
        for other in self.peers.iter().filter(|p| p.id == id && p.handle != handle).map(|p| p.handle).collect::<Vec<_>>() {
            self.drop_peer(now, other, Gone::Lost);
        }
        let Some(index) = self.peers.iter().position(|p| p.handle == handle) else {
            return;
        };
        let wanted = self.wanted.contains_key(&id);
        let standing = self.consent.get(&id).copied().or_else(|| self.group_of(&id).filter(|g| *g == TrustGroup::MyDevices && !self.left.contains(&id)));
        if let Some(group) = standing {
            self.say_yes(now, index, group);
        }
        // (asked even where the yes stands: the other one may have forgotten this computer, and has to see the code)
        if wanted && !self.peers[index].joined {
            self.ask(now, index);
        }
    }

    // ---- joining

    /// "May I join?" to a computer that has greeted.
    fn ask(&mut self, now: Millis, index: usize) {
        if self.peers[index].numbers != Numbers::None {
            return;
        }
        let Ok(number) = new_number(self.entropy.as_mut()) else {
            let who = self.peers[index].who();
            self.wanted.remove(&who.id);
            self.events.push(SessionEvent::Diagnostic("no joining: the system gave no random bytes".to_string()));
            self.events.push(SessionEvent::NotJoined(who, Refused::NoAnswer));
            return;
        };
        let (handle, id) = (self.peers[index].handle, self.peers[index].id.clone());
        self.peers[index].numbers = Numbers::Promised(number);
        self.peers[index].we_asked = true;
        let promise = promise_of(&number, &self.id, &id);
        self.send(now, handle, &Talk::Ask { promise });
    }

    fn on_ask(&mut self, now: Millis, index: usize, promise: [u8; 32]) {
        if self.peers[index].joined {
            return;
        }
        let (handle, id) = (self.peers[index].handle, self.peers[index].id.clone());
        match self.peers[index].numbers {
            Numbers::None => {}
            // both pressed Join at once: the one with the smaller key goes on asking
            Numbers::Promised(_) if self.id > id => self.peers[index].we_asked = false,
            _ => return,
        }
        self.declined.retain(|(_, at)| now.saturating_sub(*at) < DECLINED_MS);
        let expected = self.wanted.contains_key(&id) || self.group_of(&id).is_some();
        let refusal = if self.declined.iter().any(|(d, _)| *d == id) || (!expected && self.declined.len() >= MAX_DECLINED) {
            Some(Refused::Declined)
        } else if self.peers.iter().any(|p| p.id != id && !p.joined && p.asked_at.is_some()) || self.peers.iter().filter(|p| p.joined).count() >= MAX_MEMBERS {
            Some(Refused::Busy)
        } else {
            None
        };
        let number = refusal.is_none().then(|| new_number(self.entropy.as_mut()).ok()).flatten();
        let Some(number) = number else {
            self.send(now, handle, &Talk::No(refusal.unwrap_or(Refused::Busy)));
            self.drop_peer(now, handle, Gone::Left);
            return;
        };
        self.peers[index].numbers = Numbers::Given { promise, number };
        self.send(now, handle, &Talk::Number { number });
    }

    fn on_number(&mut self, now: Millis, index: usize, theirs: &Number) {
        if self.peers[index].joined {
            return;
        }
        let Numbers::Promised(mine) = self.peers[index].numbers else {
            return self.garbage(now, index, "sent a number nobody asked for");
        };
        let (handle, id) = (self.peers[index].handle, self.peers[index].id.clone());
        self.send(now, handle, &Talk::Reveal { number: mine });
        self.peers[index].numbers = Numbers::Code(code_of(&mine, theirs, &self.id, &id));
        self.peers[index].asked_at = Some(now);
        // a person that is known by his key: pressing Join was the yes
        if self.peers[index].mine.is_none() && self.group_of(&id) == Some(TrustGroup::Collaborator) {
            self.say_yes(now, index, TrustGroup::Collaborator);
        }
        self.events.push(SessionEvent::Changed);
    }

    fn on_reveal(&mut self, now: Millis, index: usize, theirs: &Number) {
        if self.peers[index].joined {
            return;
        }
        let Numbers::Given { promise, number: mine } = self.peers[index].numbers else {
            return self.garbage(now, index, "showed a number it had not promised");
        };
        let (handle, id) = (self.peers[index].handle, self.peers[index].id.clone());
        if !keeps_promise(&promise, theirs, &id, &self.id) {
            let who = self.peers[index].who();
            self.wanted.remove(&id);
            self.left.insert(id);
            self.send(now, handle, &Talk::No(Refused::Tampered));
            self.drop_peer(now, handle, Gone::Left);
            self.events.push(SessionEvent::NotJoined(who, Refused::Tampered));
            return;
        }
        self.peers[index].numbers = Numbers::Code(code_of(theirs, &mine, &id, &self.id));
        self.peers[index].asked_at = Some(now);
        self.events.push(SessionEvent::Changed);
    }

    fn say_yes(&mut self, now: Millis, index: usize, group: TrustGroup) {
        self.peers[index].mine = Some(group);
        let handle = self.peers[index].handle;
        self.send(now, handle, &Talk::Yes { own: group == TrustGroup::MyDevices });
        self.try_join(now, index);
    }

    /// Both have said yes: the computer is in the session.
    fn try_join(&mut self, _now: Millis, index: usize) {
        let peer = &self.peers[index];
        let (Some(group), Some(_), false) = (peer.mine, peer.theirs, peer.joined) else {
            return;
        };
        if self.peers.iter().filter(|p| p.joined).count() >= MAX_MEMBERS {
            return;
        }
        let who = self.peers[index].who();
        self.peers[index].joined = true;
        self.peers[index].asked_at = None;
        self.consent.insert(who.id.clone(), group);
        self.left.remove(&who.id);
        self.went.remove(&who.id);
        self.wanted.remove(&who.id);
        self.redial.remove(&who.id);
        self.remember(&who, group);
        let cards = self.cards_for(&who.id);
        self.peers[index].place.offer(cards);
        self.events.push(SessionEvent::Joined(who));
        self.events.push(SessionEvent::Changed);
    }

    fn remember(&mut self, who: &Who, group: TrustGroup) {
        let name = if who.user.is_empty() || group == TrustGroup::MyDevices { who.computer.clone() } else { format!("{} ({})", who.user, who.computer) };
        let kind = if group == TrustGroup::MyDevices { PeerKind::Device } else { PeerKind::Person };
        let record = TrustRecord { peer: who.id.clone(), name, kind, group };
        if self.known.contains(&record) {
            return;
        }
        self.known.retain(|r| r.peer != who.id);
        if self.known.len() >= MAX_KNOWN {
            // a person gives way before an own computer does, the one that was joined first before the others
            let goes = self.known.iter().position(|r| r.group == TrustGroup::Collaborator).unwrap_or(0);
            self.known.remove(goes);
        }
        self.known.push(record);
        self.events.push(SessionEvent::Keep);
    }

    // ---- places and screens

    /// The screens of this computer as `id` is told of them.
    fn cards_for(&self, id: &str) -> Vec<ScreenCard> {
        self.here
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let hold = match self.claims.holder(h.id) {
                    None => Hold::Nobody,
                    Some(holder) if holder == id => Hold::You,
                    Some(_) => Hold::Another,
                };
                let follows = i == 0 && self.following.as_ref().is_some_and(|(whom, _)| whom == id);
                ScreenCard { id: h.id, role: h.role, file: h.file.clone(), page: h.page, pages: h.pages, hold, goes_with_you: follows || hold == Hold::You }
            })
            .collect()
    }

    fn offer_places(&mut self) {
        for i in 0..self.peers.len() {
            if self.peers[i].joined {
                let cards = self.cards_for(&self.peers[i].id);
                self.peers[i].place.offer(cards);
            }
        }
    }

    /// The page this side is at goes to the screen it drives.
    fn order_place(&mut self) {
        let Lead::Held { id, screen } = &self.lead else {
            return;
        };
        let Some(here) = self.here.first().filter(|h| !h.file.is_empty()) else {
            return;
        };
        let order = (*screen, here.file.clone(), here.page);
        if let Some(p) = self.peers.iter_mut().find(|p| p.id == *id && p.joined) {
            p.order.offer(order);
        }
    }

    /// The page `screen` of `id` shows is shown here, unless it only went where this side had gone.
    fn go_after(&mut self, id: &str, screen: ScreenId) {
        let card = self.peers.iter().find(|p| p.id == id && p.joined).and_then(|p| p.screens.iter().find(|c| c.id == screen)).cloned();
        if let Some(card) = card.filter(|c| !c.goes_with_you && !c.file.is_empty()) {
            self.show(card.file, card.page);
        }
    }

    fn show(&mut self, file: String, page: u32) {
        let Some(here) = self.here.first() else {
            return;
        };
        if here.file == file && here.page == page {
            return;
        }
        let screen = here.id;
        self.shown = Some(Shown { file: file.clone(), page, at: self.now });
        self.events.push(SessionEvent::Show { screen, file, page });
    }

    fn on_claim(&mut self, now: Millis, index: usize, screen: ScreenId) {
        let (id, group) = (self.peers[index].id.clone(), self.peers[index].mine.unwrap_or(TrustGroup::Collaborator));
        if !self.here.iter().any(|h| h.id == screen) {
            self.send_to(now, &id, &Talk::Claimed { screen, granted: false });
            return;
        }
        match self.claims.claim(screen, &id, group) {
            Claim::Granted { from } => {
                if let Some(from) = from {
                    self.send_to(now, &from, &Talk::TakenBack { screen });
                }
                // one direction at a time
                if matches!(&self.lead, Lead::Asked { id: led, .. } | Lead::Held { id: led, .. } if *led == id) {
                    self.release(now);
                }
                self.following = None;
                self.send_to(now, &id, &Talk::Claimed { screen, granted: true });
                self.offer_places();
            }
            Claim::Asked => {}
            Claim::Busy => {
                self.send_to(now, &id, &Talk::Claimed { screen, granted: false });
            }
        }
        self.events.push(SessionEvent::Changed);
    }

    fn on_show(&mut self, now: Millis, index: usize, screen: ScreenId, file: String, page: u32) {
        let id = self.peers[index].id.clone();
        if !self.claims.may_drive(screen, &id) {
            let name = self.peers[index].who().computer;
            self.events.push(SessionEvent::Diagnostic(format!("{name} may not show a page on {screen}: it does not hold it")));
            return;
        }
        let orders = &mut self.peers[index].orders;
        orders.retain(|at| now.saturating_sub(*at) < 1_000);
        if orders.len() >= ORDERS_PER_SECOND {
            return;
        }
        orders.push(now);
        if self.here.first().is_some_and(|h| h.id == screen) {
            self.show(file, page);
        } else {
            self.events.push(SessionEvent::Show { screen, file, page });
        }
    }

    // ---- time

    /// Who is on the network now, with the same project, and an own computer among them that should be here is dialed.
    fn look_round(&mut self, now: Millis) {
        let news = !self.discovery.poll(now).is_empty();
        if !news && self.looked_at.is_some_and(|at| now.saturating_sub(at) < LOOK_EVERY_MS) {
            return;
        }
        self.looked_at = Some(now);
        let same = |n: &Nearby| n.endpoint_id != self.id && n.advert.as_ref().is_some_and(|a| a.project == self.me.project && a.role == Some(Role::Review));
        let nearby: Vec<Nearby> = self.discovery.nearby().into_iter().filter(same).collect();
        if nearby != self.nearby {
            self.nearby = nearby;
            self.events.push(SessionEvent::Changed);
        }
        for id in self.nearby.iter().map(|n| n.endpoint_id.clone()).collect::<Vec<_>>() {
            let expected = self.consent.contains_key(&id) || self.group_of(&id) == Some(TrustGroup::MyDevices);
            if !expected || self.left.contains(&id) || self.went.contains(&id) || self.wanted.contains_key(&id) || self.peers.iter().any(|p| p.id == id) {
                continue;
            }
            let (due, wait) = self.redial.get(&id).copied().unwrap_or((now, REJOIN_FIRST_MS));
            if now >= due {
                self.redial.insert(id.clone(), (now + wait, (wait * 2).min(REJOIN_MAX_MS)));
                let _dialed = self.link.connect(now, &id);
            }
        }
    }

    fn tick(&mut self, now: Millis) {
        for id in self.wanted.iter().filter(|(_, since)| now.saturating_sub(**since) > JOIN_DIAL_MS).map(|(id, _)| id.clone()).collect::<Vec<_>>() {
            // (a computer that has answered and whose person is thinking has the longer time of a question)
            if self.peers.iter().any(|p| p.id == id && p.asked_at.is_some()) {
                continue;
            }
            self.wanted.remove(&id);
            let who = self.nearby.iter().find(|n| n.endpoint_id == id).map_or_else(|| Who { id, computer: String::new(), user: String::new() }, |n| self.who_nearby(n));
            self.events.push(SessionEvent::NotJoined(who, Refused::NoAnswer));
            self.events.push(SessionEvent::Changed);
        }
        for handle in self.peers.iter().map(|p| p.handle).collect::<Vec<_>>() {
            let Some(index) = self.peers.iter().position(|p| p.handle == handle) else {
                continue;
            };
            let p = &self.peers[index];
            let silent = now.saturating_sub(p.last_rx) > PEER_TIMEOUT_MS;
            let mute = p.greeting.is_none() && now.saturating_sub(p.since) > HELLO_TIMEOUT_MS;
            let idle = !p.joined && p.asked_at.is_none() && now.saturating_sub(p.since) > STRANGER_IDLE_MS;
            if silent || mute || idle {
                self.drop_peer(now, handle, Gone::Lost);
                continue;
            }
            if !p.joined && p.asked_at.is_some_and(|at| now.saturating_sub(at) > CONFIRM_TIMEOUT_MS) {
                let (who, we_asked) = (p.who(), p.we_asked);
                self.wanted.remove(&who.id);
                self.left.insert(who.id.clone());
                if !we_asked {
                    // a question that nobody answers is a no: it does not come again at once
                    self.declined.push((who.id.clone(), now));
                }
                self.send(now, handle, &Talk::No(Refused::NoAnswer));
                self.drop_peer(now, handle, Gone::Left);
                self.events.push(SessionEvent::NotJoined(who, Refused::NoAnswer));
                continue;
            }
            if now >= self.peers[index].next_ping_at && self.peers[index].greeted {
                self.peers[index].next_ping_at = now + PING_INTERVAL_MS;
                self.send(now, handle, &Talk::Ping);
            }
            if let Some(cards) = self.peers[index].place.take(now) {
                if self.peers[index].sent.as_ref() != Some(&cards) {
                    self.peers[index].sent = Some(cards.clone());
                    self.send(now, handle, &Talk::Screens(cards));
                }
            }
            if let Some((screen, file, page)) = self.peers[index].order.take(now) {
                // (let go of meanwhile: nothing more goes there)
                if matches!(&self.lead, Lead::Held { id, screen: s } if *id == self.peers[index].id && *s == screen) {
                    self.send(now, handle, &Talk::Show { screen, file, page });
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
