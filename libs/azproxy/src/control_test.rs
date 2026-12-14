use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    records::{bundle_text, generate_control_key, public_text, sign},
};

const NOW: u64 = 1_800_000_000;

struct Bench {
    dir: TempDir,
    store: Store,
    public: String,
    secret: SigningKeys,
    proxy: String,
}

/// A proxy with its key, and an owner with a control key. The proxy trusts nobody yet.
fn bench() -> Bench {
    let dir = TempDir::new("azproxy-control");
    let store = Store::new(dir.path().join("root"));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let proxy = records::fingerprint(&store.bridge_key().unwrap().slot_public());
    Bench { dir, store, public: public_text(&public), secret, proxy }
}

fn trusting() -> Bench {
    let bench = bench();
    assert_eq!(trust(&bench.store, &bench.public, false).unwrap(), Trusted::Set);
    bench
}

fn removal(bench: &Bench, seq: u64, host: &str) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, body: Body::Page { host: host.to_string(), state: PageState::Removed } }
}

fn settings(bench: &Bench, seq: u64, limits: &[(&str, u64)]) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, body: Body::Proxy { limits: limits.iter().map(|(name, value)| (name.to_string(), *value)).collect() } }
}

fn bundle(bench: &Bench, records: &[Record]) -> String {
    let entries: Vec<Entry> = records.iter().map(|record| sign(&bench.secret, record, NOW, &mut OsRng).unwrap()).collect();
    bundle_text(&entries)
}

fn make_site(bench: &Bench, host: &str) {
    let site = bench.store.ensure_site(host).unwrap();
    fs::write(site.root().join("note.txt"), "kept").unwrap();
}

#[test]
fn a_signed_removal_takes_the_site_away_and_keeps_its_folder() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let report = apply(&bench.store, &bundle(&bench, &[removal(&bench, 1, "a.example.org")]), NOW).unwrap();
    assert_eq!((report.applied, report.refused, report.restart), (1, 0, false), "{:?}", report.lines);
    assert_eq!(bench.store.site_names(), ["b.example.org"], "the dead folder is no site, and the other site stays");
    let kept = bench.store.sites_dir().join(".removed").join(format!("a.example.org-{NOW}"));
    assert_eq!(fs::read_to_string(kept.join("note.txt")).unwrap(), "kept", "nothing is deleted");
    assert!(report.lines[0].starts_with("applied page seq 1: site a.example.org taken away"), "{:?}", report.lines);
    // The site comes back as a new site, and its next removal goes to a new folder.
    make_site(&bench, "a.example.org");
    let again = apply(&bench.store, &bundle(&bench, &[removal(&bench, 2, "a.example.org")]), NOW).unwrap();
    assert_eq!(again.applied, 1, "{:?}", again.lines);
    assert!(bench.store.sites_dir().join(".removed").join(format!("a.example.org-{NOW}-2")).is_dir());
    // A site that is not there is taken away already.
    let none = apply(&bench.store, &bundle(&bench, &[removal(&bench, 3, "c.example.org")]), NOW).unwrap();
    assert_eq!((none.applied, none.lines[0].contains("was not there")), (1, true), "{:?}", none.lines);
}

#[test]
fn a_record_is_never_applied_twice_and_never_out_of_order() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let text = bundle(&bench, &[removal(&bench, 5, "a.example.org")]);
    assert_eq!(apply(&bench.store, &text, NOW).unwrap().applied, 1);
    make_site(&bench, "a.example.org");
    let replay = apply(&bench.store, &text, NOW).unwrap();
    assert_eq!((replay.applied, replay.refused), (0, 1));
    assert!(replay.lines[0].contains("record-replayed"), "{:?}", replay.lines);
    assert!(bench.store.site_names().contains(&"a.example.org".to_string()), "a replayed removal removes nothing");
    let older = apply(&bench.store, &bundle(&bench, &[removal(&bench, 4, "a.example.org")]), NOW).unwrap();
    assert!(older.lines[0].contains("record-replayed"), "{:?}", older.lines);
    assert_eq!(Seen::load(&bench.store).unwrap().get("page:a.example.org"), 5);
    let newer = apply(&bench.store, &bundle(&bench, &[removal(&bench, 6, "a.example.org")]), NOW).unwrap();
    assert_eq!(newer.applied, 1);
}

