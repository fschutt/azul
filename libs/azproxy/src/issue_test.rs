use azul_crypto::{rng::OsRng, sig::VerifyKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    records::{generate_control_key, open, parse_bundle, public_text, PageState},
    store::Store,
};

const PROXY: &str = "00112233445566778899aabbccddeeff";

fn removal(host: &str) -> Body {
    Body::Page { host: host.to_string(), state: PageState::Removed }
}

fn keys() -> (VerifyKeys, SigningKeys) {
    generate_control_key(&mut OsRng).unwrap()
}

fn opened(owner: &VerifyKeys, bundle: &str, now: u64) -> Vec<Record> {
    parse_bundle(bundle).unwrap().iter().map(|entry| open(owner, now, entry).unwrap()).collect()
}

#[test]
fn settings_are_checked_here_the_way_the_proxy_checks_them_and_become_numbers() {
    let settings = settings_of(&["poll-seconds=30", "refuse-older=0", "container-bytes=64m", "entries=1000"]).unwrap();
    assert_eq!(
        settings,
        [("poll-seconds".to_string(), 30), ("refuse-older".to_string(), 0), ("container-bytes".to_string(), 64 * 1024 * 1024), ("entries".to_string(), 1000)]
    );
    assert_eq!(settings_of(&["sites=4", "memory-mb=64"]).unwrap().len(), 2);
}

#[test]
fn settings_that_are_none_are_a_usage_failure_that_names_the_word() {
    let many: Vec<String> = (0..=MAX_SETTINGS).map(|number| format!("entries={}", number + 1)).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (Vec::new(), "at least one"),
        (vec!["poll-seconds"], "NAME=VALUE"),
        (vec!["poll-seconds=x"], "poll-seconds"),
        (vec!["poll-seconds=1"], "from 5 to 86400"),
        (vec!["nonsense=1"], "nonsense"),
        (vec!["poll-seconds=30", "poll-seconds=40"], "twice"),
        (vec!["sites=256", "memory-mb=16"], "sites"),
        (vec!["entries=0"], "entries"),
        (many, "at most"),
    ];
    for (words, said) in cases {
        let failure = settings_of(&words).unwrap_err();
        assert_eq!(failure.exit, 64, "{words:?}");
        assert!(failure.message.contains(said) && !failure.message.contains("--limit"), "{words:?}: {}", failure.message);
    }
}

#[test]
fn a_bundle_is_signed_with_the_control_key_and_every_record_opens_with_the_public_half() {
    let dir = TempDir::new("azproxy-issue");
    let (owner, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    let bundle = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org"), Body::Proxy { limits: vec![("sites".to_string(), 4)] }], 1_800_000_000, &mut OsRng).unwrap();
    let records = opened(&owner, &bundle, 1_800_000_000);
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|record| record.proxy.id == PROXY && record.issued == 1_800_000_000 && record.seq == 1_800_000_000));
    let (other, _) = keys();
    for entry in parse_bundle(&bundle).unwrap() {
        assert_eq!(open(&other, 1_800_000_000, &entry).unwrap_err().code, "record-signature", "another key does not open it");
    }
}

#[test]
fn the_counter_is_the_time_or_one_above_the_last_and_each_counter_goes_on_alone() {
    let dir = TempDir::new("azproxy-issue");
    let (owner, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    let now = 1_800_000_000;
    let seqs = |bundle: &str| opened(&owner, bundle, now + 100).iter().map(|record| record.seq).collect::<Vec<_>>();
    let one = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
    assert_eq!(seqs(&one), [now]);
    let two = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
    assert_eq!(seqs(&two), [now + 1], "the same second again is one above");
    let three = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("b.example.org"), removal("a.example.org")], now, &mut OsRng).unwrap();
    assert_eq!(seqs(&three), [now, now + 2], "a site has its own counter");
    let later = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], now + 50, &mut OsRng).unwrap();
    assert_eq!(seqs(&later), [now + 50], "a later time is the counter");
    let other = dir.path().join("issued").join("q.txt");
    assert_eq!(seqs(&issue(&secret, &crate::records::ForServer::alone(PROXY), &other, vec![removal("a.example.org")], now, &mut OsRng).unwrap()), [now], "another file of counters starts over at the time");
}

