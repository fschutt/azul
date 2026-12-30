//! Several AzReviews on one local network in one session. A pure state machine over a [`Link`] and a [`Discovery`]: no window, no app state.
//! The app polls it with a clock, tells it what its screens show, and gets [`SessionEvent`]s back.
//!
//! WHO IS THERE. Every computer announces the project it reviews (a hash, never a path). The ones with the same project are
//! [`Session::nearby`]; nothing is sent to them and nothing comes from them until somebody presses Join.
//!
//! JOINING NEEDS A YES ON BOTH SIDES. Both screens show the same six digits (`session_join.rs`), and each person says what the other
//! computer is to him: his own, or another person's. Until both have said yes nothing but the greeting is sent. An own computer that was
//! joined once joins by itself from then on (its key is known); a person is asked about each time, and the answer holds until one of the two
//! leaves or the program ends. One question at a time, a no holds for five minutes, and after three requests without a yes nobody new may ask
//! for as long, however they ended: somebody between two computers who asks both and gives up before the digits are shown has tried once.
//!
//! WHAT IS SHARED: which file and page each screen shows, and who drives it. Nothing else goes by itself; a board goes when somebody hands a copy
//! of it over (`session_gift.rs`), and comes in when the person here says yes (from an own computer, at once).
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
    CLAIM_AGAIN_MS, CONFIRM_TIMEOUT_MS, DECLINED_MS, GIFT_IDLE_MS, GIFT_OFFER_MS, HELLO_TIMEOUT_MS, JOIN_DIAL_MS, LAST_WORD_MS, MAX_CLAIMS, MAX_KNOWN, MAX_MEMBERS, MAX_NOT_NOW,
    MAX_GIFT_BYTES, MAX_OFFERS, MAX_SCREENS, MAX_SESSION_LINKS, MAX_STRANGERS, MAX_STRANGER_FRAMES, MAX_TRIES, ORDERS_PER_SECOND, PEER_TIMEOUT_MS, PING_INTERVAL_MS, PLACE_MAX_HZ,
    REJOIN_FIRST_MS, REJOIN_MAX_MS, SESSION_MIN_PROTOCOL, SESSION_PROTOCOL, STRANGER_BEATS, STRANGER_BEAT_MS, STRANGER_IDLE_MS, TRIES_PER_PRESS,
};
use crate::link::{Delivery, Link, LinkEvent, Millis, PeerHandle};
use crate::pace::Pacer;
use crate::pairing::Entropy;
use crate::session_frame::{mark_of, Greeting, Hold, Refused, ScreenCard, Talk};
use crate::session_gift::{hash_of, stretch, Incoming, Step};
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
    /// This person hands a board over: is a copy of it wanted? ([`Session::answer_gift`])
    Gift { who: Who, name: String, size: u32 },
}

/// What became of handing a board over ([`Session::give`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Given {
    /// The other side is asked whether it wants it.
    Offered,
    /// It is empty, or larger than any that may be sent.
    NotThisSize,
    /// Another one is under way.
    OneIsUnderWay,
    /// The other computer is not in the session.
    NotHere,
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
    /// The page that the first screen shows is the right one again: a page of [`SessionEvent::Show`] that it has not gone to yet is not wanted.
    Stay,
    /// The screen this side drove is not this side's any more: it was taken back, or lost.
    LeadEnded(Who),
    /// The screen this side asked for is not given.
    LeadRefused(Who),
    /// A board came, whole and as it was offered. (Its bytes are another computer's: what reads them holds them to limits of its own.)
    Gift { who: Who, name: String, bytes: Vec<u8> },
    /// The board this side handed over is there.
    GiftTaken(Who),
    /// It is not wanted.
    GiftRefused(Who),
    /// It broke off, in one direction or the other.
    GiftLost(Who),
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
    beats: u64,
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
    /// Whose move it was.
    origin: u64,
}

/// A board that goes out.
struct Giving {
    to: String,
    gift: u32,
    bytes: Vec<u8>,
    /// How far it was asked for (`None`: nobody has said yes yet).
    at: Option<usize>,
    last: Millis,
}

/// A board that comes in, or that the person is asked about.
struct Getting {
    from: String,
    gift: u32,
    name: String,
    size: u32,
    hash: [u8; 32],
    copy: Option<Incoming>,
    last: Millis,
}

/// A press of Join.
#[derive(Clone, Copy)]
struct Press {
    at: Millis,
    /// How often numbers were made for it.
    tries: u32,
}

