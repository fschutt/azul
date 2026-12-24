//! The way back without a person: while a share of the visitors gets a new version, the proxy compares how often the two versions
//! fail. When the new one fails clearly more often, everybody gets the old one again, and a file says why.
//!
//! [`decide`] is the whole decision, a function of two pairs of numbers and the settings of the site (`[deploy] go_back`,
//! `go_back_requests`, `go_back_percent` in `sdt.toml`). The numbers are those of the last ten minutes, and not from before the share was
//! set. Visitors are counted and not requests: how many of them saw the version fail. A failure is an answer with a status of 500 or more, not
//! one that a visitor made by breaking a request off, and not one of an app that is starting ([`crate::traffic`]). So one visitor with a
//! thousand requests weighs as much as one with a single request, on both sides. An address that is on both versions counts for neither, so
//! a site behind a proxy that hides its visitors behind a few addresses has no way back by itself. Each server of a network decides from its
//! own visitors.
//!
//! Two limits. An app that is too busy to answer counts as a failure: at a large share the new version has most of the load, and a version
//! that is slower than the old one looks the same. And at a share over 50 percent, addresses with several people behind them are found on
//! the new version alone more often than on the old one alone; they send more requests, so more of them have met a failure. A site with
//! tens of thousands of visitors in ten minutes, of whose requests one in a hundred fails on both versions, can lose a healthy version so.
//!
//! The question is asked every five seconds for as long as the share is on, some ten thousand times a day. So chance must be very
//! unlikely to answer it ([`CHANCE`]), or it would take back every healthy version in the end.
//!
//! The share goes to 0, as if the owner had said it; the new version stays on the server. The next share that the owner sets counts again.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    sitemeta::GoBack,
    text::{hex, unhex},
};
use serde_json::{json, Value};

use crate::{plan::Plan, store::Store, strict::Lines, traffic::Crowd};
#[cfg(feature = "server")]
use {
    crate::{rollout::Picture, serve::SiteRun, status::MemoryStatus},
    azdrive_cli::tools::perm,
};

pub const BACK_HEADER: &str = "azproxy-rolledback 1";
/// A failure that fewer visitors than this saw is never a reason.
const FEWEST_VISITORS: u64 = 5;
/// How likely it may be that two versions that fail alike look as different as these two do, for one look: one in a million.
const CHANCE: f64 = 1e-6;
/// Over this many failures the chance is not summed up one by one any more.
const MOST_SUMMED: u64 = 20_000;

/// What to do with the new version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Too few visitors to say anything.
    Wait,
    /// It does not fail more often.
    Stay,
    /// It fails more often: everybody gets the old version.
    Back,
}

/// How likely it is that at least `mine` of `all` visitors with a failure are on the version that has the share `part` of the visitors, when both fail
/// alike: the tail of the binomial distribution. It is exact for small numbers, where a rule of thumb with standard deviations is not.
fn chance_of(mine: u64, all: u64, part: f64) -> f64 {
    if mine == 0 || part >= 1.0 {
        return 1.0;
    }
    if part <= 0.0 {
        return 0.0;
    }
    if all > MOST_SUMMED {
        // So many failures: the normal curve is close, and five deviations are far beyond one in a million.
        let (mean, spread) = (all as f64 * part, (all as f64 * part * (1.0 - part)).sqrt());
        return if mine as f64 > mean + 5.0 * spread { 0.0 } else { 1.0 };
    }
    // The first term as a logarithm, then each next one from the one before.
    let mut log = 0.0f64;
    for step in 0..mine {
        log += ((all - step) as f64).ln() - ((step + 1) as f64).ln();
    }
    log += mine as f64 * part.ln() + (all - mine) as f64 * (1.0 - part).ln();
    let (mut term, mut sum) = (log.exp(), 0.0f64);
    for hit in mine..=all {
        sum += term;
        term *= (all - hit) as f64 / (hit + 1) as f64 * part / (1.0 - part);
    }
    sum.min(1.0)
}

/// Compares the new version, which has answered `requests` requests, with the old one.
#[must_use]
pub fn decide(rule: &GoBack, requests: u64, new: Crowd, old: Crowd) -> Verdict {
    if !rule.on {
        return Verdict::Stay;
    }
    let fails_all = new.visitors >= FEWEST_VISITORS && new.failed == new.visitors;
    if requests < rule.requests && !fails_all {
        return Verdict::Wait;
    }
    let rate = |crowd: Crowd| crowd.failed as f64 / crowd.visitors.max(1) as f64;
    if new.failed < FEWEST_VISITORS || rate(new) - rate(old) <= f64::from(rule.percent) / 100.0 {
        return Verdict::Stay;
    }
    let part = new.visitors as f64 / (new.visitors + old.visitors) as f64;
    if chance_of(new.failed, new.failed + old.failed, part) < CHANCE {
        Verdict::Back
    } else {
        Verdict::Wait
    }
}

/// One version in the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub root: [u8; 32],
    pub version: u64,
    pub crowd: Crowd,
}

/// Why and when a version was taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    pub at: u64,
    /// When the owner issued the share that was ended.
    pub issued: u64,
    pub new: Side,
    pub old: Side,
}

/// `4.0%`: the visitors of 100 who saw a failure.
fn share(crowd: Crowd) -> String {
    let tenths = crowd.failed.saturating_mul(1_000).checked_div(crowd.visitors).unwrap_or(0);
    format!("{}.{}%", tenths / 10, tenths % 10)
}