#[test]
fn the_counters_are_written_before_the_bundle_is_given_back_and_a_damaged_file_stops_it() {
    let dir = TempDir::new("azproxy-issue");
    let (_, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("azproxy-seen 1\n") && text.contains("page:a.example.org 1800000000\n"), "{text}");
    std::fs::write(&file, "damaged\n").unwrap();
    let failure = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (78, "seen-damaged"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "damaged\n", "a damaged file is left as it is");
    for bodies in [Vec::new(), (0..=MAX_RECORDS).map(|_| removal("a.example.org")).collect()] {
        assert_eq!(issue(&secret, &crate::records::ForServer::alone(PROXY), &dir.path().join("issued").join("n.txt"), bodies, 1, &mut OsRng).unwrap_err().exit, 64);
    }
}

#[cfg(unix)]
#[test]
fn the_folder_of_the_counters_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-issue");
    let (_, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o077, 0);
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
}

#[test]
fn a_proxy_takes_what_the_owner_issued_once_and_the_next_bundle_after_it() {
    let dir = TempDir::new("azproxy-issue");
    let store = Store::new(dir.path().join("lib"));
    store.ensure().unwrap();
    let bridge = crate::fixtures::keyset().bridge;
    azdrive_cli::tools::perm::write_file(&store.bridge_key_file(), bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let proxy = crate::serverlist::here(&store).unwrap();
    let (owner, secret) = keys();
    crate::control::trust(&store, &public_text(&owner), false).unwrap();
    store.ensure_site("a.example.org").unwrap();
    let now = 1_800_000_000;
    let file = dir.path().join("issued").join("p.txt");
    let first = issue(&secret, &proxy, &file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
    let report = crate::control::apply(&store, &first, now).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
    let again = crate::control::apply(&store, &first, now).unwrap();
    assert_eq!((again.applied, again.refused), (0, 1), "the same bundle twice: {:?}", again.lines);
    assert!(again.lines[0].contains("record-replayed"));
    store.ensure_site("a.example.org").unwrap();
    let next = issue(&secret, &proxy, &file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
    let report = crate::control::apply(&store, &next, now).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "a new bundle of the same second is above the last: {:?}", report.lines);
    let settings = issue(&secret, &proxy, &file, vec![Body::Proxy { limits: settings_of(&["poll-seconds=30"]).unwrap() }], now, &mut OsRng).unwrap();
    let report = crate::control::apply(&store, &settings, now).unwrap();
    assert!(report.restart && report.applied == 1, "{:?}", report.lines);
    assert!(report.lines[0].contains("1 settings written"), "{:?}", report.lines);
    let mut limits = Limits::default();
    crate::control::load_limits(&store, &mut limits).unwrap();
    assert_eq!(limits.poll_seconds, 30);
}

#[test]
fn records_added_to_a_file_follow_the_ones_in_it_and_the_oldest_go_when_it_is_full() {
    let dir = TempDir::new("azproxy-issue");
    let (owner, secret) = keys();
    let file = dir.path().join("issued.txt");
    let one = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    let two = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("b.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    let (text, count) = merge(&one, &two, PROXY).unwrap();
    assert_eq!(count, 2);
    let hosts: Vec<String> = opened(&owner, &text, 1_800_000_000).into_iter().map(|record| record.counter()).collect();
    assert_eq!(hosts, ["page:a.example.org", "page:b.example.org"], "the new record is after the old one");
    // A bundle is at most 64 records and 256 KiB: the oldest go, and the newest stay.
    let mut text = one;
    let mut last = String::new();
    for number in 0..30 {
        last = format!("h{number}.example.org");
        let next = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal(&last)], 1_800_000_000, &mut OsRng).unwrap();
        text = merge(&text, &next, PROXY).unwrap().0;
    }
    let held = opened(&owner, &text, 1_800_000_000);
    assert!(held.len() < 31 && held.len() <= MAX_RECORDS && text.len() <= records::MAX_BUNDLE_BYTES, "{} records, {} bytes", held.len(), text.len());
    assert_eq!(held.last().unwrap().counter(), format!("page:{last}"), "the newest is kept");
    assert_ne!(held[0].counter(), "page:a.example.org", "the oldest went");
}

#[test]
fn a_file_that_is_no_bundle_or_is_for_another_proxy_is_not_added_to() {
    let dir = TempDir::new("azproxy-issue");
    let (_, secret) = keys();
    let file = dir.path().join("issued.txt");
    let new = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    let failure = merge("hello\n", &new, PROXY).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "out-not-a-bundle"));
    let other = issue(&secret, &crate::records::ForServer::alone("ffeeddccbbaa99887766554433221100"), &dir.path().join("other.txt"), vec![removal("a.example.org")], 1_800_000_000, &mut OsRng).unwrap();
    let failure = merge(&other, &new, PROXY).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "out-other-proxy"));
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        issue::remote_issue::apply_script,
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    type Answers = Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>;

    fn sent(answers: Answers, restart: bool) -> (Result<Delivered, Failure>, Scripted, String, String) {
        let dir = TempDir::new("azproxy-issue-home");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = deliver(&ssh, &home, "web", "azproxy-records 1\n{}\nsig 00\n", restart, &mut SeqRng::new(&[0x11; 16]), &mut out, &mut err);
        (result, ssh, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    #[test]
    fn the_script_runs_apply_as_the_user_of_the_proxy_with_the_bundle_inside_it_and_cleans_up() {
        let bundle = "azproxy-records 1\n{\"v\":1}\nsig 00ff\n";
        let script = apply_script(bundle, &Instance::default(), false, &mut SeqRng::new(&[0x11; 16])).unwrap();
        assert!(script.contains("AS='runuser -u azproxy --'") && script.contains("AS='sudo -n -u azproxy'"), "{script}");
        assert!(script.contains("'AZPROXY_END_1111111111111111'\nazproxy-records 1\n{\"v\":1}\nsig 00ff\nAZPROXY_END_1111111111111111\n"), "{script}");
        assert!(script.contains("<<'AZPROXY_END_1111111111111111'"), "the end word is quoted, so nothing in the bundle is expanded: {script}");
        assert!(script.contains("apply \"$ROOT/control/incoming.txt\" --root \"$ROOT\" </dev/null"), "{script}");
        assert!(script.contains("trap 'rm -rf \"$TMP\"' EXIT") && script.contains("az_rm \"$ROOT/control/incoming.txt\""), "{script}");
        assert!(script.contains("AZ-ERROR=not-installed") && !script.contains("systemctl"), "no restart unless it was asked for: {script}");
        let with = apply_script(bundle, &Instance::default(), true, &mut SeqRng::new(&[0x11; 16])).unwrap();
        assert!(with.contains("grep -qF 'sudo systemctl restart azproxy'") && with.contains("$SUDO systemctl restart azproxy.service"), "{with}");
    }

    #[test]
    fn a_bundle_that_holds_the_end_word_gets_another_one_and_a_random_source_that_runs_dry_is_a_failure() {
        let bundle = "azproxy-records 1\nAZPROXY_END_1111111111111111\n";
        let mut rng = SeqRng::new(&[0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x22, 0x22, 0x22, 0x22, 0x22, 0x22, 0x22, 0x22]);
        let script = apply_script(bundle, &Instance::default(), false, &mut rng).unwrap();
        assert!(script.contains("<<'AZPROXY_END_2222222222222222'"), "{script}");
        let failure = apply_script(bundle, &Instance::default(), false, &mut SeqRng::new(&[0x11; 8])).unwrap_err();
        assert_eq!(failure.exit, 1, "{}", failure.message);
        assert_eq!(apply_script(&"x".repeat(crate::records::MAX_BUNDLE_BYTES + 1), &Instance::default(), false, &mut OsRng).unwrap_err().exit, 64);
    }

    #[test]
    fn what_the_proxy_said_about_each_record_is_printed_with_the_name_of_the_proxy() {
        let said = "AZ-RC=0\nAZ-LINE=applied proxy seq 7: 1 settings written; they take effect when the proxy starts again\nAZ-LINE=1 applied, 0 refused\nAZ-LINE=the settings are read when the proxy starts again: sudo systemctl restart azproxy\nAZ-RESTARTED=yes\nAZ-STATE=changed\n";
        let (result, ssh, out, err) = sent(vec![output(0, said, "")], true);
        let delivered = result.unwrap();
        assert!(delivered.restarted && delivered.lines.len() == 3, "{delivered:?}");
        assert!(out.contains("web: applied proxy seq 7: 1 settings written") && out.contains("web: 1 applied, 0 refused") && out.contains("web: the proxy was restarted"), "{out}");
        assert!(err.contains("[1/2]") && err.contains("[2/2]"), "{err}");
        assert_eq!(ssh.scripts().len(), 1);
        assert!(ssh.copies().is_empty(), "the bundle is in the script, no file goes over");
    }

    #[test]
    fn a_record_the_proxy_refused_and_another_failure_are_told_apart() {
        let (refused, _, out, _) = sent(vec![output(0, "AZ-RC=2\nAZ-LINE=refused: the signature does not verify (record-signature)\nAZ-LINE=0 applied, 1 refused\nAZ-STATE=changed\n", "")], false);
        let refused = refused.unwrap_err();
        // the code and the sentence of the server travel in the failure: the row of the server says them, not "the lines above"
        assert_eq!((refused.exit, refused.code.as_str(), refused.message.as_str()), (2, "record-signature", "the signature does not verify"));
        assert!(out.contains("web: refused: the signature does not verify (record-signature)"), "{out}");
        let full = "AZ-RC=2\nAZ-LINE=applied proxy seq 7: one\nAZ-LINE=refused: a.test needs 90 MB (12 are left) (pin-budget-exceeded)\nAZ-LINE=1 applied, 1 refused\n";
        let full = sent(vec![output(0, full, "")], false).0.unwrap_err();
        assert_eq!(full.message, "a.test needs 90 MB (12 are left)");
        assert!(matches!(crate::outcome::failed::<()>(&full), crate::outcome::Answer::Refused(reason) if reason.why == crate::outcome::Cause::PinBudget));
        let (failed, _, out, _) = sent(vec![output(0, "AZ-RC=74\nAZ-LINE=azproxy: the disk is full\nAZ-STATE=changed\n", "")], false);
        let failed = failed.unwrap_err();
        assert_eq!(failed.exit, 1);
        assert!(failed.message.contains("74") && failed.message.contains("the disk is full") && out.contains("the disk is full"), "{}", failed.message);
        let (missing, ..) = sent(vec![output(40, "", "AZ-ERROR=not-installed\n")], false);
        assert_eq!(missing.unwrap_err().code, "not-installed");
    }

    #[test]
    fn a_record_that_was_signed_a_moment_ago_and_that_the_proxy_took_for_an_old_one_is_a_refusal() {
        let said = "AZ-RC=0\nAZ-LINE=refused: seq 1800000000 is not above 1800000000, which was applied already (record-replayed)\nAZ-LINE=0 applied, 0 refused\nAZ-STATE=changed\n";
        let (result, _, out, _) = sent(vec![output(0, said, "")], false);
        let failure = result.unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (2, "record-replayed"));
        assert!(failure.message.contains("the change did not happen") && failure.message.contains("run the command again"), "{}", failure.message);
        assert!(out.contains("web: refused: seq 1800000000 is not above"), "the line of the proxy is still printed: {out}");
    }

    #[test]
    fn a_proxy_that_trusts_nobody_says_so_in_the_lines() {
        let (result, _, out, _) = sent(vec![output(0, "AZ-RC=2\nAZ-LINE=azproxy: this proxy trusts no owner key yet: run azproxy trust with the public control key of the owner\nAZ-STATE=changed\n", "")], false);
        let failure = result.unwrap_err();
        assert_eq!(failure.exit, 2);
        assert!(failure.message.contains("run azproxy trust"), "{}", failure.message);
        assert!(out.contains("run azproxy trust"), "{out}");
    }

    #[test]
    fn an_unknown_proxy_and_a_host_key_that_changed_send_nothing() {
        let dir = TempDir::new("azproxy-issue-home");
        let home = Home::new(dir.path());
        let ssh = Scripted::new(1);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let failure = deliver(&ssh, &home, "nope", "x", false, &mut OsRng, &mut out, &mut err).unwrap_err();
        assert!(failure.message.contains("nope"), "{}", failure.message);
        assert!(ssh.scripts().is_empty());
        home.save_record(&record()).unwrap();
        pin(&home.known_hosts(), &Scripted::new(2).key).unwrap();
        let failure = deliver(&ssh, &home, "web", "x", false, &mut OsRng, &mut out, &mut err).unwrap_err();
        assert_eq!(failure.exit, 77, "{}", failure.message);
        assert!(ssh.scripts().is_empty(), "nothing was sent to a server that is not the one that was confirmed");
    }
}

