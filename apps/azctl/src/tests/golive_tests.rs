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
        Call::SecretsSet { file: "cloudflare".into() },
        Call::Backups,
        Call::BackupNow,
        Call::BackupDrill,
        Call::BackupSchedule { at: "03:30".into(), keep_days: 30, dry_run: true },
        Call::BackupRestore {
            file: None,
            sha256: None,
            maker: None,
            old_master: OldMaster::Needed,
            dry_run: true,
        },
        Call::BackupRestore {
            file: Some("/Users/x/Azlin backups/turso-trial-2026-10-29.azlb".into()),
            sha256: None,
            maker: None,
            old_master: OldMaster::Needed,
            dry_run: false,
        },
        Call::BackupRestore {
            file: Some("/Users/x/Azlin backups/turso-trial-2026-10-29.azlb".into()),
            sha256: Some("ab".repeat(32)),
            maker: None,
            old_master: OldMaster::Needed,
            dry_run: false,
        },
        Call::BackupRestore {
            file: Some("/Users/x/Azlin backups/turso-trial-2026-10-29.azlb".into()),
            sha256: Some("ab".repeat(32)),
            maker: Some("0123456789abcdef".into()),
            old_master: OldMaster::Needed,
            dry_run: false,
        },
        Call::BackupRestore {
            file: Some("/Users/x/Azlin backups/turso-trial-2026-10-29.azlb".into()),
            sha256: Some("ab".repeat(32)),
            maker: Some("0123456789abcdef".into()),
            old_master: OldMaster::Lost,
            dry_run: false,
        },
        Call::BackupRestore {
            file: Some("/Users/x/Azlin backups/turso-trial-2026-10-29.azlb".into()),
            sha256: Some("ab".repeat(32)),
            maker: None,
            old_master: OldMaster::Lost,
            dry_run: false,
        },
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
    let many = Call::SecretsSet { file: "cloudflare".into() };
    assert_eq!(many.args(), vec!["golive", "secrets-set", "cloudflare"]);
}

/// A1-3 and X-AR4-31: every call of the screens that writes the secrets store is one thing per
/// environment for the job book, whichever of them it is.
#[test]
fn a1_3_every_secret_write_of_the_screens_is_one_flight() {
    let flight = |c: &Call| crate::jobs::flight_of_words(&c.args(), Some("trial"));
    let first = flight(&Call::SecretSet { key: "cloudflare.token".into() });
    assert_eq!(first, flight(&Call::SecretSet { key: "token-server.provider_stripe_secret_key".into() }));
    assert_eq!(first, flight(&Call::SecretsSet { file: "cloudflare".into() }));
    assert_eq!(first, flight(&Call::CashKey));
    assert_ne!(first, flight(&Call::BackupNow));
    assert_ne!(first, crate::jobs::flight_of_words(&Call::CashKey.args(), Some("live")));
    // the Setup page's writes of the same store are the same flight
    let setup = |c: crate::setup::calls::SetupCall| crate::jobs::flight_of_words(&c.args(), Some("trial"));
    assert_eq!(first, setup(crate::setup::calls::SetupCall::SecretSet { key: "x.y".into() }));
    assert_eq!(first, setup(crate::setup::calls::SetupCall::SecretsSet));
}

#[test]
fn a_plans_request_carries_the_words_without_the_flag_the_plan_and_the_run_add() {
    let r = request(Plan::WorkerDeploy, &Call::WorkerDeploy { worker: Worker::TokenServer, bundle: None, dry_run: true });
    assert_eq!(r.args, vec!["golive", "worker-deploy", "token-server"]);
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert_eq!(r.run_args().last().map(String::as_str), Some("--yes"));
    assert_eq!(r.label(), "golive worker-deploy");
    // the confirmed run reads back as the run
    let args = r.run_args();
    let run: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    assert_eq!(
        Call::of_words(&run),
        Some(Call::WorkerDeploy { worker: Worker::TokenServer, bundle: None, dry_run: false })
    );
}

