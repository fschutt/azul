//! The connections of a site to its database: how many there are, and who gets one.
//!
//! The app uses one for each of its processes that is at work. So it is given as many as it asks for, and nobody has to set a number; one that nobody
//! needs rests for a while and ends. Two limits stand above that: the word of the owner (`pool_max`), and what the database takes. A small database
//! takes 20 or 30 from everybody together: it is asked for its number, the servers that run the app share it, and what it refuses is learned.
//!
//! What a page waits for goes first. Pages wait in one line, in the order in which they came. What is done in the background, asking ahead and asking the
//! kept answers again, gets a place only while nobody waits, has less than half of them ([`of_the_background`]), leaves [`SPARE`] of them free, and gives
//! way after each question ([`Places::is_wanted`]). Where there are only one or two it may have one.

use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::mysql::Login;

/// The most connections of a site, whatever its owner says.
pub(super) const MOST: usize = 64;
/// How many are opened at the same time: each costs a handshake at both sides, and one that is given back meanwhile saves it.
const OPENING_MOST: usize = 4;
/// The places that the background leaves for the pages that come.
const SPARE: usize = 2;
/// How many ask ahead at the same time for the persons who are signed in, and how many ask the kept answers again.
const AHEAD_MOST: usize = 4;
const REFRESH_MOST: usize = 4;
/// How many ask ahead at a TiDB: it takes hundreds from everybody, so there the background is beside the places of the app.
const AHEAD_AT_TIDB: usize = 14;
/// How long no new one is opened after the database refused one. For one more than it took then it is asked after this time too, and after each refusal
/// that follows only after twice as long, up to [`PAUSE_MOST`].
pub(super) const PAUSE: Duration = Duration::from_millis(250);
const PAUSE_MOST: Duration = Duration::from_secs(60);
/// How long after a refusal the background opens none, and after which time without another one the refusal is forgotten.
const SHORT: Duration = Duration::from_secs(60);
const LEARNED: Duration = Duration::from_secs(600);
/// How often one that waits looks whether these times are over.
const LOOK: Duration = Duration::from_millis(100);
/// How often the database is asked for its number.
const ASK_AGAIN: Duration = Duration::from_secs(3600);
/// The waits that are remembered, and for how long.
const WAITS_MOST: usize = 2048;
const WAITS_TIME: Duration = Duration::from_secs(600);
/// A wait that is worth a word about its reason.
const LONG_WAIT: Duration = Duration::from_millis(50);

/// What the proxy asks in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Background {
    /// What the page of a person is going to ask.
    Ahead,
    /// A kept answer, once more.
    Refresh,
}

/// A place that is taken, for as what it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// Somebody waited for it: the app, or the proxy for something that it has to know.
    Front,
    Behind(Background),
}

/// The place in the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    Last,
    /// For one that had its turn and got nothing: the connection had ended, or the database took none.
    First,
}

/// A database connection that rests.
pub(super) struct Resting<C> {
    pub(super) login: Login,
    /// The settings that were said to it, when it rests as it was: only questions were asked on it. None for one that is as after its login.
    pub(super) sets: Vec<String>,
    pub(super) conn: C,
    pub(super) since: Instant,
    pub(super) most: Duration,
}

/// A place, and what is in it.
pub(super) enum Given<C> {
    Rested(Resting<C>),
    /// A new connection is to be opened. There are as many as there may be: `instead` is the one that rested longest, which is made new or ends.
    Open { instead: Option<Resting<C>> },
}

/// How a connection came to a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opened {
    Dialled,
    /// One that rested was made new: the database took none more.
    Renewed,
}

/// What the database took when it refused one more.
#[derive(Clone, Copy, Debug)]
struct Refusal {
    most: usize,
    at: Instant,
    /// How long it is not asked for one more than that.
    pause: Duration,
}

/// How many of `limit` connections the background may have together: less than half, and one where there are only one or two.
fn of_the_background(limit: usize) -> usize {
    (limit.saturating_sub(1) / 2).max(1)
}

