use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    plan::{token_hash, Mode, Plan},
    records::{bundle_text, generate_control_key, public_text, sign, PreviewGrant},
};

const NOW: u64 = 1_800_000_000;

struct Bench {
    dir: TempDir,
    store: Store,
    public: String,
    secret: SigningKeys,
    proxy: crate::records::ForServer,
}

/// A proxy with its key, and an owner with a control key. The proxy trusts nobody yet.
fn bench() -> Bench {
    let dir = TempDir::new("azproxy-control");
    let store = Store::new(dir.path().join("root"));
    commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let proxy = crate::serverlist::here(&store).unwrap();
    Bench { dir, store, public: public_text(&public), secret, proxy }
}

fn trusting() -> Bench {
    let bench = bench();
    assert_eq!(trust(&bench.store, &bench.public, false).unwrap(), Trusted::Set);
    bench
}

fn removal(bench: &Bench, seq: u64, host: &str) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Page { host: host.to_string(), state: PageState::Removed } }
}

fn settings(bench: &Bench, seq: u64, limits: &[(&str, u64)]) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Proxy { limits: limits.iter().map(|(name, value)| (name.to_string(), *value)).collect() } }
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
fn a_site_that_is_taken_away_leaves_no_token_of_its_zone_and_no_renewal_behind() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    std::fs::write(crate::acme_dns::file(&site), "a token").unwrap();
    std::fs::write(site.acme_file(), "settings").unwrap();
    assert_eq!(apply(&bench.store, &bundle(&bench, &[removal(&bench, 1, "a.example.org")]), NOW).unwrap().applied, 1);
    let kept = std::fs::read_dir(bench.store.sites_dir().join(".removed")).unwrap().next().unwrap().unwrap().path();
    for name in [crate::acme_dns::file(&site), site.acme_file()] {
        let name = name.file_name().unwrap().to_owned();
        assert!(kept.is_dir() && !kept.join(&name).exists(), "{name:?}");
    }
}

#[test]
fn a_record_that_fails_a_check_changes_nothing_takes_no_counter_and_does_not_stop_the_others() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let other_proxy = Record { proxy: crate::records::ForServer::alone("ff".repeat(16)), ..removal(&bench, 1, "a.example.org") };
    let future = Record { issued: NOW + MAX_SKEW_SECONDS + 1, ..removal(&bench, 1, "a.example.org") };
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let forged = sign(&stranger, &removal(&bench, 1, "a.example.org"), NOW, &mut OsRng).unwrap();
    let mut entries: Vec<Entry> = [&other_proxy, &future].iter().map(|record| sign(&bench.secret, record, NOW, &mut OsRng).unwrap()).collect();
    entries.push(forged);
    entries.push(sign(&bench.secret, &removal(&bench, 1, "b.example.org"), NOW, &mut OsRng).unwrap());
    let report = apply(&bench.store, &bundle_text(&entries), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (1, 3), "{:?}", report.lines);
    for (line, code) in report.lines.iter().zip(["record-proxy", "record-future", "record-signature"]) {
        assert!(line.starts_with("refused:") && line.contains(code), "{line}");
    }
    assert!(report.lines[3].starts_with("applied page seq 1"), "{:?}", report.lines);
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

fn page_state(bench: &Bench, seq: u64, host: &str, state: PageState) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Page { host: host.to_string(), state } }
}

fn rollout(bench: &Bench, seq: u64, host: &str, percent: u8) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Rollout { host: host.to_string(), new: [2; 32], old: Some([1; 32]), percent } }
}

