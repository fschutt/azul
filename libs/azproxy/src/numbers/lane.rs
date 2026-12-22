//! The counters the workers add to: a set for each worker, on cache lines of its own. A worker takes the lock of its own set and nobody
//! else's; once a second one thread empties them all.

use std::{
    collections::HashMap,
    hash::{BuildHasher, Hash, Hasher, RandomState},
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed},
        Arc, Mutex,
    },
};

use azlin_metrics::tally::{
    count::{self, times, Id},
    hist::{band, Hist, BANDS},
    sketch::{Mark, Sketch, REGISTERS},
    top::FACES,
};

use super::{
    held,
    key::SiteKey,
    people::{self, Face},
    Done, Made, CROWDS, TIMES,
};

/// The most sets.
const MOST_LANES: usize = 16;
/// The ids that have a counter are under this number.
const SLOTS: usize = 24;
/// The names one set holds until it is emptied; a name that finds no room is left out for this second.
const MOST_NAMES: usize = 256;
/// The visitors whose hash one set remembers for up to a minute, so that it is not made for each of their requests.
const REMEMBERED: usize = 64;

/// How often a name came in this second, and from whom.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub count: u64,
    pub faces: Vec<u32>,
}

/// What one set holds behind its lock.
#[derive(Debug, Default)]
struct Notes {
    key: Option<Arc<SiteKey>>,
    paths: HashMap<String, Seen>,
    referrers: HashMap<String, Seen>,
    /// The last visitors, each at the place its own hash gives: a hash with a random key of this set, not the address.
    known: Vec<Option<(u64, Face)>>,
}

/// The counters of one worker.
#[derive(Debug)]
#[repr(align(128))]
pub struct Lane {
    counts: [AtomicU64; SLOTS],
    times: [[AtomicU64; BANDS]; TIMES.len()],
    /// Whether anything was added since the last time: a quiet set is not walked through.
    is_used: AtomicBool,
    state: RandomState,
    notes: Mutex<Notes>,
}

fn note(names: &mut HashMap<String, Seen>, name: String, face: Option<Face>) {
    if names.len() >= MOST_NAMES && !names.contains_key(&name) {
        return;
    }
    let seen = names.entry(name).or_default();
    seen.count += 1;
    if let Some(face) = face.filter(|face| seen.faces.len() < FACES && !seen.faces.contains(&face.tag)) {
        seen.faces.push(face.tag);
    }
}

impl Lane {
    fn new() -> Lane {
        Lane { counts: std::array::from_fn(|_| AtomicU64::new(0)), times: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))), is_used: AtomicBool::new(false), state: RandomState::new(), notes: Mutex::default() }
    }

    pub fn add(&self, id: Id, more: u64) {
        if let Some(slot) = self.counts.get(usize::from(id)) {
            slot.fetch_add(more, Relaxed);
            self.is_used.store(true, Relaxed);
        }
    }

    pub fn time(&self, id: u8, micros: u64) {
        if let Some(at) = TIMES.iter().position(|have| *have == id) {
            self.times[at][band(micros)].fetch_add(1, Relaxed);
            self.is_used.store(true, Relaxed);
        }
    }

    /// The visitor of a request, from the last ones or made anew.
    fn face(&self, notes: &mut Notes, address: IpAddr, agent: &str) -> Option<Face> {
        let mut hasher = self.state.build_hasher();
        address.hash(&mut hasher);
        agent.hash(&mut hasher);
        let short = hasher.finish();
        let place = usize::try_from(short % REMEMBERED as u64).unwrap_or(0);
        if let Some(Some((have, face))) = notes.known.get(place) {
            if *have == short {
                return Some(*face);
            }
        }
        let face = people::face(notes.key.as_deref()?, address, agent)?;
        notes.known.resize(REMEMBERED, None);
        notes.known[place] = Some((short, face));
        Some(face)
    }
}

/// The registers of the visitors of a day. All workers read them; one is written only when it grows, which after the first visitors is rare.
#[derive(Debug)]
pub struct Registers(Box<[AtomicU8]>);

impl Registers {
    fn new() -> Registers {
        Registers((0..REGISTERS).map(|_| AtomicU8::new(0)).collect())
    }

    fn raise(&self, mark: Mark) {
        if let Some(slot) = self.0.get(usize::from(mark.register)) {
            if slot.load(Relaxed) < mark.height {
                slot.fetch_max(mark.height, Relaxed);
            }
        }
    }

    pub fn raise_all(&self, sketch: &Sketch) {
        for (slot, height) in self.0.iter().zip(sketch.registers()) {
            slot.fetch_max(*height, Relaxed);
        }
    }

    #[must_use]
    pub fn sketch(&self) -> Sketch {
        let mut out = Sketch::default();
        for (register, slot) in (0u16..).zip(self.0.iter()) {
            out.raise(Mark { register, height: slot.load(Relaxed) });
        }
        out
    }
}