/// The session of this computer.
pub struct Session<L: Link> {
    link: L,
    discovery: Box<dyn Discovery>,
    entropy: Box<dyn Entropy>,
    me: Me,
    id: String,
    /// This run's number ([`Greeting::run`]).
    run: u64,
    known: Vec<TrustRecord>,
    peers: Vec<Peer>,
    /// Connections that have had their last word, and when they are closed: the word has to arrive.
    closing: Vec<(PeerHandle, Millis)>,
    nearby: Vec<Nearby>,
    looked_at: Option<Millis>,
    /// The clock at the last poll (what a call that carries no time uses).
    now: Millis,
    /// The computers somebody pressed Join for.
    wanted: BTreeMap<String, Press>,
    /// The session is over ([`Session::wind_up`]): nobody comes in any more, and the link is closed at this time.
    over_at: Option<Millis>,
    /// "Not now": not offered again in this run.
    not_now: BTreeSet<String>,
    /// The ones this side left or turned down: they come back when this side says so.
    left: BTreeSet<String>,
    /// The ones that left or that turned this side down: they are not dialed, and are welcome when they come (an own computer whose program
    /// ended says the same as one whose person pressed Leave).
    went: BTreeSet<String>,
    /// The yes to a computer, for this run here and that run there.
    consent: BTreeMap<String, (TrustGroup, u64)>,
    /// The ones that were told no.
    declined: Vec<(String, Millis)>,
    /// The ones that asked by themselves and have no yes, however it ended.
    tries: Vec<(String, Millis)>,
    /// When a computer that should be here is dialed again, and the wait after that.
    redial: BTreeMap<String, (Millis, u64)>,
    claims: Claims,
    here: Vec<Here>,
    lead: Lead,
    following: Option<(String, ScreenId)>,
    shown: Option<Shown>,
    /// Whose move the page is that the first screen shows.
    origin: u64,
    /// The people who were told that they do not get a screen, and those who asked for one.
    claims_refused: Vec<(String, Millis)>,
    claims_asked: Vec<(String, Millis)>,
    giving: Option<Giving>,
    getting: Option<Getting>,
    gifts: u32,
    /// The people who offered a board.
    offers: Vec<(String, Millis)>,
    events: Vec<SessionEvent>,
}