impl Back {
    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "version {} failed for {} of {} visitors, version {} for {} of {}: everyone gets version {} again",
            self.new.version,
            share(self.new.crowd),
            self.new.crowd.visitors,
            self.old.version,
            share(self.old.crowd),
            self.old.crowd.visitors,
            self.old.version
        )
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let side = |side: &Side| format!("{} {} {} {}", hex(&side.root), side.version, side.crowd.visitors, side.crowd.failed);
        format!("{BACK_HEADER}\nat {}\nissued {}\nnew {}\nold {}\n", self.at, self.issued, side(&self.new), side(&self.old))
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not one of these.
    pub fn parse(text: &str) -> Result<Back, Failure> {
        let mut lines = Lines::new("the note of the way back", text, BACK_HEADER)?;
        let bad = || Failure::config("file-line", "the note of the way back has a value that is not what its line holds");
        let at = lines.line("at")?.parse().map_err(|_| bad())?;
        let issued = lines.line("issued")?.parse().map_err(|_| bad())?;
        let side = |text: &str| -> Option<Side> {
            let mut parts = text.split(' ');
            let root = unhex::<32>(parts.next()?)?;
            let mut number = || parts.next()?.parse::<u64>().ok();
            Some(Side { root, version: number()?, crowd: Crowd { visitors: number()?, failed: number()? } })
        };
        let new = side(lines.line("new")?).ok_or_else(bad)?;
        let old = side(lines.line("old")?).ok_or_else(bad)?;
        lines.end()?;
        Ok(Back { at, issued, new, old })
    }

    /// The note of a site, while it is still so: the plan holds the same share, at 0 percent. The next share of the owner ends it.
    #[must_use]
    pub fn load(store: &Store, plan: &Plan) -> Option<Back> {
        let rollout = plan.rollout.as_ref().filter(|rollout| rollout.percent == 0)?;
        let back = Back::parse(&Store::read_text(&store.back_file()).ok()?).ok()?;
        (back.new.root == rollout.new && back.issued == rollout.issued).then_some(back)
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let side = |side: &Side| json!({ "version": side.version, "visitors": side.crowd.visitors, "failed": side.crowd.failed });
        json!({ "at": self.at, "new": side(&self.new), "old": side(&self.old) })
    }
}

/// Every five seconds, for one site: its counters go into the day, and a version that fails is taken back.
///
/// # Errors
///
/// An IO failure (74) when the numbers of the day cannot be written; the version was judged all the same.
#[cfg(feature = "server")]
pub fn tick(run: &SiteRun, memory: &MemoryStatus, now: u64, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    // The site was taken away in this very second: the numbers would make its folder again, and it would go on being served.
    if !run.store.root().is_dir() {
        return Ok(());
    }
    let bytes = memory.sites.iter().find(|site| site.host == run.host).map_or(0, |site| site.index_bytes + site.body_bytes + site.app_cache_bytes);
    run.shared.traffic.sample(now, bytes);
    match look(run, now) {
        Ok(None) => {}
        Ok(Some(back)) => {
            log(&format!("{}: {}", run.host, back.sentence()));
            let (name, more) = (back.new.version.to_string(), back.sentence());
            crate::changes::note_or_say(run.store.proxy_root(), now, &crate::changes::Change { who: "azproxy", what: crate::changes::what::WENT_BACK, site: &run.host, name: &name, more: &more });
        }
        Err(failure) => log(&format!("{}: the new version fails and everyone gets the old one, until the proxy starts again: that could not be written ({})", run.host, failure.message)),
    }
    let asked = run.shared.kept.save_most_asked(&run.store.asked_file(), now);
    run.shared.traffic.save(&run.store, now).and(asked)
}

/// Judges the share that is on, and ends it when the new version fails more often.
///
/// # Errors
///
/// An IO failure (74), or (78) for a plan file that is damaged. The visitors get the old version all the same: a disk that is full must
/// not keep a version that fails.
#[cfg(feature = "server")]
pub fn look(run: &SiteRun, now: u64) -> Result<Option<Back>, Failure> {
    let picture = run.shared.picture();
    let (Some(split), Some(rollout)) = (&picture.split, &picture.plan.rollout) else { return Ok(None) };
    let rule = split.new.meta.as_ref().map_or_else(GoBack::default, |meta| meta.deploy.go_back);
    let crowds = run.shared.traffic.crowds(split.new.version, split.old.version);
    let side = |site: &crate::site::Site, crowd| Side { root: site.root, version: site.version, crowd };
    let (new, old) = (side(&split.new, crowds.0), side(&split.old, crowds.1));
    let requests = run.shared.traffic.window(split.new.version, rollout.issued, now).requests;
    if decide(&rule, requests, new.crowd, old.crowd) != Verdict::Back {
        return Ok(None);
    }
    let back = Back { at: now, issued: rollout.issued, new, old };
    // The note first: a share at 0 percent with no reason would look like the owner's.
    let written = perm::write_file(&run.store.back_file(), back.to_text().as_bytes(), 0o600, true).and_then(|()| {
        Plan::update(&run.store, |plan| {
            // The owner may have said something else in this very second.
            Ok(match plan.rollout.as_mut().filter(|now| now.new == back.new.root && now.issued == back.issued && (1..100).contains(&now.percent)) {
                Some(rollout) => {
                    rollout.percent = 0;
                    true
                }
                None => false,
            })
        })
    });
    match written {
        Ok(ended) => Ok(ended.then_some(back)),
        Err(failure) => {
            // The picture has the plan of the disk and no split: it stays so until the plan changes, or the proxy starts again.
            run.shared.set_picture(Picture { split: None, ..(*picture).clone() });
            run.shared.traffic.judge_nobody();
            Err(failure)
        }
    }
}

#[cfg(test)]
#[path = "autoback_test.rs"]
mod tests;