#[test]
fn two_sites_have_two_counters_so_one_bundle_can_hold_a_record_for_each() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let both = bundle(&bench, &[removal(&bench, 9, "a.example.org"), removal(&bench, 2, "b.example.org")]);
    let report = apply(&bench.store, &both, NOW).unwrap();
    assert_eq!((report.applied, report.refused), (2, 0), "{:?}", report.lines);
    assert!(bench.store.site_names().is_empty());
}

#[test]
fn a_record_that_fails_a_check_changes_nothing_takes_no_counter_and_does_not_stop_the_others() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let other_proxy = Record { proxy: "ff".repeat(16), ..removal(&bench, 1, "a.example.org") };
    let future = Record { issued: NOW + MAX_SKEW_SECONDS + 1, ..removal(&bench, 1, "a.example.org") };
    let live = Record { body: Body::Page { host: "a.example.org".to_string(), state: PageState::Live }, ..removal(&bench, 1, "a.example.org") };
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let forged = sign(&stranger, &removal(&bench, 1, "a.example.org"), NOW, &mut OsRng).unwrap();
    let mut entries: Vec<Entry> = [&other_proxy, &future, &live].iter().map(|record| sign(&bench.secret, record, NOW, &mut OsRng).unwrap()).collect();
    entries.push(forged);
    entries.push(sign(&bench.secret, &removal(&bench, 1, "b.example.org"), NOW, &mut OsRng).unwrap());
    let report = apply(&bench.store, &bundle_text(&entries), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (1, 4), "{:?}", report.lines);
    for (line, code) in report.lines.iter().zip(["record-proxy", "record-future", "record-unsupported", "record-signature"]) {
        assert!(line.starts_with("refused:") && line.contains(code), "{line}");
    }
    assert!(report.lines[4].starts_with("applied page seq 1"), "{:?}", report.lines);
    assert_eq!(bench.store.site_names(), ["a.example.org"], "only the good record did anything");
    let seen = Seen::load(&bench.store).unwrap();
    assert_eq!((seen.get("page:a.example.org"), seen.get("page:b.example.org")), (0, 1), "a refused record takes no counter");
}

#[test]
fn a_record_a_day_ahead_is_taken_and_one_more_second_is_not() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let late = Record { issued: NOW + MAX_SKEW_SECONDS, ..removal(&bench, 1, "a.example.org") };
    assert_eq!(apply(&bench.store, &bundle(&bench, &[late]), NOW).unwrap().applied, 1);
}

#[test]
fn a_proxy_that_trusts_nobody_or_has_a_damaged_counter_file_takes_no_record() {
    let bench = bench();
    let text = bundle(&bench, &[removal(&bench, 1, "a.example.org")]);
    assert_eq!(apply(&bench.store, &text, NOW).unwrap_err().code, "no-owner-control-key");
    trust(&bench.store, &bench.public, false).unwrap();
    assert_eq!(apply(&bench.store, "not a bundle", NOW).unwrap_err().code, "record-malformed");
    perm::make_private_dir(&dir(&bench.store)).unwrap();
    for damaged in ["", "azproxy-seen 2\n", "azproxy-seen 1\npage:a 1\npage:a 2\n", "azproxy-seen 1\nnonsense\n", "azproxy-seen 1\npage:a x\n"] {
        fs::write(seen_file(&bench.store), damaged).unwrap();
        let failure = apply(&bench.store, &text, NOW).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "seen-damaged"), "{damaged:?}");
    }
    assert_eq!(fs::read_to_string(seen_file(&bench.store)).unwrap(), "azproxy-seen 1\npage:a x\n", "the damaged file is left for the person to look at");
}

#[test]
fn the_owner_key_is_set_once_and_changed_only_on_purpose() {
    let bench = bench();
    assert_eq!(trust(&bench.store, "garbage", false).unwrap_err().exit, 64);
    assert_eq!(trust(&bench.store, &bench.public, false).unwrap(), Trusted::Set);
    assert_eq!(trust(&bench.store, &bench.public, false).unwrap(), Trusted::Unchanged);
    let (other, _) = generate_control_key(&mut OsRng).unwrap();
    let failure = trust(&bench.store, &public_text(&other), false).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "owner-key-set"));
    assert_eq!(trust(&bench.store, &public_text(&other), true).unwrap(), Trusted::Replaced);
    // The records of the first owner are refused now.
    make_site(&bench, "a.example.org");
    let report = apply(&bench.store, &bundle(&bench, &[removal(&bench, 1, "a.example.org")]), NOW).unwrap();
    assert!(report.lines[0].contains("record-signature"), "{:?}", report.lines);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(owner_file(&bench.store)).unwrap().permissions().mode() & 0o077, 0, "the files of the control folder are private");
    }
}

