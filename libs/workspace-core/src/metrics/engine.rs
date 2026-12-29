//! The engine: what the app holds while it runs. The history (one store, kept in a ring file when
//! the app has a folder for it), the alerts, the rules, and the gaps of the last look.
//!
//! The engine has no clock and no thread. The app (or a test) hands it the time and what the
//! sources gave: [`Engine::record`] for a look, [`Engine::backfill`] for what a server's own timer
//! wrote while the app was closed, [`Engine::judge`] for the alerts. The saved part of the alerts
//! goes back to the workspace file with [`Engine::save_into`].

use std::{collections::BTreeMap, path::Path};

use azlin_metrics::{journal::Journal, query, store::Store, Answer, Limits, Query, Refusal, Time};

use crate::{
    metrics::{
        alerts::{self, AlertState, Event, Incident, Places, Rule, Speech},
        saved::Monitor,
        source::{Collected, Gap},
        source_server::{self, Backfill, Fetched, Sampler},
    },
    ssh::{SshTransport, Target},
    words::Outcome,
};

/// The most refusals the engine keeps to show (one of each kind is enough to say what happened).
pub const NOTES_MAX: usize = 16;

/// What the app holds of the monitor.
pub struct Engine {
    journal: Option<Journal>,
    loose: Store,
    pub rules: Vec<Rule>,
    pub alerts: AlertState,
    /// What stands on which server, for what the numbers do not say (a website).
    pub places: Places,
    /// The gaps of the newest look at the sources.
    pub gaps: Vec<Gap>,
    /// The gaps of the servers' own history timers (by server id).
    pub sampler_gaps: BTreeMap<String, Gap>,
    /// What each server's history timer is doing, as far as it was asked (by server id).
    pub samplers: BTreeMap<String, Sampler>,
    /// What the store cut or refused, one of each kind.
    pub notes: Vec<Refusal>,
    /// When the sources were looked at last (0: never).
    pub looked_at: Time,
    /// The newest time read from each server's timer.
    pub read_until: BTreeMap<String, Time>,
}

impl Engine {
    /// An engine whose history lives only in memory. The tiers come from the settings; the names of
    /// a tier that was brought into its bounds are in the second part.
    #[must_use]
    pub fn in_memory(monitor: &Monitor) -> (Engine, Vec<&'static str>) {
        let (retention, bounded) = monitor.settings.retention();
        let engine = Engine {
            journal: None,
            loose: Store::new(Limits::default(), retention),
            rules: monitor.rules(),
            alerts: monitor.alerts.clone(),
            places: Places::default(),
            gaps: Vec::new(),
            sampler_gaps: BTreeMap::new(),
            samplers: BTreeMap::new(),
            notes: Vec::new(),
            looked_at: 0,
            read_until: BTreeMap::new(),
        };
        (engine, bounded)
    }

    /// An engine whose history is kept in the ring file `path`. A file that is not fit is put aside
    /// and the history starts again (the refusal says so in `notes`). A file written by a newer
    /// version is left alone and the engine keeps its history in memory only.
    #[must_use]
    pub fn open(path: &Path, monitor: &Monitor) -> Engine {
        let (mut engine, _) = Engine::in_memory(monitor);
        let (retention, _) = monitor.settings.retention();
        match Journal::open(path, &Limits::default(), retention) {
            Ok((journal, notes)) => {
                engine.journal = Some(journal);
                for note in notes {
                    engine.note(note);
                }
            }
            Err(refusal) => engine.note(refusal),
        }
        engine
    }

    fn note(&mut self, refusal: Refusal) {
        if self.notes.len() < NOTES_MAX && !self.notes.iter().any(|n| n.code() == refusal.code()) {
            self.notes.push(refusal);
        }
    }

    /// The history.
    #[must_use]
    pub fn store(&self) -> &Store {
        self.journal.as_ref().map_or(&self.loose, |j| &j.store)
    }

    fn store_mut(&mut self) -> &mut Store {
        match &mut self.journal {
            Some(journal) => &mut journal.store,
            None => &mut self.loose,
        }
    }

    /// Whether the history is kept in a file.
    #[must_use]
    pub fn is_kept(&self) -> bool {
        self.journal.is_some()
    }

    /// Takes a look at the sources into the history, at `now`. The gaps of the look replace those of
    /// the one before.
    pub fn record(&mut self, collected: Collected, now: Time) {
        self.record_from(collected, now, &[]);
    }

    /// The same for a look at some of the sources (`looked`, by id): the gaps of the others stay as
    /// they were. An empty `looked` is a look at all of them.
    pub fn record_from(&mut self, collected: Collected, now: Time, looked: &[String]) {
        let Collected { samples, gaps } = collected;
        let refused = match &mut self.journal {
            Some(journal) => journal.record(now, &samples),
            None => {
                self.loose.set_clock(now);
                samples.iter().filter_map(|s| self.loose.push(&s.key, s.kind, now, s.value).err()).collect()
            }
        };
        for refusal in refused {
            self.note(refusal);
        }
        if looked.is_empty() {
            self.gaps = gaps;
        } else {
            self.gaps.retain(|g| !looked.contains(&g.source));
            self.gaps.extend(gaps);
        }
        self.looked_at = now;
        self.keep_tidy(now);
    }