/// The records of the owner raise the marks of [`crate::released`]: a release from before an order, or from before a removal, does not count.
#[test]
fn a_rollout_and_a_removal_end_the_releases_from_before() {
    let bench = trusting();
    let host = "a.example.org";
    make_site(&bench, host);
    let marks = || crate::released::marks(&bench.store, host);
    let refused = apply(&bench.store, &bundle(&bench, &[rollout(&bench, 1, host, 10)]), NOW).unwrap();
    assert_eq!((refused.refused, marks().follow), (1, 0), "refused in the mode auto: {:?}", refused.lines);
    let taken = apply(&bench.store, &bundle(&bench, &[page_state(&bench, 1, host, PageState::Staged), rollout(&bench, 2, host, 10)]), NOW).unwrap();
    assert_eq!((taken.applied, marks().follow, marks().take), (2, NOW + 1, 0), "{:?}", taken.lines);
    let gone = apply(&bench.store, &bundle(&bench, &[removal(&bench, 2, host)]), NOW).unwrap();
    assert_eq!((gone.applied, marks().follow, marks().take), (1, NOW + 1, NOW + 1), "{:?}", gone.lines);
}

fn preview(bench: &Bench, seq: u64, host: &str, until: &[u64]) -> Record {
    let grants = until.iter().enumerate().map(|(at, until)| PreviewGrant { root: [at as u8 + 1; 32], token: token_hash(host, &format!("token{at}")), until: *until }).collect();
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Preview { host: host.to_string(), grants } }
}

#[test]
fn the_mode_of_a_site_is_staged_or_auto_and_is_kept_in_its_plan() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    assert_eq!(Plan::load(&site).unwrap(), Plan::default(), "a site that was never told has the mode auto");
    let staged = apply(&bench.store, &bundle(&bench, &[page_state(&bench, 1, "a.example.org", PageState::Staged)]), NOW).unwrap();
    assert_eq!((staged.applied, staged.refused), (1, 0), "{:?}", staged.lines);
    assert!(staged.lines[0].contains("keeps a new verified version until a rollout names it"), "{:?}", staged.lines);
    assert_eq!(Plan::load(&site).unwrap().mode, Mode::Staged);
    let auto = apply(&bench.store, &bundle(&bench, &[page_state(&bench, 2, "a.example.org", PageState::Live)]), NOW).unwrap();
    assert_eq!(auto.applied, 1, "{:?}", auto.lines);
    assert_eq!(Plan::load(&site).unwrap().mode, Mode::Auto);
    assert_eq!(Seen::load(&bench.store).unwrap().get("page:a.example.org"), 2);
}

#[test]
fn a_rollout_is_for_a_site_in_the_mode_staged_and_a_refused_one_takes_no_counter() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    let refused = apply(&bench.store, &bundle(&bench, &[rollout(&bench, 1, "a.example.org", 5)]), NOW).unwrap();
    assert_eq!((refused.applied, refused.refused), (0, 1), "{:?}", refused.lines);
    assert!(refused.lines[0].contains("record-mode") && refused.lines[0].contains("azproxy site mode a.example.org staged"), "{:?}", refused.lines);
    assert_eq!(Seen::load(&bench.store).unwrap().get("rollout:a.example.org"), 0, "a refused record takes no counter");
    assert_eq!(Plan::load(&site).unwrap().rollout, None);
    assert_eq!(apply(&bench.store, &bundle(&bench, &[page_state(&bench, 1, "a.example.org", PageState::Staged)]), NOW).unwrap().applied, 1);
    let taken = apply(&bench.store, &bundle(&bench, &[rollout(&bench, 1, "a.example.org", 5)]), NOW).unwrap();
    assert_eq!((taken.applied, taken.refused), (1, 0), "{:?}", taken.lines);
    let plan = Plan::load(&site).unwrap();
    let kept = plan.rollout.unwrap();
    assert_eq!((kept.new, kept.old, kept.percent, kept.issued), ([2; 32], Some([1; 32]), 5, NOW));
    let raised = apply(&bench.store, &bundle(&bench, &[rollout(&bench, 2, "a.example.org", 50)]), NOW).unwrap();
    assert_eq!(raised.applied, 1, "{:?}", raised.lines);
    assert_eq!(Plan::load(&site).unwrap().rollout.unwrap().percent, 50);
    let again = apply(&bench.store, &bundle(&bench, &[rollout(&bench, 2, "a.example.org", 60)]), NOW).unwrap();
    assert_eq!((again.applied, again.replayed), (0, 1), "a counter is used once: {:?}", again.lines);
}