/// What was counted since the last time.
#[derive(Debug, Default)]
pub struct Drained {
    pub counts: Vec<(Id, u64)>,
    pub times: Vec<(u8, Hist)>,
    pub paths: Vec<(String, Seen)>,
    pub referrers: Vec<(String, Seen)>,
}

/// All sets of a site, and its registers.
#[derive(Debug)]
pub struct Counting {
    lanes: Box<[Lane]>,
    crowds: [Registers; CROWDS.len()],
}

impl Counting {
    #[must_use]
    pub fn new(workers: usize) -> Counting {
        let lanes = workers.clamp(1, MOST_LANES).next_power_of_two();
        Counting { lanes: (0..lanes).map(|_| Lane::new()).collect(), crowds: std::array::from_fn(|_| Registers::new()) }
    }

    #[must_use]
    pub fn lane(&self, number: usize) -> &Lane {
        &self.lanes[number % self.lanes.len()]
    }

    /// Gives every set the key of the day, and lets the visitors of the old one go.
    pub fn set_key(&self, key: Option<&Arc<SiteKey>>) {
        for lane in &self.lanes {
            let mut notes = held(&lane.notes);
            notes.key = key.cloned();
            notes.known.clear();
        }
    }

    /// Lets go what the sets remember of the last visitors.
    pub fn forget(&self) {
        for lane in &self.lanes {
            held(&lane.notes).known.clear();
        }
    }

    pub fn clear(&self) {
        for slot in self.crowds.iter().flat_map(|registers| registers.0.iter()) {
            slot.store(0, Relaxed);
        }
    }

    /// The registers, each with the kind of its visitors.
    pub fn crowds(&self) -> impl Iterator<Item = (u8, &Registers)> {
        CROWDS.into_iter().zip(&self.crowds)
    }

    /// Counts the end of a request.
    pub fn count(&self, lane: usize, done: &Done<'_>) {
        let lane = self.lane(lane);
        lane.add(count::REQUESTS, 1);
        lane.add(count::BYTES, done.bytes);
        lane.add(
            match done.status {
                0..=299 => count::ANSWERED,
                300..=399 => count::REDIRECTED,
                400..=499 => count::REFUSED,
                _ => count::ERRORS,
            },
            1,
        );
        lane.add(
            match done.made {
                Made::Before => count::FROM_MEMORY,
                Made::Server => count::RENDERED,
                Made::Browser => count::IN_BROWSER,
            },
            1,
        );
        lane.time(times::ANSWER, done.micros);
        let is_page = people::is_page(done.get, done.status, done.kind, done.path);
        // Before the lock: a worker that has this set too does not wait for a path that somebody made long.
        let (path, referrer) = if is_page { (people::page_name(done.path), people::came_from(done.referrer, done.host)) } else { (None, None) };
        let mut notes = held(&lane.notes);
        let face = done.address.and_then(|address| lane.face(&mut notes, address, done.agent));
        let robot = face.map_or_else(|| people::is_robot_of(done.agent), |face| face.robot);
        if let Some(face) = face {
            self.crowds[usize::from(robot)].raise(face.mark);
        }
        if robot {
            lane.add(count::ROBOT_REQUESTS, 1);
        } else if is_page {
            lane.add(count::PAGES, 1);
            if let Some(name) = path {
                note(&mut notes.paths, name, face);
            }
            if let Some(name) = referrer {
                note(&mut notes.referrers, name, face);
            }
        }
    }

    /// Empties the sets.
    #[must_use]
    pub fn drain(&self) -> Drained {
        let mut out = Drained::default();
        let mut counts = [0u64; SLOTS];
        let mut times: [Hist; TIMES.len()] = Default::default();
        for lane in self.lanes.iter().filter(|lane| lane.is_used.swap(false, Relaxed)) {
            for (sum, slot) in counts.iter_mut().zip(&lane.counts) {
                *sum = sum.saturating_add(slot.swap(0, Relaxed));
            }
            for (sum, bands) in times.iter_mut().zip(&lane.times) {
                for (sum, slot) in sum.0.iter_mut().zip(bands) {
                    *sum = sum.saturating_add(slot.swap(0, Relaxed));
                }
            }
            let mut notes = held(&lane.notes);
            out.paths.extend(std::mem::take(&mut notes.paths));
            out.referrers.extend(std::mem::take(&mut notes.referrers));
        }
        out.counts = (0u16..).zip(counts).filter(|(_, count)| *count > 0).collect();
        out.times = TIMES.into_iter().zip(times).filter(|(_, hist)| !hist.is_empty()).collect();
        out
    }
}

/// A number for a thread that is no worker with a number of its own: threads that run at the same time mostly get different ones.
#[must_use]
pub fn lane_here() -> usize {
    // The same hash in every thread and call: only the id of the thread differs.
    let mut hasher = std::hash::DefaultHasher::new();
    std::thread::current().id().hash(&mut hasher);
    usize::try_from(hasher.finish() >> 32).unwrap_or(0)
}

#[cfg(test)]
#[path = "lane_test.rs"]
mod tests;
