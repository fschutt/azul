//! The Go-live page's shared parts: its screens and what each fetches, the calls' words (what a
//! confirm runs again and the job markers name) read back into the same call, a plan's request,
//! and that every change has words of its own. No window.

use super::*;

fn round_trip(c: Call) {
    let args = c.args();
    assert_eq!(args[0], "golive");
    let words: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    assert_eq!(Call::of_words(&words), Some(c.clone()), "{args:?}");
    // the runner reads the same words as the same call
    assert_eq!(
        crate::runner::Call::of_args(&args),
        Some(crate::runner::Call::GoLive(c)),
        "{args:?}"
    );
}

#[test]
fn every_call_reads_back_from_its_words() {
    for c in [
        Call::Boot,
        Call::SaveMedia {
            slug: "generic-x86-v1".into(),
            version: "v3".into(),
            artifact: "iso".into(),
            dest: "/Users/x/My Downloads/a.iso".into(),
        },
        Call::SaveConfigDisk { server: "s2".into(), dest: "/tmp/x.img".into() },
        Call::CertState,
        Call::CertCheck { zone: None },
        Call::CertCheck { zone: Some("acme.example.net".into()) },
        Call::CertEnable { dry_run: true },
        Call::CertEnable { dry_run: false },
        Call::Workers,
        Call::WorkerPush { worker: Worker::TokenServer, dry_run: true },
        Call::WorkerDeploy { worker: Worker::Watcher, bundle: None, dry_run: false },
        Call::WorkerDeploy { worker: Worker::TokenServer, bundle: Some("/b/build".into()), dry_run: true },
        Call::WorkerSetting { worker: Worker::TokenServer, name: "domain".into(), value: "t.example.net".into() },
        Call::WorkerSetting { worker: Worker::Watcher, name: "DOWN_SECS".into(), value: String::new() },
        Call::DnsSync { dry_run: true },
        Call::DnsRdns { dry_run: false },
        Call::Payments,
        Call::PaymentsMode { id: "stripe".into(), mode: Some("test".into()) },
        Call::PaymentsMode { id: "gocardless".into(), mode: None },
        Call::PaymentsPublic { key: "pk_test_1".into() },
        Call::PaymentsPublic { key: String::new() },
        Call::WebhookTest { id: "stripe".into() },
        Call::CashKey,
        Call::SecretSet { key: "token-server.challenge_zone_token".into() },
        Call::Backups,
        Call::BackupNow,
        Call::BackupDrill,
        Call::BackupSchedule { at: "03:30".into(), keep_days: 30, dry_run: true },
        Call::Drill,
        Call::DrillStep { step: DrillStep::Seed, node: Some("n1".into()), dry_run: false },
        Call::DrillStep { step: DrillStep::Restore, node: None, dry_run: true },
        Call::DrillStep { step: DrillStep::Cleanup, node: None, dry_run: false },
        Call::DrillStep { step: DrillStep::ReadBack, node: None, dry_run: false },
        Call::Vouchers {
            request: azctl::api::VoucherRequest { tier: Some("1TB".into()), months: 12, value_cents: 0, count: 10 },
            pdf: "/tmp/v.pdf".into(),
            dry_run: true,
        },
        Call::Vouchers {
            request: azctl::api::VoucherRequest { tier: None, months: 0, value_cents: 5000, count: 1 },
            pdf: "/tmp/v.pdf".into(),
            dry_run: false,
        },
    ] {
        round_trip(c);
    }
}

#[test]
fn words_that_are_no_call_read_as_none() {
    for w in [
        vec!["nothing"],
        vec!["cert-enable"],
        vec!["worker-push", "meet", "--yes"],
        vec!["dns-sync"],
        vec!["backup-schedule", "03:30", "many", "--yes"],
        vec!["drill-step", "dance"],
        vec!["boot", "--yes"],
    ] {
        assert_eq!(Call::of_words(&w), None, "{w:?}");
    }
}

#[test]
fn a_secret_is_never_one_of_a_calls_words() {
    let c = Call::SecretSet { key: "cloudflare.token".into() };
    assert_eq!(c.args(), vec!["golive", "secret-set", "cloudflare.token"]);
}

#[test]
fn a_plans_request_carries_the_words_without_the_flag_the_plan_and_the_run_add() {
    let r = request(Plan::WorkerDeploy, &Call::WorkerDeploy { worker: Worker::TokenServer, bundle: None, dry_run: true });
    assert_eq!(r.args, vec!["golive", "worker-deploy", "token-server"]);
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert_eq!(r.run_args().last().map(String::as_str), Some("--yes"));
    assert_eq!(r.label(), "golive worker-deploy");
    // the confirmed run reads back as the run
    let run: Vec<&str> = r.run_args()[1..].iter().map(String::as_str).collect();
    assert_eq!(
        Call::of_words(&run),
        Some(Call::WorkerDeploy { worker: Worker::TokenServer, bundle: None, dry_run: false })
    );
}