/// The setup of a site belongs to the version that everybody gets: a share of the visitors would meet a closed site.
#[test]
fn no_share_goes_to_an_app_that_has_to_be_set_up_beside_plain_pages() {
    use crate::fixtures::{authored, container_with, keyset, small_site, HOST, SITE};
    let bench = trusting();
    fs::write(bench.store.root().join("azrun.sock"), b"").unwrap();
    let site = bench.store.ensure_site(HOST).unwrap();
    let keys = keyset();
    let app = |step: &str| {
        let run = format!("\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n{step}", "f2".repeat(32));
        authored(&run).replace("kind = \"static\"", "kind = \"wasix\"")
    };
    let step = "\n[run.setup]\ncommand = [\"php\", \"/app/setup.php\"]\ntimeout_seconds = 60\nvalues = [\"title\"]\nsecrets = [\"password\"]\n";
    let put = |version: u64, text: &str| {
        let file = bench.dir.path().join(format!("{version}.sdt"));
        fs::write(&file, container_with(&keys, text, SITE, version, &small_site()).0).unwrap();
        crate::push::accept(&site, &crate::limits::Limits::default(), NOW, &file, crate::push::Put::Staged).unwrap();
        let name = site.versions().into_iter().find(|name| name.starts_with(&format!("{version:020}-"))).unwrap();
        azlin_sdt::text::unhex::<32>(name.split_once('-').unwrap().1).unwrap()
    };
    let (pages, plain, first) = (put(1, &authored("")), put(2, &app("")), put(3, &app(step)));
    let share = |seq: u64, old: Option<[u8; 32]>, percent: u8| {
        let record = Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Rollout { host: HOST.to_string(), new: first, old, percent } };
        apply(&bench.store, &bundle(&bench, &[record]), NOW).unwrap()
    };
    let refused = share(1, Some(pages), 10);
    assert!(refused.refused == 1 && refused.lines[0].contains("rollout-setup"), "{:?}", refused.lines);
    assert_eq!(share(2, Some(plain), 10).applied, 1, "beside a version of the app the site is there");
    assert_eq!(share(3, None, 100).applied, 1);
}

#[test]
fn the_mode_auto_is_refused_while_a_share_of_the_visitors_gets_a_new_version() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    let records = [page_state(&bench, 1, "a.example.org", PageState::Staged), rollout(&bench, 1, "a.example.org", 5)];
    assert_eq!(apply(&bench.store, &bundle(&bench, &records), NOW).unwrap().applied, 2);
    let refused = apply(&bench.store, &bundle(&bench, &[page_state(&bench, 2, "a.example.org", PageState::Live)]), NOW).unwrap();
    assert_eq!((refused.applied, refused.refused), (0, 1), "{:?}", refused.lines);
    assert!(refused.lines[0].contains("record-mode") && refused.lines[0].contains("5% of the visitors"), "{:?}", refused.lines);
    assert_eq!(Plan::load(&site).unwrap().mode, Mode::Staged);
    // At 100 the rollout is finished, and the mode auto clears it.
    assert_eq!(apply(&bench.store, &bundle(&bench, &[rollout(&bench, 2, "a.example.org", 100)]), NOW).unwrap().applied, 1);
    assert_eq!(apply(&bench.store, &bundle(&bench, &[page_state(&bench, 3, "a.example.org", PageState::Live)]), NOW).unwrap().applied, 1);
    assert_eq!(Plan::load(&site).unwrap(), Plan::default());
}

/// The server may still make the pages of the version that everybody is to get, or start the app of the one that everybody goes back to.
/// Without the rollout only `state/current` can say which one that is.
#[test]
fn the_mode_auto_leaves_the_version_of_a_finished_rollout_in_state_current() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    let names = [1u8, 2].map(|n| crate::store::version_name(u64::from(n), &[n; 32]));
    names.iter().for_each(|name| fs::create_dir_all(site.versions_dir().join(name)).unwrap());
    for (percent, before, after) in [(100, 0, 1), (0, 1, 0)] {
        site.set_current(&names[before]).unwrap();
        let rollout = crate::plan::Rollout { new: [2; 32], old: Some([1; 32]), percent, issued: 1 };
        Plan { mode: Mode::Staged, rollout: Some(rollout), grants: Vec::new() }.save(&site).unwrap();
        set_mode(&bench.store, "a.example.org", Mode::Auto).unwrap();
        assert_eq!(Plan::load(&site).unwrap(), Plan::default());
        assert!(site.current().unwrap().unwrap().ends_with(&names[after]), "{percent}%");
    }
}

