//! The state and the messages of the Visitors and Load screens (`ws_numbers_ui`): which time is shown, whether the servers are shown apart, and
//! the last answer for each site and time. They are screens of one site, so the site that is picked and the jobs are those of [`crate::ws_site`].

use std::collections::BTreeMap;

use azworkspace_core::{
    site_numbers::{
        tally::{count::names, View},
        COLUMNS, RANGES,
    },
    words::Words,
};

use crate::ws_monitor::Export;

/// The days that are shown first.
const FIRST: u32 = 30;
/// The answers that are kept: a year of a site is some hundred kilobytes.
const MOST_KEPT: usize = 12;

/// What is exported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum File {
    Rows,
    Pages,
    Sites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NumbersAct {
    /// Shows the last days, this many.
    Range(u32),
    /// Shows the servers apart, or together again.
    Apart,
    /// Asks the servers now.
    Look,
    Export(File),
}

#[derive(Clone, Debug)]
pub(crate) struct NumbersUi {
    pub(crate) days: u32,
    pub(crate) apart: bool,
    /// The last answer for each site and time.
    views: BTreeMap<(String, u32), View>,
    /// When each was asked last, answered or not.
    asked: BTreeMap<(String, u32), u64>,
    pub(crate) problem: BTreeMap<String, Words>,
}

impl Default for NumbersUi {
    fn default() -> NumbersUi {
        NumbersUi { days: FIRST, apart: false, views: BTreeMap::new(), asked: BTreeMap::new(), problem: BTreeMap::new() }
    }
}

impl NumbersUi {
    /// What is shown for a site.
    pub(crate) fn shown(&self, host: &str) -> Option<&View> {
        self.views.get(&(host.to_string(), self.days))
    }

    /// Whether the numbers of a site are old.
    pub(crate) fn is_due(&self, host: &str, now: u64) -> bool {
        self.asked.get(&(host.to_string(), self.days)).is_none_or(|at| now.saturating_sub(*at) >= crate::ws_site::LOOK_EVERY)
    }

    /// Chooses a time. A time that no button has is left alone.
    pub(crate) fn range(&mut self, days: u32) {
        if RANGES.contains(&days) {
            self.days = days;
        }
    }

    /// The servers are asked at `now`: the days they are asked for.
    pub(crate) fn ask(&mut self, host: &str, now: u64) -> u32 {
        self.asked.insert((host.to_string(), self.days), now);
        self.days
    }

    /// The servers answered at `now`, or did not.
    pub(crate) fn answered(&mut self, host: &str, days: u32, now: u64) {
        self.asked.insert((host.to_string(), days), now);
    }

    /// Takes an answer. A failure leaves the last numbers, with the reason over them.
    pub(crate) fn take(&mut self, host: String, days: u32, result: Result<View, Words>) {
        match result {
            Ok(view) => {
                self.problem.remove(&host);
                self.views.insert((host, days), view);
                while self.views.len() > MOST_KEPT {
                    let oldest = self.views.keys().min_by_key(|key| self.asked.get(*key).copied().unwrap_or(0)).cloned();
                    let Some(oldest) = oldest else { break };
                    self.views.remove(&oldest);
                    self.asked.remove(&oldest);
                }
            }
            Err(words) => {
                self.problem.insert(host, words);
            }
        }
    }

    /// The file of what is shown.
    pub(crate) fn export(&self, host: &str, file: File) -> Option<Export> {
        let view = self.shown(host)?;
        let (text, word) = match file {
            File::Rows => (view.csv(&COLUMNS), "numbers"),
            File::Pages => (view.names_csv(names::PATHS, "page"), "pages"),
            File::Sites => (view.names_csv(names::REFERRERS, "site"), "sites"),
        };
        Some(Export { title: "azworkspace-graphs-export-csv", text, file: format!("{host}-{word}-{}d.csv", self.days), note: None })
    }
}

#[cfg(test)]
#[path = "ws_numbers_test.rs"]
mod ws_numbers_test;