struct State<C> {
    resting: Vec<Resting<C>>,
    /// The places of the app and of the proxy for itself, of what asks ahead, and of what asks again.
    pages: usize,
    ahead: usize,
    refresh: usize,
    /// How many of these are being opened.
    opening: usize,
    /// Who waits, the first one first.
    line: VecDeque<u64>,
    next: u64,
    /// It is a TiDB, and its owner has set no number: the background has places of its own beside the ones of the app.
    takes_hundreds: bool,
    /// The number that the database says of itself, when that was asked, and among how many servers it is shared.
    says: Option<usize>,
    asked: Option<Instant>,
    servers: usize,
    refused: Option<Refusal>,
    /// When a page got its connection, how long it was in the line for it, and how long the opening of a new one took.
    waits: VecDeque<(Instant, Duration, Option<Duration>)>,
}

impl<C> State<C> {
    fn open(&self) -> usize {
        self.pages + self.ahead + self.refresh + self.resting.len()
    }

    /// The last refusal, while it says something about now: whoever had the other places may have left.
    fn learned(&self) -> Option<Refusal> {
        self.refused.filter(|refused| refused.at.elapsed() < LEARNED)
    }

    /// The database refused one a moment ago.
    fn is_short(&self) -> bool {
        self.refused.is_some_and(|refused| refused.at.elapsed() < SHORT)
    }

    /// The background has places of its own.
    fn is_beside(&self) -> bool {
        self.takes_hundreds && !self.is_short() && self.share().is_none_or(|share| share >= MOST + AHEAD_AT_TIDB + REFRESH_MOST)
    }

    /// What this server may have of the number that the database says: something is left for the owner, who looks at his database himself.
    fn share(&self) -> Option<usize> {
        self.says.map(|says| (says.saturating_sub((says / 8).max(SPARE)) / self.servers.max(1)).max(1))
    }

    fn fitting(&self, login: Login, sets: &[String]) -> Option<usize> {
        let fits = |one: &Resting<C>, sets: &[String]| one.login == login && one.sets == sets && one.since.elapsed() < one.most;
        self.resting.iter().rposition(|one| fits(one, sets)).or_else(|| self.resting.iter().rposition(|one| fits(one, &[])))
    }

    fn count(&mut self, place: Place) -> &mut usize {
        match place {
            Place::Front => &mut self.pages,
            Place::Behind(Background::Ahead) => &mut self.ahead,
            Place::Behind(Background::Refresh) => &mut self.refresh,
        }
    }
}

pub(super) struct Places<C> {
    /// The word of the owner.
    owner: usize,
    state: Mutex<State<C>>,
    changed: Condvar,
}