#[test]
fn a_record_for_a_site_that_is_not_there_waits_and_is_applied_when_the_site_has_come() {
    let bench = trusting();
    let text = bundle(&bench, &[page_state(&bench, 1, "late.example.org", PageState::Staged)]);
    let first = apply(&bench.store, &text, NOW).unwrap();
    assert_eq!((first.applied, first.refused, first.waiting, first.replayed), (0, 1, 1, 0), "{:?}", first.lines);
    assert!(first.lines[0].contains("record-wait") && first.lines[0].contains("azproxy follow"), "{:?}", first.lines);
    assert!(bench.store.site_names().is_empty(), "a record makes no site");
    assert_eq!(Seen::load(&bench.store).unwrap().get("page:late.example.org"), 0, "nothing was taken: the same bundle is applied later");
    make_site(&bench, "late.example.org");
    let second = apply(&bench.store, &text, NOW).unwrap();
    assert_eq!((second.applied, second.refused, second.waiting), (1, 0, 0), "{:?}", second.lines);
    assert_eq!(Plan::load(&bench.store.site("late.example.org").unwrap()).unwrap().mode, Mode::Staged);
}

#[test]
fn preview_grants_replace_each_other_and_none_takes_them_all_back() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let site = bench.store.site("a.example.org").unwrap();
    let two = apply(&bench.store, &bundle(&bench, &[preview(&bench, 1, "a.example.org", &[NOW + 600, NOW + 7200])]), NOW).unwrap();
    assert_eq!(two.applied, 1, "{:?}", two.lines);
    assert!(two.lines[0].contains("2 preview grants"), "{:?}", two.lines);
    let plan = Plan::load(&site).unwrap();
    assert_eq!(plan.grants.len(), 2);
    assert_eq!((plan.grants[0].root, plan.grants[0].until), ([1; 32], NOW + 600));
    assert_eq!(plan.grants[0].token, token_hash("a.example.org", "token0"));
    assert_ne!(plan.grants[0].token, token_hash("b.example.org", "token0"), "a token of one site does not match on another");
    assert_eq!(apply(&bench.store, &bundle(&bench, &[preview(&bench, 2, "a.example.org", &[NOW + 600])]), NOW).unwrap().applied, 1);
    assert_eq!(Plan::load(&site).unwrap().grants.len(), 1, "a record replaces every grant");
    let none = apply(&bench.store, &bundle(&bench, &[preview(&bench, 3, "a.example.org", &[])]), NOW).unwrap();
    assert!(none.lines[0].contains("every preview grant is taken back"), "{:?}", none.lines);
    assert!(Plan::load(&site).unwrap().grants.is_empty());
}

#[test]
fn a_grant_that_is_over_by_the_clock_of_the_proxy_is_refused() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let late = NOW + 4000;
    let refused = apply(&bench.store, &bundle(&bench, &[preview(&bench, 1, "a.example.org", &[NOW + 3600])]), late).unwrap();
    assert_eq!((refused.applied, refused.refused), (0, 1), "{:?}", refused.lines);
    assert!(refused.lines[0].contains("record-expired"), "{:?}", refused.lines);
    assert!(Plan::load(&bench.store.site("a.example.org").unwrap()).unwrap().grants.is_empty());
}

#[test]
fn a_rollout_and_a_preview_for_one_site_have_counters_of_their_own() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let records = [page_state(&bench, 5, "a.example.org", PageState::Staged), rollout(&bench, 1, "a.example.org", 5), preview(&bench, 1, "a.example.org", &[NOW + 600])];
    let report = apply(&bench.store, &bundle(&bench, &records), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (3, 0), "{:?}", report.lines);
    let seen = Seen::load(&bench.store).unwrap();
    assert_eq!((seen.get("page:a.example.org"), seen.get("rollout:a.example.org"), seen.get("preview:a.example.org")), (5, 1, 1));
}

