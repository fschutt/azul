//! The loop of `azproxy serve`: look at the place, switch to a newer verified version, wait, again. The
//! place file, the key and the drive link are read again on every look, so `azproxy connect` takes effect
//! without a restart. Whatever goes wrong becomes a line in `state/status.txt`; the live version keeps
//! answering.
//!
//! A look at a place that cannot be reached is followed by a longer wait: `poll-seconds`, then twice that, doubling
//! up to `backoff-seconds`, and `poll-seconds` again after the first look that works. A file that `azproxy deploy`
//! (or `accept`) put in place is taken at once: the loop notices that `state/current` names another version.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use azdrive_cli::upload::Opener;
use azul_storage::Transport;

use crate::{
    certs::Keeper,
    clock::Clock,
    drive,
    follow::LinkSyncer,
    limits::Limits,
    place::{Place, Source},
    server::Shared,
    site::Site,
    status::{State, Status},
    store::{
        served::{self, OldSite},
        Store,
    },
    sync::{Pass, Syncer},
};

/// A site whose bodies were evicted gets them back when a visitor asked for it within this time.
pub const REFILL_HIT_SECONDS: u64 = 300;

/// See [`Runner::stamp`].
type Stamp = (Option<std::ffi::OsString>, Option<std::time::SystemTime>, usize, Option<std::time::SystemTime>, (bool, u64), [Option<std::time::SystemTime>; 2]);

/// What a look needs besides the store.
pub struct Runner<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    pub opener: &'a dyn Opener,
    /// How a public link is asked.
    pub transport: &'a dyn Transport,
    pub shared: &'a Shared,
    /// The certificate to look at again with each look at the place; `None` when HTTPS is not set up.
    pub keeper: Option<&'a Keeper>,
    /// The proxy-wide memory pool, when run under `azproxy serve`.
    pub memory: Option<&'a crate::memory::MemoryPool>,
}

