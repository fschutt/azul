use std::{net::IpAddr, sync::Arc, time::Duration};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, keyset, open, SITE},
    plan::{Mode, Rollout},
    rollout::{self, Picture},
    server::Shared,
    store::version_name,
    traffic::{Fault, Way},
};

const NOW: u64 = 1_800_000_000;

fn crowd(visitors: u64, failed: u64) -> Crowd {
    Crowd { visitors, failed }
}

#[test]
fn the_decision() {
    let rule = GoBack::default();
    let cases = [
        // the requests of the new version, its visitors, the ones of the old version, what is done
        (0, crowd(0, 0), crowd(1_000, 0), Verdict::Wait, "nobody got it yet"),
        (49, crowd(40, 9), crowd(1_000, 0), Verdict::Wait, "too few requests to say"),
        (12, crowd(10, 10), crowd(100, 0), Verdict::Back, "it answers nobody"),
        (12, crowd(10, 10), crowd(10, 0), Verdict::Wait, "chance can do this"),
        (12, crowd(4, 4), crowd(1_000, 0), Verdict::Wait, "four are no crowd"),
        (900, crowd(200, 0), crowd(1_000, 0), Verdict::Stay, "fine"),
        (900, crowd(250, 10), crowd(2_250, 2), Verdict::Back, "4% against 0.1%"),
        (900, crowd(250, 10), crowd(2_250, 90), Verdict::Stay, "both fail alike: the database is down, not the version"),
        (900_000, crowd(100_000, 100), crowd(100_000, 0), Verdict::Stay, "more, and under the 2 points"),
        (900, crowd(200, 4), crowd(1_000, 0), Verdict::Stay, "four visitors are no reason"),
        (900, crowd(60, 5), crowd(60, 1), Verdict::Wait, "chance can do this"),
        (900, crowd(500, 100), crowd(500, 150), Verdict::Stay, "better than the old one"),
        (900, crowd(100, 100), crowd(100, 100), Verdict::Stay, "all is down"),
        (900, crowd(100, 100), crowd(0, 0), Verdict::Wait, "nothing to compare with"),
        (15_000, crowd(100, 100), crowd(900, 0), Verdict::Back, "pages that ask again and again do not hide it"),
    ];
    for (requests, new, old, want, why) in cases {
        assert_eq!(decide(&rule, requests, new, old), want, "{why}");
    }
    assert_eq!(decide(&GoBack { on: false, ..rule }, 900, crowd(100, 100), crowd(900, 0)), Verdict::Stay, "the owner turned it off");
    assert_eq!(decide(&GoBack { percent: 10, ..rule }, 900, crowd(250, 10), crowd(2_250, 2)), Verdict::Stay, "the owner allows more");
}

#[test]
fn the_chance_is_the_tail_of_the_binomial_distribution() {
    let near = |got: f64, want: f64| assert!((got - want).abs() <= want * 1e-6, "{got} {want}");
    near(chance_of(5, 6, 0.5), 0.109_375);
    near(chance_of(10, 10, 0.1), 1e-10);
    near(chance_of(0, 10, 0.1), 1.0);
    near(chance_of(1, 1_000, 0.5), 1.0);
    assert!(chance_of(3_000, 30_000, 0.1) > 0.5 && chance_of(3_400, 30_000, 0.1) == 0.0);
    assert!(chance_of(9_000, 20_000, 0.5).is_finite());
}

/// A day of a rollout as the loop sees it: a look every five seconds at the visitors of the last ten minutes. Both versions fail alike.
fn a_day_of_two_versions_that_fail_alike(random: &mut impl FnMut() -> f64, rate: f64) -> bool {
    let mut looks: std::collections::VecDeque<(u64, u64)> = std::collections::VecDeque::new();
    let (mut new, mut old) = (crowd(0, 0), crowd(0, 0));
    for _ in 0..17_280 {
        let mut fails = |count: u64| (0..count).filter(|_| random() < rate).count() as u64;
        let step = (fails(2), fails(18));
        looks.push_back(step);
        (new, old) = (crowd(new.visitors + 2, new.failed + step.0), crowd(old.visitors + 18, old.failed + step.1));
        if looks.len() > 120 {
            let gone = looks.pop_front().unwrap();
            (new, old) = (crowd(new.visitors - 2, new.failed - gone.0), crowd(old.visitors - 18, old.failed - gone.1));
        }
        if decide(&GoBack::default(), 1_000, new, old) == Verdict::Back {
            return true;
        }
    }
    false
}

#[test]
fn chance_alone_takes_no_version_back_in_a_day_of_looks() {
    let mut state = 7u64;
    let mut random = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as f64 / f64::from(1u32 << 31)
    };
    for rate in [0.002, 0.01, 0.02, 0.05] {
        let wrong = (0..5).filter(|_| a_day_of_two_versions_that_fail_alike(&mut random, rate)).count();
        assert_eq!(wrong, 0, "at {rate}");
    }
}

struct Bench {
    _dir: TempDir,
    run: SiteRun,
    new: [u8; 32],
    /// The visitors so far: each one has an address of its own.
    seen: std::sync::atomic::AtomicU64,
}