#[test]
fn every_change_and_every_started_call_has_words_of_its_own() {
    crate::l10n::in_english();
    for p in [
        Plan::CertEnable,
        Plan::WorkerPush,
        Plan::WorkerDeploy,
        Plan::DnsSync,
        Plan::DnsRdns,
        Plan::BackupSchedule,
        Plan::DrillRestore,
        Plan::DrillCleanup,
        Plan::Vouchers,
    ] {
        let words = action_words(p.label()).unwrap_or_default();
        assert!(!words.is_empty() && !words.starts_with("azctl-"), "{}: {words}", p.label());
        assert_eq!(crate::ui::action_words(p.label()), words);
    }
    for c in [
        Call::WorkerSetting { worker: Worker::Watcher, name: "domain".into(), value: String::new() },
        Call::PaymentsMode { id: "stripe".into(), mode: None },
        Call::PaymentsPublic { key: String::new() },
        Call::SecretSet { key: "x.y".into() },
        Call::DrillStep { step: DrillStep::Copy, node: None, dry_run: false },
        Call::CashKey,
    ] {
        let words = action_words(c.command()).unwrap_or_default();
        assert!(!words.is_empty() && !words.starts_with("azctl-"), "{}: {words}", c.command());
    }
    for key in [MEDIA_KEY, CONFIG_DISK_KEY, CERT_CHECK_KEY, EXPORT_KEY, BACKUP_DRILL_KEY, &webhook_key("stripe")] {
        let words = job_words(key).unwrap_or_default();
        assert!(!words.is_empty() && !words.starts_with("azctl-"), "{key}: {words}");
    }
    assert_eq!(job_words("status"), None);
}

#[test]
fn the_page_has_a_sub_page_per_screen_in_order_and_each_fetches_its_reads() {
    assert_eq!(SECTIONS.len(), Screen::ALL.len());
    for (i, sc) in Screen::ALL.iter().enumerate() {
        assert_eq!(sc.index(), i);
        assert_eq!(Screen::at(i), *sc);
        assert_eq!(sc.act(), Act::Section(Page::GoLive, i));
    }
    assert_eq!(Page::GoLive.sections().len(), Screen::ALL.len());
    let mut f = Filters::default();
    let keys = |f: &Filters| fetches(f).into_iter().map(|x| x.key).collect::<Vec<_>>();
    f.golive_tab = Screen::Boot.index();
    assert_eq!(keys(&f), vec![BOOT_KEY, IMAGES_KEY]);
    f.golive_tab = Screen::Dns.index();
    assert_eq!(keys(&f), vec![DNS_KEY, RDNS_KEY]);
    // the DNS reads are plans: they change nothing
    assert!(fetches(&f).iter().all(|x| x.args.last().map(String::as_str) == Some("--dry-run")));
    f.golive_tab = Screen::Vouchers.index();
    assert_eq!(keys(&f), vec![VOUCHERS_KEY, PAYMENTS_KEY]);
    // every read is a typed call of the library, or a command the runner reads typed
    for i in 0..Screen::ALL.len() {
        f.golive_tab = i;
        for x in fetches(&f) {
            if x.args[0] == "golive" {
                assert!(crate::runner::Call::of_args(&x.args).is_some(), "{:?}", x.args);
            }
        }
    }
}

#[test]
fn a_fields_text_is_kept_and_a_secret_field_empties() {
    let mut st = State::default();
    st.set(GField::CertZoneToken, "secret");
    st.set(GField::PaySecret("stripe", "secret_key"), "rk_test_1");
    assert_eq!(st.get(GField::CertZoneToken), "secret");
    st.clear(GField::CertZoneToken);
    assert_eq!(st.get(GField::CertZoneToken), "");
    assert_eq!(st.get(GField::PaySecret("stripe", "secret_key")), "rk_test_1");
    assert_eq!(st.get(GField::PaySecret("stripe", "webhook_secret")), "");
}

/// The Setup checklist reads every screen's state with one list: each slot once, every screen's
/// reads in it.
#[test]
fn the_checklist_fetches_every_screens_reads_once() {
    let all = all_fetches();
    let mut keys: Vec<&str> = all.iter().map(|x| x.key.as_str()).collect();
    let n = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), n, "a slot twice");
    for key in [BOOT_KEY, CERT_KEY, WORKERS_KEY, DNS_KEY, PAYMENTS_KEY, BACKUPS_KEY, DRILL_KEY, VOUCHERS_KEY] {
        assert!(keys.contains(&key), "{key}");
    }
}