#[cfg(feature = "install")]
mod instance {
    use azul_crypto::rng::testing::SeqRng;

    use crate::{issue::remote_issue::apply_script, unit::Instance};

    #[test]
    fn the_apply_script_of_an_instance_uses_its_own_user_folder_and_service() {
        let two = Instance::new(Some("two")).unwrap();
        let script = apply_script("azproxy-records 1\n{\"v\":1}\nsig 00ff\n", &two, true, &mut SeqRng::new(&[0x11; 16])).unwrap();
        for line in ["AS='runuser -u azproxy-two --'", "AS='sudo -n -u azproxy-two'", "ROOT='/var/lib/azproxy-two'\n", "az_dir \"$ROOT/control\"", "$SUDO systemctl restart azproxy-two.service"] {
            assert!(script.contains(line), "{line:?}\n{script}");
        }
        for never in ["azproxy.service", "u azproxy --", "u azproxy'", "ROOT='/var/lib/azproxy'\n"] {
            assert!(!script.contains(never), "{never:?}\n{script}");
        }
    }
}

#[test]
fn eight_commands_that_sign_for_one_proxy_at_the_same_moment_never_give_one_number_to_two_records() {
    let dir = TempDir::new("azproxy-issue");
    let (owner, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    let now = 1_800_000_000;
    let numbers: Vec<Vec<u64>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (file, secret) = (&file, &secret);
                let owner = &owner;
                scope.spawn(move || {
                    (0..3)
                        .map(|_| {
                            let bundle = issue(secret, &crate::records::ForServer::alone(PROXY), file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
                            opened(owner, &bundle, now)[0].seq
                        })
                        .collect()
                })
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap()).collect()
    });
    let mut all: Vec<u64> = numbers.iter().flatten().copied().collect();
    all.sort_unstable();
    assert_eq!(all, (now..now + 24).collect::<Vec<u64>>(), "24 records for one counter: 24 numbers, each one above the one before");
    for own in &numbers {
        assert!(own.windows(2).all(|pair| pair[0] < pair[1]), "a command sees its own numbers rise: {own:?}");
    }
}