/// A staged site with version 1 live and version 2 on 10 percent.
fn bench() -> Bench {
    let dir = TempDir::new("azproxy-autoback");
    let store = Store::new(dir.path()).ensure_site("a.test").unwrap();
    let keys = keyset();
    let mut roots = Vec::new();
    for version in [1u64, 2] {
        let (bytes, _) = container(&keys, SITE, version, &[("index.html", format!("v{version}").as_bytes())]);
        let opened = open(bytes, &keys);
        crate::fixtures::decode(&opened, &store.versions_dir().join(version_name(version, &opened.root()))).unwrap();
        roots.push(opened.root());
    }
    let plan = Plan { mode: Mode::Staged, rollout: Some(Rollout { new: roots[1], old: Some(roots[0]), percent: 10, issued: NOW }), grants: Vec::new() };
    plan.save(&store).unwrap();
    let shared = Arc::new(Shared::new(None));
    assert_eq!(rollout::take(&store, &crate::limits::Limits::default(), &shared), None);
    Bench { _dir: dir, run: SiteRun { host: "a.test".to_string(), store, shared, keeper: None }, new: roots[1], seen: Default::default() }
}

impl Bench {
    fn visits(&self, version: u64, good: u64, bad: u64) {
        let first = self.seen.fetch_add(good + bad, std::sync::atomic::Ordering::Relaxed);
        for at in 0..good + bad {
            let (status, fault) = if at < good { (200, Fault::None) } else { (500, Fault::Version) };
            let address = IpAddr::from(u32::try_from(version * 1_000_000 + first + at).unwrap().to_be_bytes());
            self.run.shared.traffic.count(version, status, Duration::from_millis(1), Way::File, fault, Some(address));
        }
    }

    fn picture(&self) -> Arc<Picture> {
        rollout::take(&self.run.store, &crate::limits::Limits::default(), &self.run.shared);
        self.run.shared.picture()
    }
}

#[test]
fn a_version_that_fails_is_taken_back_and_the_reason_is_kept() {
    let bench = bench();
    let traffic = &bench.run.shared.traffic;
    traffic.sample(NOW, 0);
    bench.visits(1, 900, 1);
    bench.visits(2, 90, 0);
    traffic.sample(NOW + 5, 0);
    assert_eq!(look(&bench.run, NOW + 5).unwrap(), None);
    assert!(bench.picture().split.is_some());
    bench.visits(2, 0, 20);
    traffic.sample(NOW + 10, 0);
    let back = look(&bench.run, NOW + 10).unwrap().unwrap();
    assert_eq!(back.sentence(), "version 2 failed for 18.1% of 110 visitors, version 1 for 0.1% of 901: everyone gets version 1 again");
    assert!(bench.picture().split.is_none());
    assert_eq!(bench.run.shared.get().unwrap().version, 1);
    assert_eq!(look(&bench.run, NOW + 15).unwrap(), None, "once");
    let plan = Plan::load(&bench.run.store).unwrap();
    assert_eq!(Back::load(&bench.run.store, &plan), Some(back.clone()));
    assert_eq!(Back::parse(&back.to_text()).unwrap(), back);
}

#[test]
fn the_next_share_of_the_owner_counts_from_zero() {
    let bench = bench();
    let traffic = &bench.run.shared.traffic;
    traffic.sample(NOW, 0);
    bench.visits(1, 900, 0);
    bench.visits(2, 0, 100);
    traffic.sample(NOW + 10, 0);
    assert!(look(&bench.run, NOW + 10).unwrap().is_some());
    Plan::update(&bench.run.store, |plan| {
        plan.rollout.as_mut().unwrap().percent = 25;
        plan.rollout.as_mut().unwrap().issued = NOW + 10;
        Ok(())
    })
    .unwrap();
    assert!(bench.picture().split.is_some());
    traffic.sample(NOW + 15, 0);
    assert_eq!(look(&bench.run, NOW + 15).unwrap(), None);
    let plan = Plan::load(&bench.run.store).unwrap();
    assert_eq!((plan.rollout.as_ref().unwrap().new, Back::load(&bench.run.store, &plan)), (bench.new, None));
}

#[test]
fn a_full_disk_does_not_keep_a_version_that_fails() {
    let bench = bench();
    let traffic = &bench.run.shared.traffic;
    traffic.sample(NOW, 0);
    bench.visits(1, 900, 0);
    bench.visits(2, 0, 100);
    traffic.sample(NOW + 5, 0);
    std::fs::create_dir_all(bench.run.store.back_file()).unwrap();
    assert!(look(&bench.run, NOW + 5).is_err());
    assert!(bench.picture().split.is_none(), "the loop of the site does not bring the share back");
    assert_eq!(look(&bench.run, NOW + 10).unwrap(), None, "and it is said once");
}

#[test]
fn a_note_that_is_damaged_is_no_note() {
    for wrong in ["", "azproxy-rolledback 1\nat 1\n", "azproxy-rolledback 1\nat 1\nissued 1\nnew x 1 1 1\nold x 1 1 1\n"] {
        assert!(Back::parse(wrong).is_err());
    }
}