#[test]
fn a_proxy_record_writes_the_settings_that_the_next_start_reads() {
    let bench = trusting();
    let record = settings(&bench, 1, &[("sites", 4), ("poll-seconds", 30), ("memory-mb", 64), ("refuse-older", 0)]);
    let report = apply(&bench.store, &bundle(&bench, &[record]), NOW).unwrap();
    assert_eq!((report.applied, report.restart), (1, true), "{:?}", report.lines);
    let mut limits = Limits::default();
    load_limits(&bench.store, &mut limits).unwrap();
    assert_eq!((limits.sites, limits.poll_seconds, limits.memory_mb, limits.refuse_older), (4, 30, 64, false));
    assert_eq!(limits.connections, Limits::default().connections, "what the record does not name stays as it is");
    // The next record replaces the settings of the last, it does not add to them.
    apply(&bench.store, &bundle(&bench, &[settings(&bench, 2, &[("connections", 8)])]), NOW).unwrap();
    let mut second = Limits::default();
    load_limits(&bench.store, &mut second).unwrap();
    assert_eq!((second.connections, second.sites, second.poll_seconds), (8, Limits::default().sites, Limits::default().poll_seconds));
    // A container cap is a setting too.
    apply(&bench.store, &bundle(&bench, &[settings(&bench, 3, &[("entries", 100)])]), NOW).unwrap();
    let mut third = Limits::default();
    load_limits(&bench.store, &mut third).unwrap();
    assert_eq!(third.sdt.entries, 100);
}

#[test]
fn settings_that_do_not_pass_the_checks_of_the_flags_are_refused_whole_and_leave_the_old_ones() {
    let bench = trusting();
    apply(&bench.store, &bundle(&bench, &[settings(&bench, 1, &[("poll-seconds", 30)])]), NOW).unwrap();
    let before = fs::read_to_string(limits_file(&bench.store)).unwrap();
    for (seq, bad) in [(2, vec![("poll-seconds", 1)]), (3, vec![("poll-seconds", 30), ("no-such-setting", 1)]), (4, vec![("sites", 256), ("memory-mb", 16)])] {
        let report = apply(&bench.store, &bundle(&bench, &[settings(&bench, seq, &bad)]), NOW).unwrap();
        assert_eq!((report.applied, report.refused), (0, 1), "{bad:?}: {:?}", report.lines);
        assert!(report.lines[0].contains("record-apply"), "{:?}", report.lines);
    }
    assert_eq!(fs::read_to_string(limits_file(&bench.store)).unwrap(), before);
    assert_eq!(Seen::load(&bench.store).unwrap().get("proxy"), 1, "a refused record takes no counter");
}

#[test]
fn a_settings_file_that_is_damaged_stops_the_start_and_no_file_changes_nothing() {
    let bench = trusting();
    let mut untouched = Limits::default();
    load_limits(&bench.store, &mut untouched).unwrap();
    assert_eq!(untouched, Limits::default());
    perm::make_private_dir(&dir(&bench.store)).unwrap();
    for damaged in ["", "azproxy-limits 2\n", "azproxy-limits 1\nsites\n", "azproxy-limits 1\nsites x\n", "azproxy-limits 1\nnope 3\n", "azproxy-limits 1\nsites 1000\n"] {
        fs::write(limits_file(&bench.store), damaged).unwrap();
        let failure = load_limits(&bench.store, &mut Limits::default()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "limits-damaged"), "{damaged:?}");
    }
}

#[test]
fn a_removed_site_does_not_come_back_by_itself_and_the_folder_of_the_dead_is_no_site() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    apply(&bench.store, &bundle(&bench, &[removal(&bench, 1, "a.example.org")]), NOW).unwrap();
    assert!(!bench.store.site_names().iter().any(|name| name.starts_with('.')), "the folder .removed is not a site");
    assert!(bench.store.sites_dir().join(".removed").is_dir());
    let _ = &bench.dir;
}