impl<C> Places<C> {
    pub(super) fn new(owner: usize) -> Places<C> {
        let state = State { resting: Vec::new(), pages: 0, ahead: 0, refresh: 0, opening: 0, line: VecDeque::new(), next: 0, takes_hundreds: false, says: None, asked: None, servers: 1, refused: None, waits: VecDeque::new() };
        Places { owner: owner.clamp(1, MOST), state: Mutex::new(state), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State<C>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many the owner and the database allow, as far as they say it.
    fn allowed(&self, state: &State<C>) -> usize {
        self.owner.min(state.share().unwrap_or(MOST))
    }

    /// How many the app may have at the same moment.
    fn most(&self, state: &State<C>) -> usize {
        self.allowed(state).min(state.learned().map_or(MOST, |refused| refused.most)).max(1)
    }

    /// Whether the database is asked for one more than it took when it refused one: somebody else may have left it since. One is tried at a time.
    fn may_try(&self, state: &State<C>, used: usize) -> bool {
        used < self.allowed(state) && state.opening == 0 && state.learned().is_some_and(|refused| refused.at.elapsed() >= refused.pause)
    }

    /// How many there may be with the ones that rest and the ones of the background.
    fn room(&self, state: &State<C>) -> usize {
        self.most(state) + if state.is_beside() { AHEAD_AT_TIDB + REFRESH_MOST } else { 0 }
    }

    /// Takes one that rests and fits, or the place for a new one; `None` when there is neither now.
    fn give(&self, state: &mut State<C>, place: Place, login: Login, sets: &[String]) -> Option<Given<C>> {
        let fits = state.fitting(login, sets);
        let given = if let Some(at) = fits {
            Given::Rested(state.resting.remove(at))
        } else {
            if state.opening >= OPENING_MOST || state.refused.is_some_and(|refused| refused.at.elapsed() < PAUSE) {
                return None;
            }
            state.opening += 1;
            let is_full = state.open() >= self.room(state) && !state.resting.is_empty();
            Given::Open { instead: is_full.then(|| state.resting.remove(0)) }
        };
        *state.count(place) += 1;
        Some(given)
    }

    /// Waits in the line until `until` for a connection; `None` when none was free in that time. A place that was given is given back with
    /// [`Places::leave`], and the opening of a new one ends with [`Places::opened`], [`Places::failed`] or [`Places::refused`].
    pub(super) fn wait(&self, login: Login, sets: &[String], until: Instant, turn: Turn) -> Option<Given<C>> {
        let mut state = self.lock();
        let ticket = state.next;
        state.next += 1;
        match turn {
            Turn::Last => state.line.push_back(ticket),
            Turn::First => state.line.push_front(ticket),
        }
        loop {
            if state.line.front() == Some(&ticket) {
                let beside = if state.is_beside() { 0 } else { state.ahead + state.refresh };
                let used = state.pages + beside;
                if used < self.most(&state) || self.may_try(&state, used) {
                    if let Some(given) = self.give(&mut state, Place::Front, login, sets) {
                        state.line.pop_front();
                        drop(state);
                        // The next one is the first now, and there may be more than one place.
                        self.changed.notify_all();
                        return Some(given);
                    }
                }
            }
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                state.line.retain(|one| *one != ticket);
                drop(state);
                self.changed.notify_all();
                return None;
            };
            state = self.changed.wait_timeout(state, left.min(LOOK)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// A connection for the background, when there is one that nobody waits for.
    pub(super) fn spare(&self, what: Background, login: Login, sets: &[String]) -> Option<Given<C>> {
        let mut state = self.lock();
        let (own, most) = match what {
            Background::Ahead if state.is_beside() => (state.ahead, AHEAD_AT_TIDB),
            Background::Ahead => (state.ahead, AHEAD_MOST),
            Background::Refresh => (state.refresh, REFRESH_MOST),
        };
        if own >= most {
            return None;
        }
        if !state.is_beside() {
            let limit = self.most(&state);
            let behind = state.ahead + state.refresh;
            if !state.line.is_empty() || behind >= of_the_background(limit) || state.pages + behind + 1 + SPARE.min(limit - 1) > limit {
                return None;
            }
        }
        // What a database that is short of places still takes is for the pages.
        if state.is_short() && state.fitting(login, sets).is_none() {
            return None;
        }
        self.give(&mut state, Place::Behind(what), login, sets)
    }

    /// Whether a page waits, so that the background has to give way.
    pub(super) fn is_wanted(&self) -> bool {
        let state = self.lock();
        !state.line.is_empty() && !state.is_beside()
    }

    /// How many ask ahead at most. One more would get no connection, and put the question that it took back too late for the others.
    pub(super) fn most_ahead(&self) -> usize {
        let state = self.lock();
        if state.is_beside() { AHEAD_AT_TIDB } else { AHEAD_MOST.min(of_the_background(self.most(&state))) }
    }

    /// A new connection is there.
    pub(super) fn opened(&self, how: Opened) {
        let mut state = self.lock();
        state.opening = state.opening.saturating_sub(1);
        let has = state.open().saturating_sub(state.opening);
        match (how, state.refused.as_mut()) {
            // It takes some again: the next one is tried as soon as somebody needs it.
            (Opened::Dialled, Some(refused)) => (refused.most, refused.pause) = (refused.most.max(has), PAUSE),
            (Opened::Renewed, Some(_)) | (Opened::Dialled | Opened::Renewed, None) => {}
        }
        drop(state);
        self.changed.notify_all();
    }

    /// A new connection could not be opened. Its place is still counted.
    pub(super) fn failed(&self) {
        let mut state = self.lock();
        state.opening = state.opening.saturating_sub(1);
        drop(state);
        self.changed.notify_all();
    }

    /// The database took no more: the number that it has taken is the most until it takes another one. The place of the one that it refused is still
    /// counted.
    pub(super) fn refused(&self) {
        let mut state = self.lock();
        let has = state.open().saturating_sub(state.opening).max(1);
        let pause = state.learned().map_or(PAUSE, |before| (before.pause * 2).min(PAUSE_MOST));
        state.refused = Some(Refusal { most: has, at: Instant::now(), pause });
        drop(state);
        self.failed();
    }

    /// Gives a place back.
    pub(super) fn leave(&self, place: Place) {
        let mut state = self.lock();
        let count = state.count(place);
        *count = count.saturating_sub(1);
        drop(state);
        self.changed.notify_all();
    }

    /// Keeps a connection for the next one. The place that it had is still counted.
    pub(super) fn rest(&self, one: Resting<C>) {
        let mut state = self.lock();
        if state.open() <= self.room(&state) {
            state.resting.push(one);
        }
    }

    /// Takes the ones out that rested too long.
    pub(super) fn old(&self) -> Vec<Resting<C>> {
        self.lock().resting.extract_if(.., |one| one.since.elapsed() >= one.most).collect()
    }

    /// Whether a connection is in use. One that is being opened is none yet.
    pub(super) fn has_any(&self) -> bool {
        let state = self.lock();
        state.pages + state.ahead + state.refresh > state.opening
    }

    #[cfg(test)]
    pub(super) fn resting(&self) -> usize {
        self.lock().resting.len()
    }

    pub(super) fn set_tidb(&self, is_tidb: bool) {
        self.lock().takes_hundreds = is_tidb && self.owner == MOST;
    }

    /// At how many servers the app may run at the same time.
    pub(super) fn set_servers(&self, servers: usize) {
        self.lock().servers = servers;
    }

    /// Whether it is time to ask the database for its number.
    pub(super) fn has_to_ask(&self) -> bool {
        self.lock().asked.is_none_or(|at| at.elapsed() >= ASK_AGAIN)
    }

    /// What the database says of itself: how many it takes from everybody, and how many from one user. 0 is no limit.
    pub(super) fn database_says(&self, all: u64, of_user: u64) {
        let says = [all, of_user].into_iter().filter(|most| *most > 0).min().map(|most| usize::try_from(most).unwrap_or(usize::MAX));
        let mut state = self.lock();
        (state.says, state.asked) = (says, Some(Instant::now()));
    }

    /// Notes how long a page was in the line, and how long the opening of its connection took.
    pub(super) fn waited(&self, in_line: Duration, opening: Option<Duration>) {
        let mut state = self.lock();
        if state.waits.len() >= WAITS_MOST {
            state.waits.pop_front();
        }
        state.waits.push_back((Instant::now(), in_line, opening));
    }

    /// How it stands, for a person; `None` while no page had a connection.
    pub(super) fn words(&self) -> Option<String> {
        let state = self.lock();
        let recent = || state.waits.iter().filter(|(at, _, _)| at.elapsed() < WAITS_TIME);
        let (typical, worst) = typical_and_worst(recent().map(|(_, in_line, _)| *in_line))?;
        let mut words = format!("connections to the database: {} open, a page waited {} for one (at most {})", state.open(), ms(typical), ms(worst));
        if let Some((typical, worst)) = typical_and_worst(recent().filter_map(|(_, _, opening)| *opening)) {
            words.push_str(&format!("; opening one took {} (at most {})", ms(typical), ms(worst)));
        }
        let most = self.most(&state);
        match state.learned() {
            Some(refused) if refused.most <= most => words.push_str(&format!("; the database refused more than {} from this server", refused.most)),
            Some(_) | None if worst < LONG_WAIT => {}
            Some(_) | None if most == self.owner && self.owner < MOST => words.push_str(&format!("; pool_max allows {most}")),
            Some(_) | None if state.share() == Some(most) => words.push_str(&format!("; {most} is the share of this server in what the database takes")),
            Some(_) | None => {}
        }
        Some(words)
    }
}

fn typical_and_worst(times: impl Iterator<Item = Duration>) -> Option<(Duration, Duration)> {
    let mut times: Vec<Duration> = times.collect();
    times.sort_unstable();
    Some((*times.get(times.len() / 2)?, *times.last()?))
}

fn ms(time: Duration) -> String {
    format!("{} ms", time.as_millis())
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