const DAY: u64 = 86_400;

fn aged(bench: &Bench, seq: u64, host: &str, days: u64) -> Record {
    Record { issued: NOW - days * DAY, ..removal(bench, seq, host) }
}

#[test]
fn a_record_is_taken_for_thirty_days_and_refused_after_that_with_its_age_and_the_setting() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let old = Record { issued: NOW - 30 * DAY - 1, ..removal(&bench, 1, "a.example.org") };
    let report = apply(&bench.store, &bundle(&bench, &[old]), NOW).unwrap();
    assert_eq!((report.applied, report.refused, report.replayed), (0, 1, 0), "{:?}", report.lines);
    let line = &report.lines[0];
    for word in ["record-expired", "page:a.example.org", "seq 1", "30 days", "record-days=30", "1 second", "the owner signs it again"] {
        assert!(line.contains(word), "{word}: {line}");
    }
    assert!(bench.store.site_names().contains(&"a.example.org".to_string()), "a refused record changes nothing");
    assert_eq!(Seen::load(&bench.store).unwrap().get("page:a.example.org"), 0, "and takes no counter");
    // The last second of the thirtieth day is still inside.
    let edge = Record { issued: NOW - 30 * DAY, ..removal(&bench, 1, "b.example.org") };
    let report = apply(&bench.store, &bundle(&bench, &[edge]), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
}

#[test]
fn the_message_of_an_expired_record_counts_the_age_in_whole_units() {
    let bench = trusting();
    for (seq, age, said) in [(1u64, 31 * DAY, "31 days"), (2, 2 * DAY, "2 days"), (3, 40 * DAY + 5 * 3600, "40 days")] {
        let host = format!("h{seq}.example.org");
        make_site(&bench, &host);
        let record = Record { issued: NOW - age, ..removal(&bench, seq, &host) };
        // The record is read at the clock of the proxy, which here is later than the one that signed it.
        let report = apply_with(&bench.store, &bundle(&bench, &[record]), NOW, 1).unwrap();
        let line = &report.lines[0];
        assert!(line.contains(&format!("was issued {said} ago")) && line.contains("record-days=1"), "{said}: {line}");
    }
    assert_eq!(span_words(1), "1 second");
    assert_eq!(span_words(119), "119 seconds");
    assert_eq!(span_words(120), "2 minutes");
    assert_eq!(span_words(7_199), "119 minutes");
    assert_eq!(span_words(7_200), "2 hours");
    assert_eq!(span_words(172_799), "47 hours");
    assert_eq!(span_words(172_800), "2 days");
}

#[test]
fn the_days_of_validity_are_the_setting_of_the_proxy() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    let forty = aged(&bench, 1, "a.example.org", 40);
    let report = apply_with(&bench.store, &bundle(&bench, &[forty]), NOW, 90).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
    // A proxy record that sets record-days is read by the next apply, with no restart.
    apply(&bench.store, &bundle(&bench, &[settings(&bench, 1, &[("record-days", 7)])]), NOW).unwrap();
    let report = apply(&bench.store, &bundle(&bench, &[aged(&bench, 1, "b.example.org", 8)]), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (0, 1), "{:?}", report.lines);
    assert!(report.lines[0].contains("record-expired") && report.lines[0].contains("record-days=7") && report.lines[0].contains("8 days"), "{:?}", report.lines);
    let report = apply(&bench.store, &bundle(&bench, &[aged(&bench, 1, "b.example.org", 7)]), NOW).unwrap();
    assert_eq!(report.applied, 1, "{:?}", report.lines);
}

