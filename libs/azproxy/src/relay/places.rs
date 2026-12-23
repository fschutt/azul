//! The connections of a site to its database: how many there are, and who gets one.
//!
//! The app uses one for each of its processes that is at work. So it is given as many as it asks for, and nobody has to set a number; one that nobody
//! needs rests for a while and ends. Two limits stand above that: the word of the owner (`pool_max`), and what the database takes. A small database
//! takes 20 or 30 from everybody together: it is asked for its number, the servers that run the app share it, and what it refuses is learned.
//!
//! What a page waits for goes first. Pages wait in one line, in the order in which they came. What is done in the background, asking ahead and asking the
//! kept answers again, gets a place only while nobody waits, leaves [`SPARE`] of them free, and gives way after each question ([`Places::is_wanted`]).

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
/// How long no new one is opened after the database refused one, and after which time it is asked whether it takes one more than it did then.
const PAUSE: Duration = Duration::from_millis(250);
const TRY_MORE: Duration = Duration::from_secs(60);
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
    is_tidb: bool,
    /// The number that the database says of itself, when that was asked, and among how many servers it is shared.
    says: Option<usize>,
    asked: Option<Instant>,
    servers: usize,
    /// How many it had taken when it refused one, and when that was.
    refused: Option<(usize, Instant)>,
    /// When a page got its connection, how long it was in the line for it, and how long the opening of a new one took.
    waits: VecDeque<(Instant, Duration, Option<Duration>)>,
}

impl<C> State<C> {
    fn open(&self) -> usize {
        self.pages + self.ahead + self.refresh + self.resting.len()
    }

    /// The background has places of its own.
    fn is_beside(&self) -> bool {
        self.is_tidb && self.refused.is_none()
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
        let state = State { resting: Vec::new(), pages: 0, ahead: 0, refresh: 0, opening: 0, line: VecDeque::new(), next: 0, is_tidb: false, says: None, asked: None, servers: 1, refused: None, waits: VecDeque::new() };
        Places { owner: owner.clamp(1, MOST), state: Mutex::new(state), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State<C>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many the app may have at the same moment.
    fn most(&self, state: &State<C>) -> usize {
        self.owner.min(state.share().unwrap_or(MOST)).min(state.refused.map_or(MOST, |(most, _)| most)).max(1)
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
            if state.opening >= OPENING_MOST || state.refused.is_some_and(|(_, at)| at.elapsed() < PAUSE) {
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
                let is_full = state.pages + beside >= self.most(&state);
                // It took no more then. Others may have left it since.
                let may_try = is_full && state.pages + beside < self.owner && state.refused.is_some_and(|(most, at)| at.elapsed() >= TRY_MORE && state.pages + beside >= most);
                if let Some((most, at)) = state.refused.as_mut().filter(|_| may_try) {
                    (*most, *at) = (*most + 1, Instant::now().checked_sub(PAUSE).unwrap_or(*at));
                    continue;
                }
                if !is_full {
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
            if !state.line.is_empty() || state.pages + state.ahead + state.refresh + 1 + SPARE.min(limit - 1) > limit {
                return None;
            }
        }
        // A database that is short of places gives none of them to the background.
        if state.refused.is_some() && state.fitting(login, sets).is_none() {
            return None;
        }
        self.give(&mut state, Place::Behind(what), login, sets)
    }

    /// Whether a page waits, so that the background has to give way.
    pub(super) fn is_wanted(&self) -> bool {
        let state = self.lock();
        !state.line.is_empty() && !state.is_beside()
    }

    /// How many ask ahead at most.
    pub(super) fn most_ahead(&self) -> usize {
        if self.lock().is_beside() { AHEAD_AT_TIDB } else { AHEAD_MOST }
    }

    /// A new connection is there.
    pub(super) fn opened(&self) {
        let mut state = self.lock();
        state.opening = state.opening.saturating_sub(1);
        let has = state.open().saturating_sub(state.opening);
        if let Some((most, _)) = state.refused.as_mut() {
            // It was on its way while another one was refused.
            *most = has.max(*most);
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

    /// The database took no more: the number that it has taken is the most from now on. The place of the one that it refused is still counted.
    pub(super) fn refused(&self) {
        let mut state = self.lock();
        let has = state.open().saturating_sub(state.opening).max(1);
        state.refused = Some((has, Instant::now()));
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

    /// Whether the app or the proxy has a connection in use.
    pub(super) fn has_any(&self) -> bool {
        self.lock().pages > 0
    }

    pub(super) fn set_tidb(&self, is_tidb: bool) {
        self.lock().is_tidb = is_tidb;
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
        match state.refused {
            Some((refused, _)) if refused <= most => words.push_str(&format!("; the database refused more than {refused} from this server")),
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