impl<L: Link> Session<L> {
    /// A session with nobody in it.
    pub fn new(link: L, discovery: Box<dyn Discovery>, me: Me, mut entropy: Box<dyn Entropy>) -> Self {
        let id = link.local_id();
        let (run, origin) = (new_run(entropy.as_mut()), mark_of(&id));
        Session {
            link,
            discovery,
            entropy,
            me: Me { computer: clean(&me.computer), user: clean(&me.user), ..me },
            id,
            run,
            known: Vec::new(),
            peers: Vec::new(),
            closing: Vec::new(),
            nearby: Vec::new(),
            looked_at: None,
            now: 0,
            wanted: BTreeMap::new(),
            over_at: None,
            not_now: BTreeSet::new(),
            left: BTreeSet::new(),
            went: BTreeSet::new(),
            consent: BTreeMap::new(),
            declined: Vec::new(),
            tries: Vec::new(),
            redial: BTreeMap::new(),
            claims: Claims::default(),
            here: Vec::new(),
            lead: Lead::None,
            following: None,
            shown: None,
            origin,
            claims_refused: Vec::new(),
            claims_asked: Vec::new(),
            giving: None,
            getting: None,
            gifts: 0,
            offers: Vec::new(),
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
            .filter(|n| !self.wanted.contains_key(&n.endpoint_id))
            .filter(|n| !self.peers.iter().any(|p| p.id == n.endpoint_id && (p.joined || p.asked_at.is_some() || p.mine.is_some())))
            .map(|n| Neighbour { who: self.who_nearby(n), known: self.group_of(&n.endpoint_id) })
            .collect()
    }

    /// The neighbour the person is told of by itself: one that was not turned down, and none after some "Not now" (names that somebody makes up
    /// would go on for ever).
    #[must_use]
    pub fn offer(&self) -> Option<Neighbour> {
        if self.not_now.len() >= MAX_NOT_NOW {
            return None;
        }
        self.neighbours().into_iter().find(|n| !self.not_now.contains(&n.who.id))
    }

    /// This computer leaves for good (the switch is off, another folder is open): nobody comes in any more, and [`Session::is_over`] says when the
    /// last words have had their time and the link may be closed. Until then it is polled.
    pub fn wind_up(&mut self, now: Millis) {
        self.leave(now);
        self.over_at = Some(now + LAST_WORD_MS);
    }

    /// Whether a session that was wound up has nothing more to say.
    #[must_use]
    pub fn is_over(&self, now: Millis) -> bool {
        self.over_at.is_some_and(|at| self.closing.is_empty() || now >= at)
    }

    /// What waits for this person's word, the oldest first.
    #[must_use]
    pub fn questions(&self) -> Vec<Question> {
        let mut out: Vec<Question> = Vec::new();
        for p in self.peers.iter().filter(|p| !p.joined && p.asked_at.is_some()) {
            out.push(match (p.mine, p.numbers) {
                (None, Numbers::Code(code)) => Question::Join { who: p.who(), code, known: self.knows(&p.who()), we_asked: p.we_asked },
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
        if let Some(g) = self.getting.as_ref().filter(|g| g.copy.is_none()) {
            if let Some(p) = self.peers.iter().find(|p| p.id == g.from) {
                out.push(Question::Gift { who: p.who(), name: g.name.clone(), size: g.size });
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

    /// Whether `who` was joined before, by this name: whoever comes under another one is asked for the digits again, or a guest of last week would
    /// come in as somebody else.
    fn knows(&self, who: &Who) -> bool {
        self.known.iter().any(|r| r.peer == who.id && r.name == name_of(who, r.group))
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
        self.wanted.insert(id.to_string(), Press { at: now, tries: 0 });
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
                if self.group_of(id) == Some(TrustGroup::MyDevices) {
                    // (it would come by itself)
                    self.left.insert(id.to_string());
                }
                if open.is_some_and(|index| !self.peers[index].we_asked) {
                    self.declined.push((id.to_string(), now));
                }
                // (also a joining that has not got as far as a question: a number that is under way would make one of it, or a yes)
                for handle in self.peers.iter().filter(|p| p.id == id && !p.joined).map(|p| p.handle).collect::<Vec<_>>() {
                    self.left.insert(id.to_string());
                    self.last_word(now, handle, &Talk::No(Refused::Declined), Gone::Left);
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
        // the ones that are not here at the moment too
        self.left.extend(self.known.iter().filter(|r| r.group == TrustGroup::MyDevices).map(|r| r.peer.clone()));
        self.left.extend(self.consent.keys().cloned());
        self.wanted.clear();
        self.consent.clear();
        // whoever did not hear of it sees another run, and asks its person again
        self.run = new_run(self.entropy.as_mut());
        self.events.push(SessionEvent::Changed);
    }

    /// The computer `id` is not in the session any more.
    pub fn part(&mut self, now: Millis, id: &str) {
        self.left.insert(id.to_string());
        self.consent.remove(id);
        self.wanted.remove(id);
        for handle in self.peers.iter().filter(|p| p.id == id).map(|p| p.handle).collect::<Vec<_>>() {
            self.last_word(now, handle, &Talk::Leave, Gone::Left);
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
            // it goes one way: a screen that somebody drives does not follow somebody else
            if let Some(first) = self.here.first().map(|h| h.id) {
                self.take_back(self.now, first);
            }
            // one direction at a time: a screen that is driven from here is not followed
            if matches!(&self.lead, Lead::Asked { id: led, .. } | Lead::Held { id: led, .. } if *led == id) {
                self.release(self.now);
            }
            // (the press goes there whoever turned that page; later moves of this side's own are not gone after)
            self.go_after(&id, screen, true);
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
            if !yes {
                self.claims_refused.push((peer.clone(), now));
            }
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

    // ---- a board, handed over

    /// Offers `id` a copy of a board.
    pub fn give(&mut self, now: Millis, id: &str, name: &str, bytes: Vec<u8>) -> Given {
        let Some(size) = u32::try_from(bytes.len()).ok().filter(|n| (1..=MAX_GIFT_BYTES).contains(&(*n as usize))) else {
            return Given::NotThisSize;
        };
        if self.giving.is_some() {
            return Given::OneIsUnderWay;
        }
        self.gifts = self.gifts.wrapping_add(1);
        let (gift, name) = (self.gifts, crate::limits::cut_bytes(name, crate::limits::MAX_GIFT_NAME_BYTES, "gift name").0);
        if !self.send_to(now, id, &Talk::Offer { gift, name, size, hash: hash_of(&bytes) }) {
            return Given::NotHere;
        }
        self.giving = Some(Giving { to: id.to_string(), gift, bytes, at: None, last: now });
        self.events.push(SessionEvent::Changed);
        Given::Offered
    }

    /// The board that goes out: to whom, and how much of it is there, in percent (`None`: he has not said yes yet).
    #[must_use]
    pub fn giving(&self) -> Option<(&str, Option<u8>)> {
        self.giving.as_ref().map(|g| (g.to.as_str(), g.at.map(|at| u8::try_from(at * 100 / g.bytes.len()).unwrap_or(100))))
    }

    /// The board that comes in: from whom, and how much of it is here, in percent.
    #[must_use]
    pub fn getting(&self) -> Option<(&str, u8)> {
        self.getting.as_ref().and_then(|g| Some((g.from.as_str(), g.copy.as_ref()?.percent())))
    }

    /// The word of the person at this computer about [`Question::Gift`].
    pub fn answer_gift(&mut self, now: Millis, yes: bool) {
        let Some(mut getting) = self.getting.take_if(|g| g.copy.is_none()) else {
            return;
        };
        self.events.push(SessionEvent::Changed);
        let (from, gift) = (getting.from.clone(), getting.gift);
        match Incoming::new(getting.size, getting.hash).filter(|_| yes) {
            Some(mut copy) => {
                let at = copy.ask();
                self.want(now, &from, gift, at);
                getting.copy = Some(copy);
                getting.last = now;
                self.getting = Some(getting);
            }
            None => {
                self.send_to(now, &from, &Talk::NoGift { gift });
            }
        }
    }

    /// The board that goes out goes no further.
    pub fn stop_giving(&mut self, now: Millis) {
        if let Some(g) = self.giving.take() {
            self.send_to(now, &g.to, &Talk::NoGift { gift: g.gift });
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
            self.origin = self.shown.as_ref().filter(|_| for_somebody).map_or_else(|| mark_of(&self.id), |s| s.origin);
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
                LinkEvent::Connected { peer, .. } if self.over_at.is_some() => self.link.disconnect(peer),
                LinkEvent::Connected { peer, id } => self.on_connected(now, peer, id),
                LinkEvent::Disconnected { peer, .. } => {
                    self.closing.retain(|(handle, _)| *handle != peer);
                    self.drop_peer(now, peer, Gone::Lost);
                }
                LinkEvent::Received { peer, bytes, .. } => self.on_received(now, peer, &bytes),
                LinkEvent::Failed { text } | LinkEvent::DialFailed { text, .. } => self.events.push(SessionEvent::Diagnostic(format!("the network said: {text}"))),
            }
        }
        if self.over_at.is_none() {
            self.look_round(now);
        }
        self.tick(now);
        std::mem::take(&mut self.events)
    }

    /// Ends the session and its endpoint. (The others are told when there is time for it: [`Session::wind_up`], then [`Session::poll`] until
    /// [`Session::is_over`]. Otherwise their connection is lost, and they ask their person again when this computer comes back.)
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
            run: self.run,
        };
        let handle = self.peers[index].handle;
        self.send(now, handle, &Talk::Greeting(greeting));
    }

    fn on_connected(&mut self, now: Millis, handle: PeerHandle, id: String) {
        let expected = self.group_of(&id).is_some() || self.wanted.contains_key(&id) || self.consent.contains_key(&id);
        let strangers = self.peers.iter().filter(|p| !p.joined).count() + self.closing.len();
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
            beats: 0,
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

    /// The connection is over, at once.
    fn drop_peer(&mut self, now: Millis, handle: PeerHandle, why: Gone) {
        if self.take_out(now, handle, why) {
            self.link.disconnect(handle);
        }
    }

    /// The connection is over with `talk`. Here it ends at once; the connection itself stands a moment longer, or the word would go with it.
    fn last_word(&mut self, now: Millis, handle: PeerHandle, talk: &Talk, why: Gone) {
        self.send(now, handle, talk);
        if self.take_out(now, handle, why) {
            self.closing.push((handle, now + LAST_WORD_MS));
        }
    }

    /// The computer is none of the session's any more: what it held is free, what it was asked is not asked. `false`: it was none.
    fn take_out(&mut self, now: Millis, handle: PeerHandle, why: Gone) -> bool {
        let Some(index) = self.peers.iter().position(|p| p.handle == handle) else {
            return false;
        };
        let peer = self.peers.remove(index);
        if let Some(rest) = self.peers.iter().position(|p| p.id == peer.id) {
            // the other connection to the same computer takes over
            if !self.peers[rest].greeted {
                self.greet(now, rest);
            }
        }
        if peer.joined {
            let going = self.giving.take_if(|g| g.to == peer.id).is_some();
            let coming = self.getting.take_if(|g| g.from == peer.id).is_some_and(|g| g.copy.is_some());
            if going || coming {
                self.events.push(SessionEvent::GiftLost(peer.who()));
            }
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
        true
    }

    /// `id` left, or turned this side down: it is not dialed. (Only of a computer that would be: anybody else's key is not kept.)
    fn it_went(&mut self, id: &str) {
        if self.consent.contains_key(id) || self.wanted.contains_key(id) || self.group_of(id).is_some() {
            self.went.insert(id.to_string());
        }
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
        let talk = decode(bytes);
        if !self.peers[index].joined {
            let p = &mut self.peers[index];
            let too_much = if matches!(talk, Ok(Talk::Ping | Talk::Pong)) {
                p.beats += 1;
                p.beats > STRANGER_BEATS + now.saturating_sub(p.since) / STRANGER_BEAT_MS
            } else {
                p.frames += 1;
                p.frames > MAX_STRANGER_FRAMES
            };
            if too_much {
                self.events.push(SessionEvent::Diagnostic("a computer that has not joined sent too much: its connection was closed".to_string()));
                self.drop_peer(now, handle, Gone::Lost);
                return;
            }
        }
        let talk = match talk {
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
                self.it_went(&who.id);
                self.wanted.remove(&who.id);
                self.drop_peer(now, handle, Gone::Left);
                if was_open {
                    self.events.push(SessionEvent::NotJoined(who, why));
                }
            }
            Talk::Leave => {
                let id = self.peers[index].id.clone();
                self.it_went(&id);
                self.consent.remove(&id);
                self.drop_peer(now, handle, Gone::Left);
            }
            Talk::Screens(cards) => {
                self.peers[index].screens = cards;
                self.events.push(SessionEvent::Changed);
                if let Some((id, screen)) = self.following.clone().filter(|(id, _)| *id == self.peers[index].id) {
                    if self.is_in_time(now, index) {
                        self.go_after(&id, screen, false);
                    }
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
                        self.events.push(SessionEvent::LeadRefused(self.peers[index].who()));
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
            Talk::Offer { gift, name, size, hash } => self.on_offer(now, index, gift, &name, size, hash),
            Talk::Want { gift, from } => self.on_want(now, index, gift, from),
            Talk::Part { gift, from, bytes } => self.on_part(now, index, gift, from, &bytes),
            Talk::Got { gift } => {
                let who = self.peers[index].who();
                if self.giving.take_if(|g| g.to == who.id && g.gift == gift && g.at.is_some()).is_some() {
                    self.events.extend([SessionEvent::GiftTaken(who), SessionEvent::Changed]);
                }
            }
            Talk::NoGift { gift } => {
                let who = self.peers[index].who();
                if let Some(g) = self.giving.take_if(|g| g.to == who.id && g.gift == gift) {
                    self.events.push(if g.at.is_some() { SessionEvent::GiftLost(who.clone()) } else { SessionEvent::GiftRefused(who.clone()) });
                }
                if self.getting.take_if(|g| g.from == who.id && g.gift == gift).is_some_and(|g| g.copy.is_some()) {
                    self.events.push(SessionEvent::GiftLost(who));
                }
                self.events.push(SessionEvent::Changed);
            }
        }
    }

    fn want(&mut self, now: Millis, id: &str, gift: u32, from: usize) {
        self.send_to(now, id, &Talk::Want { gift, from: u32::try_from(from).unwrap_or(u32::MAX) });
    }

    fn on_offer(&mut self, now: Millis, index: usize, gift: u32, name: &str, size: u32, hash: [u8; 32]) {
        let (id, own) = (self.peers[index].id.clone(), self.peers[index].mine == Some(TrustGroup::MyDevices));
        self.offers.retain(|(_, at)| now.saturating_sub(*at) < CLAIM_AGAIN_MS);
        let too_many = !own && self.offers.iter().filter(|(p, _)| *p == id).count() >= MAX_OFFERS;
        if self.getting.is_some() || too_many || Incoming::new(size, hash).is_none() {
            self.send_to(now, &id, &Talk::NoGift { gift });
            return;
        }
        if !own {
            self.offers.push((id.clone(), now));
        }
        self.getting = Some(Getting { from: id, gift, name: clean(name), size, hash, copy: None, last: now });
        self.events.push(SessionEvent::Changed);
        if own {
            // its person has just sent it
            self.answer_gift(now, true);
        }
    }

    fn on_want(&mut self, now: Millis, index: usize, gift: u32, from: u32) {
        let id = self.peers[index].id.clone();
        let Some(g) = self.giving.as_mut().filter(|g| g.to == id && g.gift == gift) else {
            self.send_to(now, &id, &Talk::NoGift { gift });
            return;
        };
        let from = from as usize;
        // (it goes one way: whoever asks for the same stretch again and again makes this side send for ever)
        if from >= g.bytes.len() || g.at.map_or(from != 0, |at| from <= at) {
            self.giving = None;
            self.send_to(now, &id, &Talk::NoGift { gift });
            self.events.extend([SessionEvent::GiftLost(self.peers[index].who()), SessionEvent::Changed]);
            return;
        }
        g.at = Some(from);
        g.last = now;
        let parts: Vec<Talk> =
            stretch(&g.bytes, from).into_iter().map(|(at, part)| Talk::Part { gift, from: u32::try_from(at).unwrap_or(u32::MAX), bytes: part.to_vec() }).collect();
        for part in &parts {
            self.send_to(now, &id, part);
        }
        self.events.push(SessionEvent::Changed);
    }

    fn on_part(&mut self, now: Millis, index: usize, gift: u32, from: u32, bytes: &[u8]) {
        let who = self.peers[index].who();
        // (parts of one that was given up meanwhile are still on their way: they are nothing)
        let Some(copy) = self.getting.as_mut().filter(|g| g.from == who.id && g.gift == gift).and_then(|g| {
            g.last = now;
            g.copy.as_mut()
        }) else {
            return;
        };
        match copy.take(from, bytes) {
            Step::Wait => {}
            Step::Ask(at) => {
                self.want(now, &who.id, gift, at);
                self.events.push(SessionEvent::Changed);
            }
            Step::Whole(bytes) => {
                let name = self.getting.take().map(|g| g.name).unwrap_or_default();
                self.send_to(now, &who.id, &Talk::Got { gift });
                self.events.extend([SessionEvent::Gift { who, name, bytes }, SessionEvent::Changed]);
            }
            Step::Broken(why) => {
                self.getting = None;
                self.send_to(now, &who.id, &Talk::NoGift { gift });
                self.events.extend([SessionEvent::Diagnostic(format!("a board that came was thrown away: {why}")), SessionEvent::GiftLost(who), SessionEvent::Changed]);
            }
        }
    }

    /// A gift that nobody answers, or that stands still, is over.
    fn tick_gifts(&mut self, now: Millis) {
        let late = |last: Millis, under_way: bool| now.saturating_sub(last) > if under_way { GIFT_IDLE_MS } else { GIFT_OFFER_MS };
        let who_is = |peers: &[Peer], id: &str| peers.iter().find(|p| p.id == id).map(Peer::who);
        if let Some(g) = self.giving.take_if(|g| late(g.last, g.at.is_some())) {
            self.send_to(now, &g.to, &Talk::NoGift { gift: g.gift });
            let lost = g.at.is_some();
            self.events.extend(who_is(&self.peers, &g.to).map(|who| if lost { SessionEvent::GiftLost(who) } else { SessionEvent::GiftRefused(who) }));
            self.events.push(SessionEvent::Changed);
        }
        if let Some(g) = self.getting.take_if(|g| late(g.last, g.copy.is_some())) {
            self.send_to(now, &g.from, &Talk::NoGift { gift: g.gift });
            if g.copy.is_some() {
                self.events.extend(who_is(&self.peers, &g.from).map(SessionEvent::GiftLost));
            }
            self.events.push(SessionEvent::Changed);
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
            // (it is not dialed for it any more, and is welcome when it comes with this project)
            let who = self.peers[index].who();
            self.it_went(&who.id);
            let wanted = self.wanted.remove(&who.id).is_some();
            self.last_word(now, handle, &Talk::No(why), Gone::Left);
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
        // a yes is good for the run it was given to: a program that started anew, or that left meanwhile, is asked about again
        let run = self.peers[index].greeting.as_ref().map_or(0, |g| g.run);
        // and so is a person who comes under another name
        let by_this_name = self.knows(&self.peers[index].who());
        self.consent.retain(|of, (group, given)| *of != id || (*given == run && run != 0 && (by_this_name || *group == TrustGroup::MyDevices)));
        let own = self.group_of(&id).filter(|g| *g == TrustGroup::MyDevices && !self.left.contains(&id));
        let standing = self.consent.get(&id).map(|(group, _)| *group).or(own);
        if let Some(group) = standing {
            self.say_yes(now, index, group);
        }
        // (asked even where the yes stands: the other one may have forgotten this computer, and has to see the code)
        if wanted && !self.peers[index].joined {
            self.ask(now, index);
        }
    }

    // ---- joining

    /// Counts that numbers are made for the press of Join. `false`: it was too often, and the joining is over.
    fn may_try(&mut self, now: Millis, index: usize) -> bool {
        let (handle, who) = (self.peers[index].handle, self.peers[index].who());
        let Some(press) = self.wanted.get_mut(&who.id) else {
            return true;
        };
        press.tries += 1;
        if press.tries <= TRIES_PER_PRESS {
            return true;
        }
        self.wanted.remove(&who.id);
        self.last_word(now, handle, &Talk::No(Refused::NoAnswer), Gone::Left);
        self.events.push(SessionEvent::NotJoined(who, Refused::NoAnswer));
        false
    }

    /// "May I join?" to a computer that has greeted.
    fn ask(&mut self, now: Millis, index: usize) {
        if self.peers[index].numbers != Numbers::None || !self.may_try(now, index) {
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
        for list in [&mut self.declined, &mut self.tries] {
            list.retain(|(_, at)| now.saturating_sub(*at) < DECLINED_MS);
        }
        let (wanted, known) = (self.wanted.contains_key(&id), self.group_of(&id).is_some());
        let of_strangers = self.tries.iter().filter(|(t, _)| self.group_of(t).is_none()).count();
        let of_this_one = self.tries.iter().filter(|(t, _)| *t == id).count();
        let too_often = !wanted && (of_this_one >= MAX_TRIES || (!known && of_strangers >= MAX_TRIES));
        let refusal = if self.declined.iter().any(|(d, _)| *d == id) || too_often {
            Some(Refused::Declined)
        } else if self.peers.iter().any(|p| p.id != id && !p.joined && p.asked_at.is_some()) || self.peers.iter().filter(|p| p.joined).count() >= MAX_MEMBERS {
            Some(Refused::Busy)
        } else {
            None
        };
        let number = refusal.is_none().then(|| new_number(self.entropy.as_mut()).ok()).flatten();
        let Some(number) = number else {
            self.last_word(now, handle, &Talk::No(refusal.unwrap_or(Refused::Busy)), Gone::Left);
            return;
        };
        if !self.may_try(now, index) {
            return;
        }
        if !wanted {
            // counted before the number is given: with it the asker knows the digits, and may go before anybody sees them
            self.tries.push((id, now));
        }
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
        if self.peers[index].mine.is_none() && self.group_of(&id) == Some(TrustGroup::Collaborator) && self.knows(&self.peers[index].who()) {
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
            self.last_word(now, handle, &Talk::No(Refused::Tampered), Gone::Left);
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
        let run = self.peers[index].greeting.as_ref().map_or(0, |g| g.run);
        self.consent.insert(who.id.clone(), (group, run));
        self.tries.retain(|(id, _)| *id != who.id);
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
        let name = name_of(who, group);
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
                let origin = if i == 0 { self.origin } else { mark_of(&self.id) };
                ScreenCard { id: h.id, role: h.role, file: h.file.clone(), page: h.page, pages: h.pages, hold, origin }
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

    /// The page `screen` of `id` shows is shown here, unless it came from here.
    fn go_after(&mut self, id: &str, screen: ScreenId, whoever_moved: bool) {
        let card = self.peers.iter().find(|p| p.id == id && p.joined).and_then(|p| p.screens.iter().find(|c| c.id == screen)).cloned();
        let own = mark_of(&self.id);
        if let Some(card) = card.filter(|c| (whoever_moved || c.origin != own) && !c.file.is_empty()) {
            self.show(card.file, card.page, card.origin);
        }
    }

    fn show(&mut self, file: String, page: u32, origin: u64) {
        let Some(here) = self.here.first() else {
            return;
        };
        if here.file == file && here.page == page {
            self.events.push(SessionEvent::Stay);
            return;
        }
        let screen = here.id;
        self.shown = Some(Shown { file: file.clone(), page, at: self.now, origin });
        self.events.push(SessionEvent::Show { screen, file, page });
    }

    fn on_claim(&mut self, now: Millis, index: usize, screen: ScreenId) {
        let (id, group) = (self.peers[index].id.clone(), self.peers[index].mine.unwrap_or(TrustGroup::Collaborator));
        if !self.here.iter().any(|h| h.id == screen) {
            self.send_to(now, &id, &Talk::Claimed { screen, granted: false });
            return;
        }
        for list in [&mut self.claims_refused, &mut self.claims_asked] {
            list.retain(|(_, at)| now.saturating_sub(*at) < CLAIM_AGAIN_MS);
        }
        let asked = self.claims_asked.iter().filter(|(p, _)| *p == id).count();
        if group == TrustGroup::Collaborator && (asked >= MAX_CLAIMS || self.claims_refused.iter().any(|(p, _)| *p == id)) {
            // told no a moment ago, or he asks and lets go and asks: the person is not asked again and again
            self.send_to(now, &id, &Talk::Claimed { screen, granted: false });
            return;
        }
        match self.claims.claim(screen, &id, group) {
            Claim::Granted { from, waited } => {
                if let Some(from) = from {
                    self.send_to(now, &from, &Talk::TakenBack { screen });
                }
                if let Some(waited) = waited {
                    self.send_to(now, &waited, &Talk::Claimed { screen, granted: false });
                }
                // one direction at a time
                if matches!(&self.lead, Lead::Asked { id: led, .. } | Lead::Held { id: led, .. } if *led == id) {
                    self.release(now);
                }
                self.following = None;
                self.send_to(now, &id, &Talk::Claimed { screen, granted: true });
                self.offer_places();
            }
            Claim::Asked => self.claims_asked.push((id, now)),
            Claim::Busy => {
                self.send_to(now, &id, &Talk::Claimed { screen, granted: false });
            }
        }
        self.events.push(SessionEvent::Changed);
    }

    /// Whether the computer has not moved a screen here as often as it may in this second; this move is counted.
    fn is_in_time(&mut self, now: Millis, index: usize) -> bool {
        let orders = &mut self.peers[index].orders;
        orders.retain(|at| now.saturating_sub(*at) < 1_000);
        if orders.len() >= ORDERS_PER_SECOND {
            return false;
        }
        orders.push(now);
        true
    }

    fn on_show(&mut self, now: Millis, index: usize, screen: ScreenId, file: String, page: u32) {
        let id = self.peers[index].id.clone();
        if !self.claims.may_drive(screen, &id) {
            let name = self.peers[index].who().computer;
            self.events.push(SessionEvent::Diagnostic(format!("{name} may not show a page on {screen}: it does not hold it")));
            return;
        }
        if !self.is_in_time(now, index) {
            return;
        }
        if self.here.first().is_some_and(|h| h.id == screen) {
            self.show(file, page, mark_of(&id));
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
        self.tick_gifts(now);
        let (over, open): (Vec<_>, Vec<_>) = std::mem::take(&mut self.closing).into_iter().partition(|(_, until)| now >= *until);
        self.closing = open;
        for (handle, _) in over {
            self.link.disconnect(handle);
        }
        for id in self.wanted.iter().filter(|(_, press)| now.saturating_sub(press.at) > JOIN_DIAL_MS).map(|(id, _)| id.clone()).collect::<Vec<_>>() {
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
                self.last_word(now, handle, &Talk::No(Refused::NoAnswer), Gone::Left);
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

/// The name a computer is kept under: an own one by its name, another person's by his and its.
fn name_of(who: &Who, group: TrustGroup) -> String {
    if who.user.is_empty() || group == TrustGroup::MyDevices {
        who.computer.clone()
    } else {
        format!("{} ({})", who.user, who.computer)
    }
}

/// A number for this run (0 when the system gives no random bytes: no yes is good for it then).
fn new_run(entropy: &mut dyn Entropy) -> u64 {
    new_number(entropy).map_or(0, |n| n.iter().take(8).fold(0, |run, byte| (run << 8) | u64::from(*byte)))
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