#[test]
fn a_settings_file_that_is_damaged_stops_the_records_and_does_not_set_the_days_back_to_thirty() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    perm::make_private_dir(&dir(&bench.store)).unwrap();
    // The days of validity are the owner's setting: a file that cannot be read is no reason to take records of the last 30 days.
    for damaged in ["azproxy-limits 1\nrecord-days 400\n", "not the header\nrecord-days 7\n", "azproxy-limits 1\nrecord-days\n", "azproxy-limits 1\nunknown-setting 1\n"] {
        fs::write(limits_file(&bench.store), damaged).unwrap();
        let failure = apply(&bench.store, &bundle(&bench, &[aged(&bench, 1, "a.example.org", 29)]), NOW).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "limits-damaged"), "{damaged:?}: {}", failure.message);
        assert!(failure.message.contains("limits.txt"), "{}", failure.message);
    }
    assert_eq!(bench.store.site_names(), ["a.example.org"], "no record was applied");
    assert!(!seen_file(&bench.store).exists(), "no counter was taken");
    fs::write(limits_file(&bench.store), "azproxy-limits 1\nrecord-days 40\n").unwrap();
    let report = apply(&bench.store, &bundle(&bench, &[aged(&bench, 1, "a.example.org", 39)]), NOW).unwrap();
    assert_eq!(report.applied, 1, "the setting of the owner is read again and stands: {:?}", report.lines);
    fs::remove_file(limits_file(&bench.store)).unwrap();
    let report = apply(&bench.store, &bundle(&bench, &[aged(&bench, 2, "b.example.org", 31)]), NOW).unwrap();
    assert!(report.lines[0].contains("record-days=30"), "no file: the default of 30 days: {:?}", report.lines);
}

#[test]
fn the_counters_are_changed_under_a_lock_that_a_second_apply_waits_for() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    perm::make_private_dir(&dir(&bench.store)).unwrap();
    let lock_path = azlin_sdt::filelock::beside(&seen_file(&bench.store));
    let held = azlin_sdt::filelock::hold(&lock_path).unwrap();
    let text = bundle(&bench, &[removal(&bench, 1, "a.example.org")]);
    let finished = std::sync::atomic::AtomicBool::new(false);
    let store = &bench.store;
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            let report = apply(store, &text, NOW).unwrap();
            finished.store(true, std::sync::atomic::Ordering::SeqCst);
            report
        });
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!finished.load(std::sync::atomic::Ordering::SeqCst), "apply waits while another one holds the counters");
        assert_eq!(store.site_names(), ["a.example.org"], "and has left the site list as it was");
        drop(held);
        let report = waiting.join().unwrap();
        assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
    });
    assert!(bench.store.site_names().is_empty());
}