    /// Folds what is old into the tiers above it, and writes a snapshot of the file when one is due.
    pub fn keep_tidy(&mut self, now: Time) {
        let failed = match &mut self.journal {
            Some(journal) => {
                if journal.compaction_due(now) {
                    journal.compact(now).err()
                } else {
                    None
                }
            }
            None => {
                if self.loose.needs_compaction(now) {
                    self.loose.compact(now);
                }
                None
            }
        };
        if let Some(refusal) = failed {
            self.note(refusal);
        }
    }

    /// Reads what the timer of `server` wrote since the last time this engine read it.
    ///
    /// # Errors
    ///
    /// The server could not be reached.
    pub fn backfill(&mut self, ssh: &dyn SshTransport, target: &Target, server: &str, now: Time) -> Outcome<Backfill> {
        let fetched = source_server::fetch(ssh, target, server, self.since(server), now)?;
        Ok(self.absorb(server, &fetched, now))
    }

    /// Where the next read of the timer of `server` starts.
    #[must_use]
    pub fn since(&self, server: &str) -> Time {
        self.read_until.get(server).copied().unwrap_or(0)
    }

    /// Puts what a worker fetched from the timer of `server` into the history, and notes whether the
    /// timer is alive.
    pub fn absorb(&mut self, server: &str, fetched: &Fetched, now: Time) -> Backfill {
        let since = self.since(server);
        let report = source_server::absorb(self.store_mut(), server, fetched, now);
        if report.ahead > 0 {
            self.note(Refusal::InFuture);
        }
        if report.newest > since {
            self.read_until.insert(server.to_string(), report.newest);
        }
        match report.sampler {
            Some(state) => self.set_sampler(server, state),
            None => {
                // the dump was readable: the timer wrote it. It may have stopped since: the newest line
                // it ever gave us (now or in an earlier read) is not recent
                let newest = report.newest.max(since);
                let is_recent = now.saturating_sub(newest) <= crate::metrics::alerts::STALE_AFTER;
                self.set_sampler(server, match (is_recent, report.ahead, newest) {
                    (true, _, _) => Sampler::Ok,
                    // some lines were left out because of their time, and what is left is old
                    (false, 1.., _) => Sampler::ClockAhead,
                    // it has written nothing yet
                    (false, 0, 0) => Sampler::Ok,
                    (false, 0, _) => Sampler::Stale,
                });
            }
        }
        report
    }

    /// Asks the server whether its timer is alive.
    ///
    /// # Errors
    ///
    /// The server could not be reached.
    pub fn check_sampler(&mut self, ssh: &dyn SshTransport, target: &Target, server: &str, now: Time) -> Outcome<Sampler> {
        let state = source_server::check(ssh, target, now)?;
        self.set_sampler(server, state);
        Ok(state)
    }

    /// Notes what the history timer of `server` is doing (a worker asked it).
    pub fn note_sampler(&mut self, server: &str, state: Sampler) {
        self.set_sampler(server, state);
    }

    fn set_sampler(&mut self, server: &str, state: Sampler) {
        self.samplers.insert(server.to_string(), state);
        match source_server::sampler_gap(server, state) {
            Some(gap) => {
                self.sampler_gaps.insert(server.to_string(), gap);
            }
            None => {
                self.sampler_gaps.remove(server);
            }
        }
    }

    /// Every gap: those of the sources, then those of the timers.
    #[must_use]
    pub fn all_gaps(&self) -> Vec<&Gap> {
        self.gaps.iter().chain(self.sampler_gaps.values()).collect()
    }

    /// Judges the alerts at `now`. What changed is returned: the app tells the user of what wants it.
    pub fn judge(&mut self, now: Time) -> Vec<Event> {
        let (next, events) = alerts::evaluate(self.store(), &self.rules, &self.places, &self.alerts, now);
        self.alerts = next;
        events
    }

    /// What is wrong now and not silenced, one line for each cause.
    #[must_use]
    pub fn incidents(&self, now: Time, speech: Speech<'_>) -> Vec<Incident> {
        alerts::incidents(&self.alerts, &self.rules, &self.places, now, speech)
    }

    /// Runs a query against the history.
    #[must_use]
    pub fn answer(&self, query: &Query, now: Time) -> Answer {
        query::run(self.store(), query, now)
    }

    /// Takes the rules from the workspace file again (the user changed one), with the alerts and silences that are left of them.
    pub fn set_rules(&mut self, monitor: &Monitor) {
        self.rules = monitor.rules();
        self.alerts = monitor.alerts.clone();
    }

    /// Puts what the file keeps of the alerts back into `monitor`.
    pub fn save_into(&self, monitor: &mut Monitor) {
        monitor.alerts = self.alerts.clone();
    }
}