#[test]
fn every_change_and_every_started_call_has_words_of_its_own() {
    let _words = crate::l10n::in_english();
    for p in [
        Plan::CertEnable,
        Plan::WorkerPush,
        Plan::WorkerDeploy,
        Plan::DnsSync,
        Plan::DnsRdns,
        Plan::BackupSchedule,
        Plan::BackupRestore,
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
        Call::SecretsSet { file: "x".into() },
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
fn every_screen_is_a_sub_page_and_a_line_of_the_setup_page_and_reads_its_own() {
    for sc in Screen::ALL {
        let i = crate::setup::section_of(sc.id()).unwrap_or_else(|| panic!("{} is no sub-page", sc.id()));
        assert_eq!(sc.act(), Act::Section(Page::Setup, i));
        assert_eq!(Screen::of_id(sc.id()), Some(sc));
        assert!(crate::setup::screens().iter().any(|x| x.id == sc.id()), "{}", sc.id());
        let line = crate::setup::steps().into_iter().find(|st| st.id == sc.id()).unwrap();
        assert_eq!(line.required, sc != Screen::Vouchers, "{}", sc.id());
        assert_eq!(line.opens, crate::setup::Opens::Screen(sc.id()));
        // every read is a typed call of the library, or a command the runner reads typed
        for x in screen_fetches(sc) {
            if x.args[0] == "golive" {
                assert!(crate::runner::Call::of_args(&x.args).is_some(), "{:?}", x.args);
            }
        }
    }
    let keys = |sc| screen_fetches(sc).into_iter().map(|x| x.key).collect::<Vec<_>>();
    assert_eq!(keys(Screen::Boot), vec![BOOT_KEY, IMAGES_KEY]);
    assert_eq!(keys(Screen::Dns), vec![DNS_KEY, RDNS_KEY]);
    assert_eq!(keys(Screen::Vouchers), vec![VOUCHERS_KEY, PAYMENTS_KEY]);
    // the DNS reads are plans: they change nothing
    assert!(screen_fetches(Screen::Dns).iter().all(|x| x.args.last().map(String::as_str) == Some("--dry-run")));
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

/// What the button for a restore asks for: the newest backup.
fn the_newest_backup() -> ActionRequest {
    let call = Call::BackupRestore {
        file: None,
        sha256: None,
        maker: None,
        old_master: OldMaster::Needed,
        dry_run: true,
    };
    request(Plan::BackupRestore, &call)
}

/// TESTREVIEW27 (golive_tests.rs:56): the confirmed restore runs the export file its plan opened,
/// never the newest one again (an export that arrived between the plan and the confirm is not
/// what was confirmed). The plan names its file and the file's SHA-256 (prices_tests.rs:457: the
/// same name holding other bytes since is refused by azctl); the confirm's run carries both, and
/// its words read back as the call with that file and digest.
#[test]
fn restore_runs_the_file_its_plan_named() {
    let request = the_newest_backup();
    assert_eq!(request.plan_args(), ["golive", "backup-restore", "--dry-run"]);
    let file = "/Users/x/Azlin backups/turso-trial-2026-10-29.azlb";
    let sha = "5e".repeat(32);
    let plan = crate::model::ActionDoc {
        dry_run: true,
        details: serde_json::json!({ "file": file, "sha256": sha, "made_at": 1_793_232_000 }),
        ..crate::model::ActionDoc::default()
    };
    let run = request.planned(&plan).run_args();
    assert_eq!(run, ["golive", "backup-restore", file, sha.as_str(), "--yes"]);
    let words: Vec<&str> = run[1..].iter().map(String::as_str).collect();
    assert_eq!(
        Call::of_words(&words),
        Some(Call::BackupRestore {
            file: Some(file.into()),
            sha256: Some(sha.clone()),
            maker: None,
            old_master: OldMaster::Needed,
            dry_run: false,
        })
    );
    // a plan that names no file runs as it was planned
    let none = request.planned(&crate::model::ActionDoc::default()).run_args();
    assert_eq!(none, ["golive", "backup-restore", "--yes"]);
}

/// A server made the export: the confirm says so with its key, and the confirmed run names that key
/// to azctl, which refuses the export without it.
#[test]
fn the_restore_of_a_servers_backup_carries_the_maker_the_confirm_named() {
    let _words = crate::l10n::in_english();
    let request = the_newest_backup();
    let file = "/Users/x/Azlin backups/turso-trial-2026-10-29.azlb";
    let sha = "5e".repeat(32);
    let maker = "0123456789abcdef";
    let warning = format!("this computer did not make the backup: it is signed by the server n1 (key {maker}).");
    let plan = crate::model::ActionDoc {
        dry_run: true,
        warnings: vec![warning.clone()],
        details: serde_json::json!({ "file": file, "sha256": sha, "maker": maker, "made_at": 1_793_232_000 }),
        ..crate::model::ActionDoc::default()
    };
    assert!(crate::ui::confirm_text(&plan, false).contains(&warning));
    let run = request.planned(&plan).run_args();
    assert_eq!(run, ["golive", "backup-restore", file, sha.as_str(), maker, "--yes"]);
    let words: Vec<&str> = run[1..].iter().map(String::as_str).collect();
    assert_eq!(
        Call::of_words(&words),
        Some(Call::BackupRestore {
            file: Some(file.into()),
            sha256: Some(sha.clone()),
            maker: Some(maker.into()),
            old_master: OldMaster::Needed,
            dry_run: false,
        })
    );
}

/// Another token master signed the servers of the export: the confirm says what follows, and the
/// confirmed run tells azctl that the right one is lost. Without that word azctl refuses it.
#[test]
fn a_restore_with_another_token_master_carries_that_the_right_one_is_lost() {
    let _words = crate::l10n::in_english();
    let file = "/Users/x/Azlin backups/turso-trial-2026-10-29.azlb";
    let sha = "5e".repeat(32);
    let warning = "the token master in this computer's keychain signed none of the servers (2) in the backup.";
    let plan = |old_master: &str| crate::model::ActionDoc {
        dry_run: true,
        warnings: vec![warning.to_string()],
        details: serde_json::json!({ "file": file, "sha256": sha, "maker": null, "old_master": old_master }),
        ..crate::model::ActionDoc::default()
    };
    assert!(crate::ui::confirm_text(&plan("lost"), false).contains(warning));
    let run = the_newest_backup().planned(&plan("lost")).run_args();
    assert_eq!(run, ["golive", "backup-restore", file, sha.as_str(), "-", "token-master-lost", "--yes"]);
    let words: Vec<&str> = run[1..].iter().map(String::as_str).collect();
    assert_eq!(
        Call::of_words(&words),
        Some(Call::BackupRestore {
            file: Some(file.into()),
            sha256: Some(sha.clone()),
            maker: None,
            old_master: OldMaster::Lost,
            dry_run: false,
        })
    );
    let run = the_newest_backup().planned(&plan("needed")).run_args();
    assert_eq!(run, ["golive", "backup-restore", file, sha.as_str(), "--yes"]);
}