#[test]
fn two_applies_of_the_same_bundle_at_once_take_each_record_once() {
    let bench = trusting();
    for host in ["a.example.org", "b.example.org", "c.example.org", "d.example.org"] {
        make_site(&bench, host);
    }
    let records: Vec<Record> = ["a", "b", "c", "d"].iter().enumerate().map(|(at, name)| removal(&bench, 1 + at as u64, &format!("{name}.example.org"))).collect();
    // Four records of four counters: each is applied by one of the two and refused as replayed by the other.
    let text = bundle(&bench, &records);
    let (first, second) = std::thread::scope(|scope| {
        let store = &bench.store;
        let (one, two) = (scope.spawn(|| apply(store, &text, NOW).unwrap()), scope.spawn(|| apply(store, &text, NOW).unwrap()));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_eq!(first.applied + second.applied, 4, "{:?} {:?}", first.lines, second.lines);
    assert_eq!(first.replayed + second.replayed, 4, "{:?} {:?}", first.lines, second.lines);
    assert!(bench.store.site_names().is_empty());
}

#[test]
fn a_record_with_an_end_of_its_own_is_valid_until_that_end_whatever_the_days_of_the_proxy_say() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    make_site(&bench, "b.example.org");
    // Issued 40 days ago, ends tomorrow: valid, although 40 days is over the 30 of the proxy.
    let long = Record { until: Some(NOW + DAY), ..aged(&bench, 1, "a.example.org", 40) };
    let report = apply(&bench.store, &bundle(&bench, &[long]), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
    // Issued two days ago, ended yesterday: refused although it is far inside the 30 days.
    let short = Record { until: Some(NOW - DAY), ..aged(&bench, 1, "b.example.org", 2) };
    let report = apply(&bench.store, &bundle(&bench, &[short]), NOW).unwrap();
    assert_eq!((report.applied, report.refused), (0, 1), "{:?}", report.lines);
    let line = &report.lines[0];
    for word in ["record-expired", "page:b.example.org", "seq 1", "was issued 2 days ago", "ran out 24 hours ago", "the end the record names itself"] {
        assert!(line.contains(word), "{word}: {line}");
    }
    // The last second is still inside.
    let edge = Record { until: Some(NOW), ..aged(&bench, 2, "b.example.org", 2) };
    assert_eq!(apply(&bench.store, &bundle(&bench, &[edge]), NOW).unwrap().applied, 1);
}

#[test]
fn a_record_that_was_applied_stays_replayed_when_it_is_old_and_the_one_that_was_never_applied_is_expired() {
    let bench = trusting();
    make_site(&bench, "a.example.org");
    let text = bundle(&bench, &[removal(&bench, 1, "a.example.org")]);
    assert_eq!(apply(&bench.store, &text, NOW).unwrap().applied, 1);
    let later = apply(&bench.store, &text, NOW + 40 * DAY).unwrap();
    assert_eq!((later.applied, later.refused, later.replayed), (0, 1, 1), "{:?}", later.lines);
    assert!(later.lines[0].contains("record-replayed") && !later.lines[0].contains("record-expired"), "{:?}", later.lines);
    // A bundle that is made again with the records of before holds old records and they are no error: the counts say so.
    make_site(&bench, "b.example.org");
    let never = bundle(&bench, &[removal(&bench, 1, "b.example.org")]);
    let late = apply(&bench.store, &never, NOW + 40 * DAY).unwrap();
    assert_eq!((late.applied, late.refused, late.replayed), (0, 1, 0), "{:?}", late.lines);
    assert!(late.lines[0].contains("record-expired"), "{:?}", late.lines);
}

fn pin(bench: &Bench, seq: u64, host: &str, pinned: bool) -> Record {
    Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Pin { host: host.to_string(), pinned } }
}

fn make_versioned_site(bench: &Bench, host: &str, body_size: usize) {
    let keys = crate::fixtures::keyset();
    let body = vec![b'a'; body_size];
    let (bytes, _) = crate::fixtures::container(&keys, crate::fixtures::SITE, 1, &[("index.html", &body)]);
    let opened = crate::fixtures::open(bytes, &keys);
    let site = bench.store.ensure_site(host).unwrap();
    let name = crate::store::version_name(1, &opened.root());
    crate::fixtures::decode(&opened, &site.versions_dir().join(&name)).unwrap();
    site.set_current(&name).unwrap();
}

#[test]
fn pin_records_update_pinned_list_clean_up_on_remove_and_enforce_budget() {
    let bench = trusting();
    make_versioned_site(&bench, "docs.example.org", 4096);
    let on = apply(&bench.store, &bundle(&bench, &[pin(&bench, 1, "docs.example.org", true)]), NOW).unwrap();
    assert_eq!((on.applied, on.refused, on.restart), (1, 0, false), "{:?}", on.lines);
    assert!(crate::memory::PinnedList::load(&bench.store).unwrap().contains("docs.example.org"));
    let off = apply(&bench.store, &bundle(&bench, &[pin(&bench, 2, "docs.example.org", false)]), NOW).unwrap();
    assert_eq!(off.applied, 1, "{:?}", off.lines);
    assert!(!crate::memory::PinnedList::load(&bench.store).unwrap().contains("docs.example.org"));
    // Pin again, then remove the site: pinned.txt drops the host.
    assert_eq!(apply(&bench.store, &bundle(&bench, &[pin(&bench, 3, "docs.example.org", true)]), NOW).unwrap().applied, 1);
    assert_eq!(apply(&bench.store, &bundle(&bench, &[removal(&bench, 1, "docs.example.org")]), NOW).unwrap().applied, 1);
    assert!(!crate::memory::PinnedList::load(&bench.store).unwrap().contains("docs.example.org"));
    // Budget enforcement on pin and on lowering memory-mb below pinned usage.
    make_versioned_site(&bench, "big.example.org", 600 * 1024);
    assert_eq!(apply(&bench.store, &bundle(&bench, &[settings(&bench, 1, &[("memory-mb", 16), ("surge-headroom-mb", 15)])]), NOW).unwrap().applied, 1);
    let ok = apply(&bench.store, &bundle(&bench, &[pin(&bench, 1, "big.example.org", true)]), NOW).unwrap();
    assert_eq!(ok.applied, 1, "{:?}", ok.lines);
    make_versioned_site(&bench, "too-big.example.org", 600 * 1024);
    let refused = apply(&bench.store, &bundle(&bench, &[pin(&bench, 1, "too-big.example.org", true)]), NOW).unwrap();
    assert_eq!((refused.applied, refused.refused), (0, 1), "{:?}", refused.lines);
    assert!(refused.lines[0].contains("pin-budget-exceeded") && refused.lines[0].contains("memory-mb=16") && refused.lines[0].contains("surge-headroom-mb=15"), "{:?}", refused.lines);
    // Lowering pin budget below already pinned big.example.org is refused.
    let shrink = apply(&bench.store, &bundle(&bench, &[settings(&bench, 2, &[("memory-mb", 16), ("surge-headroom-mb", 16)])]), NOW).unwrap();
    assert_eq!((shrink.applied, shrink.refused), (0, 1), "{:?}", shrink.lines);
    assert!(shrink.lines[0].contains("record-apply"), "{:?}", shrink.lines);
}

#[test]
fn a_pin_is_measured_against_the_memory_the_running_proxy_has() {
    let bench = trusting();
    make_versioned_site(&bench, "big.example.org", 600 * 1024);
    let running = |mb: u64, now: u64| crate::status::MemoryStatus { checked: now, total_bytes: mb * 1024 * 1024, surge_headroom_bytes: 1024 * 1024 * (mb - 1), pin_budget_bytes: 1024 * 1024, ..Default::default() };
    // The config file of the server says less than the defaults do: 1 MiB for pins, and a second site does not fit.
    running(16, NOW).save(&bench.store).unwrap();
    assert_eq!(apply(&bench.store, &bundle(&bench, &[pin(&bench, 1, "big.example.org", true)]), NOW).unwrap().applied, 1);
    make_versioned_site(&bench, "more.example.org", 600 * 1024);
    let refused = apply(&bench.store, &bundle(&bench, &[pin(&bench, 1, "more.example.org", true)]), NOW).unwrap();
    assert!(refused.refused == 1 && refused.lines[0].contains("memory-mb=16"), "{:?}", refused.lines);
}

#[test]
fn a_client_record_is_written_down_for_the_site_it_names() {
    use crate::webclient::switch::{load, Order, Switch, Told};
    let bench = trusting();
    make_versioned_site(&bench, "docs.example.org", 16);
    let site = bench.store.ensure_site("docs.example.org").unwrap();
    for (seq, order, told) in [
        (1, Order::Set(Switch::Off), Told { switch: Switch::Off, clean: 0 }),
        (2, Order::Set(Switch::Reload), Told { switch: Switch::Reload, clean: 0 }),
        (3, Order::Clean, Told { switch: Switch::Reload, clean: NOW }),
        (4, Order::Set(Switch::On), Told { switch: Switch::On, clean: NOW }),
    ] {
        let record = Record { proxy: bench.proxy.clone(), seq, issued: NOW, until: None, body: Body::Client { host: "docs.example.org".to_string(), order } };
        let done = apply(&bench.store, &bundle(&bench, &[record]), NOW).unwrap();
        assert_eq!((done.applied, done.refused, done.restart), (1, 0, false), "{:?}", done.lines);
        assert_eq!(load(&site), told);
    }
    let nowhere = Record { proxy: bench.proxy.clone(), seq: 1, issued: NOW, until: None, body: Body::Client { host: "other.example.org".to_string(), order: Order::Clean } };
    assert_eq!(apply(&bench.store, &bundle(&bench, &[nowhere]), NOW).unwrap().refused, 1);
}