#[test]
fn records_signed_with_days_name_their_end_and_a_number_of_days_that_is_none_is_refused() {
    let dir = TempDir::new("azproxy-issue");
    let (owner, secret) = keys();
    let file = dir.path().join("issued").join("p.txt");
    let now = 1_800_000_000;
    let plain = issue(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], now, &mut OsRng).unwrap();
    assert_eq!(opened(&owner, &plain, now)[0].until, None);
    for days in [1u64, 90, 366] {
        let text = issue_valid(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org"), removal("b.example.org")], now, Some(days), &mut OsRng).unwrap();
        let records = opened(&owner, &text, now);
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|record| record.until == Some(now + days * 86_400)), "{days}: {records:?}");
    }
    let before = std::fs::read_to_string(&file).unwrap();
    for days in [0u64, 367, u64::MAX] {
        let failure = issue_valid(&secret, &crate::records::ForServer::alone(PROXY), &file, vec![removal("a.example.org")], now, Some(days), &mut OsRng).unwrap_err();
        assert_eq!(failure.exit, 64, "{days}");
        assert!(failure.message.contains("from 1 to 366"), "{}", failure.message);
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "no counter was taken by a record that was not signed");
}

#[test]
fn the_days_a_record_is_valid_are_a_setting_that_a_proxy_record_can_carry() {
    assert_eq!(settings_of(&["record-days=90"]).unwrap(), [("record-days".to_string(), 90)]);
    for word in ["record-days=0", "record-days=367"] {
        assert_eq!(settings_of(&[word]).unwrap_err().exit, 64, "{word}");
    }
}
