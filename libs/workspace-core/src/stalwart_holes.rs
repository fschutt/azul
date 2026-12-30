//! The known holes of the mail server: which versions have one, and which version closed it.
//!
//! The list is the one the project publishes (github.com/stalwartlabs/stalwart/security/advisories), as of 2026-12-30, for the 1.x
//! versions the app installs or updates. The signed list ([`crate::stalwart_approved`]) adds newer ones without a new app.

use crate::upgrade::Version;

/// How bad a hole is, in the words of the advisory. `low` and `medium` are one: the app only tells a serious hole from the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Lower,
    /// `high` or `critical`.
    Serious,
}

/// One hole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hole {
    /// The number of the advisory (`GHSA-qx64-f4gw-9jmj`).
    pub advisory: String,
    pub severity: Severity,
    /// The first version that has it; none: every version before `fixed_in`.
    pub since: Option<Version>,
    /// The first version without it.
    pub fixed_in: Version,
}

impl Hole {
    /// Whether `version` has the hole.
    #[must_use]
    pub fn is_in(&self, version: Version) -> bool {
        version < self.fixed_in && self.since.is_none_or(|since| version >= since)
    }
}

const fn v(major: u32, minor: u32, patch: u32) -> Version {
    Version { major, minor, patch }
}

use Severity::{Lower, Serious};

/// `(advisory, severity, first version with it, first version without it)`.
static KNOWN: [(&str, Severity, Option<Version>, Version); 32] = [
    ("GHSA-v5rf-93jj-pxw5", Serious, None, v(1, 4, 0)),
    ("GHSA-8qwj-m463-m5wj", Lower, Some(v(1, 2, 0)), v(1, 4, 0)),
    ("GHSA-qx64-f4gw-9jmj", Serious, None, v(1, 3, 2)),
    ("GHSA-6p4q-wf5r-75hf", Lower, Some(v(1, 0, 0)), v(1, 3, 2)),
    ("GHSA-jw6g-wvrf-4x5r", Lower, None, v(1, 3, 2)),
    ("GHSA-mp2x-c889-x2v7", Lower, None, v(1, 3, 2)),
    ("GHSA-j3p6-prch-jghw", Lower, None, v(1, 3, 2)),
    ("GHSA-m4r2-2mw2-rcfv", Serious, None, v(1, 3, 1)),
    ("GHSA-6v92-3hf7-wpfg", Serious, None, v(1, 3, 1)),
    ("GHSA-835h-7v8h-pvm5", Lower, Some(v(1, 3, 0)), v(1, 3, 1)),
    ("GHSA-gm3m-m78r-xcg4", Lower, Some(v(1, 0, 0)), v(1, 3, 1)),
    ("GHSA-m86w-pqvx-8hh4", Lower, None, v(1, 3, 1)),
    ("GHSA-gxwx-4rmh-4h2r", Lower, None, v(1, 3, 1)),
    ("GHSA-gc5x-8gpx-4ch5", Lower, None, v(1, 3, 1)),
    ("GHSA-8ph4-gxp2-47mm", Lower, None, v(1, 3, 0)),
    ("GHSA-wvr2-9rch-wjf5", Lower, None, v(1, 3, 0)),
    ("GHSA-qwhw-69fg-jr4w", Lower, None, v(1, 3, 0)),
    ("GHSA-whgm-9wf9-v2hh", Lower, None, v(1, 3, 0)),
    ("GHSA-j8q8-7gp2-3fvx", Lower, None, v(1, 3, 0)),
    ("GHSA-7r78-pcgj-5vvr", Lower, Some(v(1, 2, 0)), v(1, 3, 0)),
    ("GHSA-fvpc-cv79-87rc", Lower, Some(v(1, 2, 0)), v(1, 3, 0)),
    ("GHSA-38gc-j5wg-226f", Lower, None, v(1, 3, 0)),
    ("GHSA-9p88-m4rm-chmq", Lower, None, v(1, 3, 0)),
    ("GHSA-595p-p23g-vmww", Lower, None, v(1, 3, 0)),
    ("GHSA-qx7r-2j72-4q9f", Lower, None, v(1, 3, 0)),
    ("GHSA-ghcg-xp2h-7pw4", Lower, None, v(1, 3, 0)),
    ("GHSA-xw2w-jwmw-v6g9", Serious, None, v(1, 2, 4)),
    ("GHSA-6rmc-9q5j-vxj3", Serious, None, v(1, 2, 4)),
    ("GHSA-7hw7-gq2q-796x", Serious, None, v(1, 2, 3)),
    ("GHSA-3v65-6jq9-v3hw", Serious, Some(v(1, 0, 0)), v(1, 2, 3)),
    ("GHSA-ggp6-9qpj-58hf", Lower, None, v(1, 2, 3)),
    ("GHSA-hf56-fq2g-v9r2", Lower, None, v(1, 2, 3)),
];

/// The holes this build of the app knows.
#[must_use]
pub fn known() -> Vec<Hole> {
    KNOWN.iter().map(|(advisory, severity, since, fixed_in)| Hole { advisory: (*advisory).to_string(), severity: *severity, since: *since, fixed_in: *fixed_in }).collect()
}

/// The holes of `holes` that `version` has.
#[must_use]
pub fn of(holes: &[Hole], version: Version) -> Vec<&Hole> {
    holes.iter().filter(|hole| hole.is_in(version)).collect()
}

#[cfg(test)]
#[path = "stalwart_holes_test.rs"]
mod stalwart_holes_test;