impl Runner<'_> {
    fn load_site(&self, dir: &std::path::Path) -> Result<Site, azdrive_cli::tools::exit::Failure> {
        if let Some(pool) = self.memory {
            let host = self.store.site_name().unwrap_or_default();
            let sizes = crate::memory::measure_version_memory(dir);
            let pinned = self.shared.is_pinned();
            let budget = pool.budget_for_site(&host, pinned, sizes, self.limits);
            // Two versions of a pinned site that do not fit its budget together: the one that is live gives its bodies up first, and its
            // files come from the disk for the moment that the new one takes to load.
            if pinned && budget < sizes.1.saturating_add(self.shared.memory_usage().1) {
                self.shared.release_bodies();
            }
            Site::load_with_budget(dir, budget)
        } else {
            Site::load_with(dir, Some(self.limits))
        }
    }

    fn note_memory(&self) {
        if let Some(pool) = self.memory {
            pool.refresh_from_shared();
        }
    }

    /// Loads the bodies of the live version again when they are not in memory and may be: the site was pinned just now, or its bodies
    /// were evicted, visitors ask for it, and the pool has room without taking from another site. Returns whether it did.
    pub fn refill(&self, now: u64) -> bool {
        let Some(pool) = self.memory else { return false };
        let Some(live) = self.shared.get().filter(|_| self.shared.picture().split.is_none()) else { return false };
        let pinned = self.shared.is_pinned();
        let asked_for = now.saturating_sub(self.shared.last_hit()) <= REFILL_HIT_SECONDS;
        if !pinned && (live.pinned_bytes() > 0 || !asked_for) {
            return false;
        }
        let sizes = crate::memory::measure_version_memory(live.dir());
        if sizes.1 <= live.pinned_bytes() {
            return false;
        }
        let host = self.store.site_name().unwrap_or_default();
        let budget = if pinned { pool.budget_for_site(&host, true, sizes, self.limits) } else { pool.free_room(&host).min(self.limits.pin_bytes(sizes.0)) };
        // A version that does not fit whole gets what it has now, or nothing: it would be read again at every look.
        if budget < sizes.1 && (live.pinned_bytes() > 0 || !pinned) {
            return false;
        }
        let Ok(site) = Site::load_with_budget(live.dir(), budget) else { return false };
        let taken = self.shared.refill(site);
        self.note_memory();
        taken
    }

    fn idle(&self, now: u64, state: State, note: String) -> Pass {
        let live = self.shared.get();
        let status = Status { checked: now, state, version: live.as_ref().map_or(0, |site| site.version), root: live.as_ref().map(|site| site.root), note };
        let _ = status.save(self.store);
        Pass { status, switched: None }
    }

    /// Takes the version `state/current` names when it is not the live one: a file that `azproxy accept` put in place.
    fn take_current(&self, now: u64) {
        let Ok(Some(dir)) = self.store.current() else { return };
        let live = self.shared.get();
        if live.as_ref().is_some_and(|site| site.dir().file_name() == dir.file_name()) {
            return;
        }
        // The owner holds it back and the one before it is not there: the site waits, it does not show this one.
        if crate::serve::is_held_back(self.store, &dir) {
            return;
        }
        // A version that is held back until its pages are made is loaded already.
        let held = self.shared.kept.next().map(|(next, _)| next).filter(|next| next.dir().file_name() == dir.file_name());
        if let Some(site) = held.or_else(|| self.load_site(&dir).ok().map(Arc::new)) {
            if !self.may_go_live(&site) {
                return;
            }
            let status = Status { checked: now, state: State::Serving, version: site.version, root: Some(site.root), note: format!("version {} is live (put in place by push)", site.version) };
            let _ = status.save(self.store);
            self.shared.set_arc(site);
            self.note_memory();
        }
    }

    /// Whether a version may go live now, or is held back until its pages are made ([`crate::kept::deploy`]).
    fn may_go_live(&self, site: &Arc<Site>) -> bool {
        self.shared.kept.may_go_live(site, self.shared.get().as_ref(), crate::runner_says::has_runner(self.store), false)
    }

    /// A version that is held back goes live because `state/current` or the plan names it. When neither does any more (the rollout was taken
    /// back or out), nobody would ever ask for it again, and the site would wait for it and look at no other: it is let go.
    fn let_go_of_unnamed(&self) {
        let Some((next, _)) = self.shared.kept.next() else { return };
        // The plan first: whoever takes a rollout out of it has written `state/current` before. A plan that cannot be read may name it.
        let planned = crate::plan::Plan::load(self.store).ok().is_none_or(|plan| plan.rollout.is_some_and(|rollout| if rollout.percent == 100 { rollout.new == next.root } else { rollout.old == Some(next.root) }));
        let current = self.current_name().as_deref() == next.dir().file_name();
        if !current && !planned {
            self.shared.kept.let_go(&next.root);
        }
    }

    /// One look. A version that went live is handed to the listener. A live version whose signed end has passed is told in the status
    /// whatever the look found, so a place that keeps answering "not modified" does not hide it.
    #[must_use]
    pub fn step(&self, now: u64) -> Pass {
        let pass = self.look(now);
        // drop: without the file only a tab that is open over the next start of the proxy goes on with the files of the live version
        let _ = crate::webclient::before::keep(self.store, &self.shared.desk.before());
        self.mark_expired(pass, now)
    }

    /// The status of a pass, as `expired` when the live version names an end in its signed text and `now` is past it.
    fn mark_expired(&self, mut pass: Pass, now: u64) -> Pass {
        let Some(live) = self.shared.get() else { return pass };
        let Some(end) = live.until().filter(|end| now >= *end) else { return pass };
        let last = std::mem::take(&mut pass.status.note);
        pass.status = Status { checked: now, state: State::Expired, version: live.version, root: Some(live.root), note: expired_note(live.version, end, now, &last) };
        let _ = pass.status.save(self.store);
        pass
    }

    /// The look of a copy of before: nothing new comes to it. The place that the owner gave the site in the network of now is looked at instead, so that its first
    /// version comes to the folder of now; the look at the folders sees it there ([`crate::serve::Fleet::scan`]).
    fn look_for_the_new(&self, old: &OldSite, now: u64) -> Pass {
        let answers = |state, what: &str| self.idle(now, state, format!("the copy of the network from before answers{what}"));
        let Some(site) = old.site_of_now().filter(|site| site.root().is_dir()) else { return answers(State::Serving, "") };
        let said = match self.store_place_of(&site) {
            Ok(place) => self.follow_place(&site, &place, now, crate::serve::load_current(&site, self.limits, &mut |_| {}).as_ref()).map(|pass| pass.status.note).unwrap_or_else(|why| why),
            Err(why) => why,
        };
        let waits = served::waits(&site.proxy(), old.host(), old).map_or(said.clone(), |waits| format!("{}: {said}", waits.words(old.host())));
        // drop: `azproxy status` shows the last one, and the next look writes it again
        let _ = Status { checked: now, state: State::Waiting, version: 0, root: None, note: waits.clone() }.save(&site);
        answers(State::Serving, &format!("; the site of now: {waits}"))
    }

    fn store_place_of(&self, site: &Store) -> Result<Place, String> {
        site.place().map_err(|failure| failure.message)
    }

    /// Asks a place for a newer version than `current` and keeps it in `store`. A place that cannot be opened is a sentence.
    fn follow_place(&self, store: &Store, place: &Place, now: u64, current: Option<&Site>) -> Result<Pass, String> {
        if let Source::Url(_) = place.source {
            return Ok(LinkSyncer { store, place, transport: self.transport, limits: self.limits }.pass(now, current));
        }
        let opened = drive::open(place, store, now, self.opener).map_err(|failure| failure.message)?;
        Ok(Syncer { store, place, drive: opened.drive(), limits: self.limits }.pass(now, current))
    }

    fn look(&self, now: u64) -> Pass {
        if let Some(old) = self.shared.of_before() {
            self.take_current(now);
            let _ = self.take_plan();
            return self.look_for_the_new(old, now);
        }
        self.take_current(now);
        // The plan of the site (a rollout, a preview): what it needs is on the disk or it waits; the note is for `run`.
        let _ = self.take_plan();
        self.let_go_of_unnamed();
        let current = self.shared.get();
        if let Some((next, stage)) = self.shared.kept.next() {
            // One step after the other: the place is looked at again when this version is live.
            let how = match stage {
                crate::kept::deploy::Stage::Renders { done, of } if of > 0 => format!("{done} of {of} pages are made"),
                _ => "its app starts".to_string(),
            };
            return self.idle(now, State::Serving, format!("version {} is made ready and goes live when its pages are there: {how}", next.version));
        }
        let place = match self.store.place() {
            Ok(place) => place,
            Err(failure) if failure.code == "not-connected" && current.is_some() => return self.idle(now, State::Serving, "no place is followed; the version that was pushed answers".to_string()),
            Err(failure) => return self.idle(now, State::Waiting, failure.message),
        };
        let pass = match self.follow_place(self.store, &place, now, current.as_deref()) {
            Ok(pass) => pass,
            Err(why) => return self.idle(now, State::Down, why),
        };
        if let Some(site) = pass.switched.clone().map(Arc::new).filter(|site| self.may_go_live(site)) {
            self.shared.set_arc(site);
            self.note_memory();
        }
        pass
    }

    /// Applies the plan of the site: the picture of a rollout and the previews, and, at 0 or 100 percent, the live version
    /// ([`crate::serve::take_plan`]). Gives a sentence while something waits.
    #[must_use]
    pub fn take_plan(&self) -> Option<String> {
        let note = crate::serve::take_plan(self.store, self.limits, self.shared, self.memory);
        self.note_memory();
        note
    }

    /// What a change of the plan or of the versions on the disk looks like: the live version, the date of the plan file, the number
    /// of decoded versions, the date of the certificate file and whether the site is pinned. The wait between two looks ends when it changes.
    fn stamp(&self) -> Stamp {
        let planned = std::fs::metadata(self.store.plan_file()).and_then(|meta| meta.modified()).ok();
        // A certificate that was put in place (by `cert`, or by the loop of ACME) is taken at once, like a version that was pushed.
        let certificate = std::fs::metadata(self.store.bundle_file()).and_then(|meta| meta.modified()).ok();
        // The owner's word to the browsers is for the moment when something is broken.
        let switch = std::fs::metadata(crate::webclient::switch::file_of(self.store)).and_then(|meta| meta.modified()).ok();
        // The previews of the deploy keys: open within a second of the upload, and closed within one of the stop of the key.
        let previews = std::fs::metadata(crate::deploykey::take::previews_file(self.store)).and_then(|meta| meta.modified()).ok();
        (self.current_name(), planned, self.store.versions().len(), certificate, (self.shared.is_pinned(), self.shared.kept.steps().wrapping_add(self.shared.nudges())), [switch, previews])
    }

    /// The seconds to wait after `failures` looks in a row that could not reach the place.
    #[must_use]
    pub fn wait_seconds(&self, failures: u32) -> u64 {
        self.limits.wait_seconds(failures)
    }

    fn current_name(&self) -> Option<std::ffi::OsString> {
        self.store.current().ok().flatten().and_then(|dir| dir.file_name().map(std::ffi::OsString::from))
    }

    /// Whether the files of the copy of before are being copied for the site of now ([`crate::takeover`]).
    fn takes_over(&self, log: &mut dyn FnMut(&str)) -> bool {
        self.shared.of_before().is_some_and(|old| crate::takeover::look(old, log) == crate::takeover::Copy::UnderWay)
    }

    /// Looks until `stop` is set, `poll-seconds` apart, and says on `log` when what a look found changes.
    pub fn run(&self, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        let mut last: Option<(State, u64, String)> = None;
        let mut last_plan: Option<String> = None;
        let mut failures = 0u32;
        let mut round = 0u64;
        let mut app_note = String::new();
        let mut relay = crate::relay::service::Service::default();
        let mut outside = crate::outside::Service::default();
        let mut refresh = crate::refresh::Refresh::default();
        let mut functions = crate::functions::service::Service::default();
        let mut mark = crate::app::runner_mark(self.store.base_root());
        // A site that is new, or that was not loaded when the ports opened ([`crate::serve::load_first`]).
        // A version that this program has a fault with must not keep the loop below from the next one.
        let wall = azlin_contain::Wall::new();
        if let Err(fault) = wall.hold(|| crate::serve::load_first(self.store, self.limits, self.shared, self.memory, log)) {
            log(&format!("a fault of this program at {} ended the loading of the version that is here; a newer one is looked for", crate::fault::place(&fault)));
        }
        self.note_memory();
        // The version this server answers with, for `azproxy accept` to wait on ([`crate::serving`]).
        let mut serving = crate::serving::Holder::take(self.store);
        let mut tell = |shared: &Shared| {
            if let Some(holder) = serving.as_mut() {
                holder.tell(crate::serving::Gives::of(shared));
            }
        };
        // Its app may need a while: that is written before anybody reads that the version is live.
        let mut begun = None;
        crate::app::begins(self.store, self.shared, clock(), &mut begun);
        tell(self.shared);
        let mut repeated = 0u32;
        while !stop.load(Ordering::SeqCst) {
            // The folder was moved away (`azproxy site remove`): the scan of the folders ends this loop within a second. A look would write
            // the status, and with it make the folder again: the site would stay for ever, with nothing in it.
            if !self.store.root().is_dir() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            let before = self.stamp();
            // The deploy keys are the ones of the network of now, and a copy of before takes no upload.
            if self.shared.of_before().is_none() {
                for line in crate::deploykey::take::settle(self.store, self.limits, clock()) {
                    log(&line);
                }
            }
            let planned = wall.hold(|| self.take_plan()).unwrap_or_else(|fault| Some(format!("a fault of this program at {}: the plan of this site is not taken", crate::fault::place(&fault))));
            if planned != last_plan {
                if let Some(note) = &planned {
                    log(note);
                }
                last_plan = planned;
            }
            let pass = self.step(clock());
            crate::app::begins(self.store, self.shared, clock(), &mut begun);
            tell(self.shared);
            let _ = self.refill(clock());
            refresh.look(self.store.root(), self.shared, log);
            relay.look(self.store, self.shared, crate::app::runner_group(self.store), clock(), log);
            outside.look(self.store, self.shared, crate::app::runner_group(self.store), clock(), log);
            let copies = self.takes_over(log);
            let mut hurry = crate::app::sync(self.store, self.shared, clock(), &mut app_note, log) || copies;
            let mut hurry_functions = functions.look(self.store, self.shared, clock(), log);
            if let Some(keeper) = self.keeper {
                if let (_, Some(line)) = keeper.look(self.store, self.limits, clock()) {
                    log(&line);
                }
            }
            let now = (pass.status.state, pass.status.version, pass.status.note.clone());
            if last.as_ref() != Some(&now) {
                log(&format!("{}: version {}: {}", pass.status.state.word(), pass.status.version, pass.status.note));
                last = Some(now);
            }
            failures = if pass.status.state == State::Down { failures.saturating_add(1) } else { 0 };
            let named = self.stamp();
            // Something came while the look was on (a push, a plan, a pin): the look may have passed it by, so it is made again at once,
            // and not after the wait. A look that changes these itself ends after three.
            if named != before && repeated < 3 {
                repeated += 1;
                continue;
            }
            repeated = 0;
            round = round.wrapping_add(1);
            for tick in 0..self.limits.wait_spread(failures, crate::limits::seed_of(self.store.root(), round)).saturating_mul(10) {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
                // A file that was pushed, a new record of the plan, a version that arrived: taken at once (a tenth of a second later,
                // which `azproxy accept` waits for).
                if self.stamp() != named {
                    break;
                }
                if tick % 10 == 9 {
                    for note in self.shared.kept.take_notes() {
                        log(&note);
                    }
                    // A new password or another database is taken within a second, and the app starts again with it.
                    let app = self.shared.relay().and_then(|relay| relay.app().map(azrun::plan::RelayLink::id));
                    refresh.look(self.store.root(), self.shared, log);
                    relay.look(self.store, self.shared, crate::app::runner_group(self.store), clock(), log);
                    hurry |= app != self.shared.relay().and_then(|relay| relay.app().map(azrun::plan::RelayLink::id));
                    if self.shared.kept.is_overdue() {
                        break;
                    }
                    // A runner that started again knows no version: it is told at once, and not at the end of the wait.
                    let now_there = crate::app::runner_mark(self.store.base_root());
                    if now_there.is_some() && now_there != mark {
                        mark = now_there;
                        hurry = true;
                        hurry_functions = true;
                    }
                    // A version that the runner is starting is looked at once a second, so that it is live when it is ready and not at
                    // the end of the wait.
                    if hurry {
                        // The doors know which version still answers: a preview gets its own as soon as the live one is ready.
                        outside.look(self.store, self.shared, crate::app::runner_group(self.store), clock(), log);
                        let copies = self.takes_over(log);
                        hurry = crate::app::sync(self.store, self.shared, clock(), &mut app_note, log) || copies;
                    }
                    if hurry_functions || self.shared.functions().is_some_and(|functions| functions.take_lost()) {
                        hurry_functions = functions.look(self.store, self.shared, clock(), log);
                    }
                }
            }
        }
    }
}

/// The sentence for a live version whose signed end has passed: which version, when it ended, what to do, and what the look found.
#[must_use]
pub fn expired_note(version: u64, end: u64, now: u64, last: &str) -> String {
    format!(
        "version {version} is live and its signed end passed {} ({}): the place has no newer file, and the owner signs the page again with azproxy deploy; the last look: {last}",
        crate::commands::ago(now, end),
        crate::http::http_date(end)
    )
}

/// A stop flag for a run in a thread.
#[must_use]
pub fn stop_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[cfg(test)]
#[path = "runner_test.rs"]
mod tests;
