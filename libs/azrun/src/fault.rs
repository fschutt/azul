//! A panic in the work for one visitor or one site: it costs that work, and the log says where the program has the fault. A panic anywhere else ends
//! the program ([`azlin_contain::others_end_the_program`]), and what is above it starts it again. The proxy (libs/azproxy) uses this too.

use std::{
    collections::BTreeMap,
    fmt::Display,
    io::Write as _,
    sync::{Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azlin_contain::{Fault, Wall};

/// From here on a panic outside of every wall ends the program `name`. Called first thing in `main` of a program that keeps running.
pub fn others_end(name: &str) {
    azlin_contain::others_end_the_program();
    // The release profile of the workspace aborts, and then no wall holds. The scripts that build the programs for servers look for this sentence.
    #[cfg(all(panic = "abort", not(debug_assertions)))]
    {
        // drop: nobody reads the log, and the program works all the same
        let _ = writeln!(std::io::stderr(), "{name}: this build ends as a whole at a fault in one request: build it with CARGO_PROFILE_RELEASE_PANIC=unwind");
    }
    #[cfg(not(all(panic = "abort", not(debug_assertions))))]
    let _ = name;
}

/// Does `work` of the program `name`, or says what was lost: `one connection`.
pub fn hold(name: &str, wall: &Wall, lost: impl Display, work: impl FnOnce()) {
    if let Err(fault) = wall.hold(work) {
        say(name, &lost, &fault);
    }
}

/// Does `work` until it returns by itself or `is_over` says that nobody needs it any more. For the threads that work for everybody: after a fault the
/// work begins anew, after a pause that grows while the faults come one after the other. What the work shares with others is behind locks whose holders
/// go on after a fault; what it had for itself it makes anew.
pub fn again(name: &str, lost: impl Display, is_over: &dyn Fn() -> bool, work: &mut dyn FnMut()) {
    let wall = Wall::new();
    let mut faults = 0usize;
    while !is_over() {
        let began = Instant::now();
        let Err(fault) = wall.hold(&mut *work) else { return };
        // The first one after a while costs no time.
        if began.elapsed() >= azlin_service_parent::QUIET {
            faults = 0;
        }
        let pause = azlin_service_parent::PAUSES[faults.min(azlin_service_parent::PAUSES.len() - 1)];
        faults += 1;
        say(name, &format_args!("{lost} for {} s", pause.as_secs()), &fault);
        let until = Instant::now() + pause;
        while Instant::now() < until && !is_over() {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Says it when the system gave no thread for `lost`: who starts one and goes on without it leaves a trace of what does not happen now.
pub fn begun(name: &str, lost: impl Display, spawned: std::io::Result<thread::JoinHandle<()>>) {
    if let Err(error) = spawned {
        // drop: not `eprintln!`, which panics when nobody reads the standard error any more
        let _ = writeln!(std::io::stderr(), "{name}: the system gave no thread for {lost}, which does not happen now: {error}");
    }
}

/// The line for the log. Of a fault that comes again and again only the first ones are said, and later how many there were ([`Limit`]).
pub fn say(name: &str, lost: &dyn Display, fault: &Fault) {
    // One log for the whole program, as there is one standard error.
    static LIMIT: Limit = Limit::new();
    let place = place(fault);
    let Some(unsaid) = LIMIT.next(&place, Instant::now()) else { return };
    let more = if unsaid == 0 { String::new() } else { format!(" ({unsaid} more at this place were not said)") };
    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
    let _ = writeln!(std::io::stderr(), "{name}: a fault of this program ended {lost}, and nothing else: {place}{more}");
}

/// The lines about one place in [`SPAN`].
const MOST_SAID: u32 = 5;
const SPAN: Duration = Duration::from_secs(600);
/// The places that are counted: a program has few, and what is over them is counted as one.
const MOST_PLACES: usize = 256;

struct Said {
    since: Instant,
    lines: u32,
    unsaid: u64,
}

/// Keeps a fault that one visitor can make at will from filling the disk with lines: [`MOST_SAID`] for each place in [`SPAN`].
pub(crate) struct Limit(Mutex<BTreeMap<String, Said>>);

impl Limit {
    pub(crate) const fn new() -> Limit {
        Limit(Mutex::new(BTreeMap::new()))
    }

    /// Whether a line about `place` is said now, and how many were not said since the last one.
    pub(crate) fn next(&self, place: &str, now: Instant) -> Option<u64> {
        let mut places = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let place = if places.len() >= MOST_PLACES && !places.contains_key(place) { "" } else { place };
        let said = places.entry(place.to_string()).or_insert(Said { since: now, lines: 0, unsaid: 0 });
        if now.saturating_duration_since(said.since) >= SPAN {
            (said.since, said.lines) = (now, 0);
        }
        if said.lines >= MOST_SAID {
            said.unsaid += 1;
            return None;
        }
        said.lines += 1;
        Some(std::mem::take(&mut said.unsaid))
    }
}

/// Where the fault is: `server.rs:120`.
#[must_use]
pub fn place(fault: &Fault) -> String {
    match fault {
        Fault::Panicked(place) => place.clone(),
        Fault::Declined | Fault::Full | Fault::NoThread => fault.to_string(),
    }
}

#[cfg(test)]
#[path = "fault_test.rs"]
mod tests;
