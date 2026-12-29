//! The sources, against a fake SSH and fake seams.

use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};

use azul_storage::transport::{HttpCall, HttpReply, Transport};

use azlin_metrics::{host::MAIL_PORTS, Kind, Limits, Sample, Store};

use super::{
    source::{collect_all, collect_parallel, with_label, Collected, Context, Gap, GapKind, Part, Source},
    source_domains::{days_until, role_code, samples_of, DomainsSource, Expiry, NoExpiry, RdapExpiry},
    source_drive::{self, DriveSource},
    source_mail::{self, MailSource},
    source_other::{page_readings, runner_readings, NoPages, NoRunners, NoStorage, NoWatch, PageReading, PagesApi, PagesSource, Reach, RunnerReading, RunnersApi, RunnersSource, StorageApi, StorageReading, StorageSource, WatchApi, WatchSource, WorkspaceSource},
    source_server::{self, Sampler, ServerSource},
    testkit::{ok, target, FakeSsh, Ports, NOW},
};
use crate::{
    admin_model::sample,
    dns::{Kind as Dns, StaticDns},
    dns_records::{Expected, Need, Role, State},
    mesh::{Machine, MachineKind, MachineState, UpdateState},
    runs::{Run, RunJob, RunState},
    site_day::{Certificate, SiteDay},
    words::{Outcome, Words},
};

fn value(samples: &[Sample], name: &str, label: Option<(&str, &str)>) -> Option<f64> {
    samples.iter().find(|s| s.key.name == name && label.is_none_or(|(k, v)| s.key.label(k) == Some(v))).map(|s| s.value)
}

const HOST_TEXT: &str = "AZ-BEGIN stat1\ncpu  100 0 100 800 0 0 0 0\nAZ-END stat1\nAZ-BEGIN stat2\ncpu  150 0 150 900 0 0 0 0\nAZ-END stat2\nAZ-BEGIN loadavg\n0.5 0.4 0.3 1/2 3\nAZ-END loadavg\n\
    AZ-BEGIN units\nstalwart.service active\nAZ-END units\nAZ-BEGIN ss\nLISTEN 0 1 0.0.0.0:25 0.0.0.0:*\nAZ-END ss\n";

#[test]
fn a_server_gives_its_numbers_with_its_id_and_that_it_answered() {
    let ssh = Arc::new(FakeSsh::says(HOST_TEXT));
    let source = ServerSource::new("srv-1", ssh.clone(), target(), true);
    let got = source.collect(&Context::at(NOW));
    assert_eq!(got.gaps, Vec::new());
    assert_eq!(value(&got.samples, "server.cpu.pct", Some(("server", "srv-1"))), Some(50.0));
    assert_eq!(value(&got.samples, "server.reach.down", Some(("server", "srv-1"))), Some(0.0));
    assert!(value(&got.samples, "server.reach.ms", None).is_some());
    assert_eq!(value(&got.samples, "mail.port.closed", Some(("port", "443"))), Some(1.0));
    assert!(got.samples.iter().all(|s| s.key.label("server") == Some("srv-1")));
    // a mail server reads its three services
    let script = &ssh.calls()[0];
    for unit in source_server::MAIL_UNITS {
        assert!(script.contains(unit), "{unit}");
    }
}

#[test]
fn a_server_that_does_not_answer_is_a_sample_and_a_gap_never_a_zero() {
    let ssh = Arc::new(FakeSsh::new(|_| Err(Words::new("azworkspace-ssh-timeout"))));
    let got = ServerSource::new("srv-1", ssh, target(), false).collect(&Context::at(NOW));
    assert_eq!(got.samples.len(), 1);
    assert_eq!(value(&got.samples, "server.reach.down", None), Some(2.0));
    assert_eq!(got.gaps.len(), 1);
    assert_eq!(got.gaps[0].kind, GapKind::Unreachable);
    assert_eq!(got.gaps[0].why.key, "azworkspace-ssh-timeout");
}

#[test]
fn a_server_that_answers_with_nothing_readable_is_to_look_at_not_down() {
    let ssh = Arc::new(FakeSsh::says("sh: 1: not found\n"));
    let got = ServerSource::new("srv-1", ssh, target(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "server.reach.down", None), Some(1.0));
    assert_eq!(got.gaps[0].kind, GapKind::NotAvailable);
}

#[test]
fn the_check_and_the_timer_script_name_the_program_and_its_user() {
    for script in [source_server::dump_script(7), source_server::check_script()] {
        assert!(script.contains("/usr/local/bin/azdrive") && script.contains("runuser -u azlin-monitor"), "{script}");
        assert!(script.contains("AZ-SAMPLER=missing") && script.contains("AZ-SAMPLER=none"));
    }
    assert!(source_server::dump_script(1_800_000_000).contains("monitor dump --since 1800000000"));
    let install = source_server::install_script();
    assert!(install.contains("monitor print-unit") && install.contains("monitor print-timer"));
    assert!(install.contains("enable --now azlin-monitor.timer"));
    assert!(install.contains("install -d -m 0755 -o root -g root /var/lib/azlin\n"), "the folder of the other two units keeps its owner");
    assert!(!install.contains("rm "), "the install deletes nothing");
}

#[test]
fn the_state_of_the_timer_is_read_from_what_check_prints() {
    assert_eq!(source_server::parse_check("STATE=ok\nSERIES=5\n"), Sampler::Ok);
    assert_eq!(source_server::parse_check("STATE=stale\n"), Sampler::Stale);
    assert_eq!(source_server::parse_check("STATE=none\n"), Sampler::None);
    assert_eq!(source_server::parse_check("AZ-SAMPLER=missing\n"), Sampler::Missing);
    assert_eq!(source_server::parse_check("AZ-SAMPLER=none\n"), Sampler::None);
    assert_eq!(source_server::parse_check(""), Sampler::Old);
    assert_eq!(source_server::parse_check("AZ-SAMPLER=old\n"), Sampler::Old);
    assert!(source_server::sampler_gap("srv-1", Sampler::Ok).is_none());
    let gap = source_server::sampler_gap("srv-1", Sampler::Missing).unwrap();
    assert_eq!((gap.what.as_str(), gap.kind), ("history", GapKind::NotAvailable));
    assert_eq!(gap.why.key, "azworkspace-gap-sampler-missing");
}

fn dump_of(count: u64, from: u64) -> String {
    let mut text = String::from("AZ-MONITOR=1\nAZ-NOW=1\n");
    for i in 0..count {
        text.push_str(&format!("{{\"r\":\"p\",\"t\":{},\"n\":\"server.cpu.pct\",\"l\":{{}},\"k\":\"g\",\"v\":{}.0}}\n", from + i * 60, i));
    }
    text.push_str(&format!("AZ-COUNT={count}\nAZ-TRUNCATED=0\n"));
    text
}

#[test]
fn a_backfill_reads_what_the_timer_wrote_with_the_label_of_the_server() {
    let ssh = FakeSsh::says(&dump_of(10, NOW - 3600));
    let mut store = Store::standard();
    let report = source_server::backfill(&ssh, &target(), "srv-1", &mut store, 0, NOW).unwrap();
    assert_eq!((report.lines, report.skipped, report.sampler), (10, 0, None));
    assert_eq!(report.newest, NOW - 3600 + 9 * 60);
    assert_eq!(store.iter().next().unwrap().0.label("server"), Some("srv-1"));
    assert!(ssh.calls()[0].contains("--since 0"));
}

#[test]
fn a_long_history_is_read_in_pages() {
    let ssh = FakeSsh::new(|script| {
        let since: u64 = script.split("--since ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse().ok()).unwrap();
        let first = if since == 0 { NOW - 7200 } else { since + 60 };
        let mut text = dump_of(5, first);
        if since < NOW - 7200 + 60 {
            text = text.replace("AZ-TRUNCATED=0", "AZ-TRUNCATED=1");
        }
        Ok(ok(&text))
    });
    let mut store = Store::standard();
    let report = source_server::backfill(&ssh, &target(), "srv-1", &mut store, 0, NOW).unwrap();
    assert_eq!(report.lines, 10, "two pages, the second one is the last");
    assert_eq!(ssh.calls().len(), 2);
}

#[test]
fn a_server_without_the_timer_has_no_history_and_the_page_says_so() {
    for (text, expected) in [("AZ-SAMPLER=missing\n", Sampler::Missing), ("AZ-SAMPLER=none\n", Sampler::None), ("", Sampler::Old)] {
        let mut store = Store::standard();
        let report = source_server::backfill(&FakeSsh::says(text), &target(), "srv-1", &mut store, 0, NOW).unwrap();
        assert_eq!(report.sampler, Some(expected));
        assert!(store.is_empty());
    }
    let mut store = Store::standard();
    let error = source_server::backfill(&FakeSsh::new(|_| Err(Words::new("azworkspace-ssh-timeout"))), &target(), "srv-1", &mut store, 0, NOW).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-timeout");
}

#[test]
fn the_mail_script_reads_the_queue_and_the_certificate_and_refuses_a_bad_host() {
    let script = source_mail::script("mail.example.org").unwrap();
    assert!(script.contains("cli query QueuedMessage") && script.contains("openssl s_client") && script.contains("-servername 'mail.example.org'"));
    for bad in ["", "a b", "x'; reboot; '", "$(id)", "a/b"] {
        assert!(source_mail::script(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn the_queue_and_the_days_of_the_certificate_are_read() {
    let got = source_mail::parse("QUEUE=12\nCERT_END=1810000000\nNOW=1800000000\n", "srv-1", &Limits::default());
    assert_eq!(value(&got.samples, "mail.queue.length", None), Some(12.0));
    let days = value(&got.samples, "mail.cert.days", None).unwrap();
    assert!((days - 10_000_000.0 / 86_400.0).abs() < 1e-6, "{days}");
    assert!(got.gaps.is_empty());
}

#[test]
fn a_queue_the_tool_cannot_count_is_a_gap_and_a_missing_certificate_too() {
    let got = source_mail::parse("QUEUE=unknown\nCERT_END=none\nNOW=1\n", "srv-1", &Limits::default());
    assert!(got.samples.is_empty());
    let whats: Vec<&str> = got.gaps.iter().map(|g| g.what.as_str()).collect();
    assert_eq!(whats, ["queue", "certificate"]);
    assert!(got.gaps.iter().all(|g| g.kind == GapKind::NotAvailable));
}

#[test]
fn the_mail_ports_are_looked_at_from_the_app_and_say_from_app() {
    let ssh = Arc::new(FakeSsh::says("QUEUE=0\nCERT_END=1810000000\nNOW=1800000000\n"));
    let source = MailSource { server: "srv-1".to_string(), ssh, target: target(), reach: Arc::new(Ports(vec![25, 993])), mail_host: "mail.example.org".to_string() };
    let got = source.collect(&Context::at(NOW));
    let closed = |port: &str| value(&got.samples, "mail.port.closed", Some(("port", port)));
    assert_eq!((closed("25"), closed("465"), closed("993"), closed("443")), (Some(0.0), Some(1.0), Some(0.0), Some(1.0)));
    assert!(got.samples.iter().filter(|s| s.key.name == "mail.port.closed").all(|s| s.key.label("from") == Some("app")));
    assert_eq!(got.samples.iter().filter(|s| s.key.name == "mail.port.closed").count(), MAIL_PORTS.len());
}

#[test]
fn the_ports_are_still_looked_at_when_the_server_cannot_be_asked() {
    let ssh = Arc::new(FakeSsh::new(|_| Err(Words::new("azworkspace-ssh-timeout"))));
    let source = MailSource { server: "srv-1".to_string(), ssh, target: target(), reach: Arc::new(Ports(vec![])), mail_host: "mail.example.org".to_string() };
    let got = source.collect(&Context::at(NOW));
    assert_eq!(got.samples.len(), 4);
    assert_eq!(got.gaps[0].kind, GapKind::Unreachable);
}

#[test]
fn the_numbers_only_the_app_can_take_are_listed_as_gaps() {
    let gaps = source_mail::app_only_gaps("srv-1");
    let whats: Vec<&str> = gaps.iter().map(|g| g.what.as_str()).collect();
    assert_eq!(whats, ["queue", "certificate", "ports-outside"]);
    assert_eq!(gaps[0].why.key, "azworkspace-gap-app-only-queue");
    assert_eq!(source_drive::app_only_gaps("srv-1")[0].why.key, "azworkspace-gap-app-only-storage");
}

const UPLOAD_DOWN: &str = r#"{"version":1,"updated":1,"started":1,"pid":4,"state":"running","waiting":null,"drive":"d","pending_files":3,"pending_bytes":99,"oldest_pending_age":5400,"uploaded":9,"acked":8,"failed_files":2,"unreachable_since":1799990000,"credentials_expire":null,"last_error":"storage-down"}"#;
const DELIVER_OK: &str = r#"{"version":1,"mailboxes":[{"counts":{"seen":9,"sealed":1,"verified":3,"deleted":4,"kept":1,"skipped":0,"failed":2}},{"counts":{"seen":1,"sealed":0,"verified":0,"deleted":1,"kept":0,"skipped":0,"failed":0}}]}"#;

fn drive_text(upload: &str, deliver: &str) -> String {
    format!("AZ-DRIVE=ok\nAZ-UPLOAD-BEGIN\n{upload}\nAZ-UPLOAD-END\nAZ-DELIVER-BEGIN\n{deliver}\nAZ-DELIVER-END\n")
}

#[test]
fn the_drive_gives_the_link_the_lag_the_stuck_files_and_the_mail_counts() {
    let got = source_drive::parse(&drive_text(UPLOAD_DOWN, DELIVER_OK), "srv-1", &Limits::default());
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
    assert_eq!(value(&got.samples, "drive.storage.down", None), Some(2.0));
    assert_eq!(value(&got.samples, "drive.unsynced.oldest.seconds", None), Some(5400.0));
    assert_eq!(value(&got.samples, "drive.failed.files", None), Some(2.0));
    assert_eq!(value(&got.samples, "mail.delivered.count", None), Some(9.0));
    assert_eq!(value(&got.samples, "mail.failed.count", None), Some(2.0));
    let delivered = got.samples.iter().find(|s| s.key.name == "mail.delivered.count").unwrap();
    assert_eq!(delivered.kind, Kind::Counter);
}

#[test]
fn a_link_that_waits_is_to_look_at_and_a_link_that_works_is_fine() {
    let waiting = r#"{"state":"waiting","waiting":"credentials-expired","unreachable_since":null}"#;
    let fine = r#"{"state":"running","waiting":null,"unreachable_since":null,"oldest_pending_age":null}"#;
    let got = source_drive::parse(&drive_text(waiting, "{}"), "s", &Limits::default());
    assert_eq!(value(&got.samples, "drive.storage.down", None), Some(1.0));
    let got = source_drive::parse(&drive_text(fine, "{}"), "s", &Limits::default());
    assert_eq!(value(&got.samples, "drive.storage.down", None), Some(0.0));
    assert_eq!(value(&got.samples, "drive.unsynced.oldest.seconds", None), Some(0.0));
}

#[test]
fn a_side_that_is_not_readable_is_a_gap_not_a_zero() {
    let got = source_drive::parse(&drive_text("", "not json"), "srv-1", &Limits::default());
    assert!(got.samples.is_empty());
    let whats: Vec<&str> = got.gaps.iter().map(|g| g.what.as_str()).collect();
    assert_eq!(whats, ["upload", "deliver"]);
    let missing = source_drive::parse("AZ-DRIVE=missing\n", "srv-1", &Limits::default());
    assert_eq!(missing.gaps[0].why.key, "azworkspace-gap-drive-missing");
}

#[test]
fn the_drive_script_asks_each_side_as_its_user() {
    let script = source_drive::script();
    assert!(script.contains("runuser -u azlin-sync -- /usr/local/bin/azdrive sync status --json"));
    assert!(script.contains("runuser -u azlin-deliver -- /usr/local/bin/azdrive deliver status --json"));
    let ssh = Arc::new(FakeSsh::says(&drive_text(UPLOAD_DOWN, DELIVER_OK)));
    let got = DriveSource { server: "srv-1".to_string(), ssh, target: target() }.collect(&Context::at(NOW));
    assert!(got.samples.iter().all(|s| s.key.label("server") == Some("srv-1")));
}

fn record(role: Role, need: Need, state: State) -> Expected {
    Expected { role, name: "x".to_string(), fqdn: "x.example.org".to_string(), kind: Dns::Txt, value: "v".to_string(), need, ttl: 300, state }
}

#[test]
fn the_records_of_a_domain_give_the_worst_state_the_missing_ones_and_each_mail_role() {
    let records = vec![
        record(Role::MailExchanger, Need::Required, State::Found),
        record(Role::Spf, Need::Required, State::Missing),
        record(Role::Dkim, Need::Advised, State::Wrong("other".to_string())),
        record(Role::Dmarc, Need::Advised, State::Found),
    ];
    let got = samples_of("example.org", &records, &Limits::default());
    assert_eq!(value(&got.samples, "domain.records.drift", Some(("domain", "example.org"))), Some(2.0));
    assert_eq!(value(&got.samples, "domain.records.missing", None), Some(1.0));
    let drift = |check: &str| value(&got.samples, "mail.dns.drift", Some(("check", check)));
    assert_eq!((drift("mx"), drift("spf"), drift("dkim"), drift("dmarc")), (Some(0.0), Some(2.0), Some(1.0), Some(0.0)));
    assert_eq!(role_code(Role::TlsReport), "tlsrpt");
}

#[test]
fn records_that_dns_could_not_be_asked_about_are_a_gap() {
    let records = vec![record(Role::Spf, Need::Required, State::CouldNotAsk)];
    let got = samples_of("example.org", &records, &Limits::default());
    assert!(got.samples.is_empty());
    assert_eq!(got.gaps[0].kind, GapKind::Unreachable);
}

#[test]
fn the_days_until_a_date_count_to_the_end_of_that_day() {
    // NOW is the start of 2027-01-16: the end of 2027-02-15 is 31 days later
    assert_eq!(days_until("2027-02-15T10:00:00Z", NOW), Some(31.0));
    assert_eq!(days_until("2027-01-16", NOW), Some(1.0));
    assert!(days_until("2020-01-01", NOW).unwrap() < 0.0);
    assert_eq!(days_until("nonsense", NOW), None);
    assert_eq!(days_until("2026-13-40", NOW), None);
    assert_eq!(days_until("", NOW), None);
}

struct FixedExpiry(Option<String>);

impl Expiry for FixedExpiry {
    fn expires(&self, _domain: &str) -> Result<Option<String>, Words> {
        Ok(self.0.clone())
    }
}

#[test]
fn the_domains_source_checks_dns_and_reads_the_expiry() {
    let mut domain = sample().domains[0].clone();
    domain.records = vec![record(Role::Spf, Need::Required, State::Waiting)];
    domain.records[0].fqdn = domain.name.clone();
    domain.records[0].value = "v=spf1 -all".to_string();
    let dns = StaticDns::new().with(&domain.name, Dns::Txt, &["v=spf1 mx -all"]);
    let source = DomainsSource { domains: vec![domain.clone()], dns: Arc::new(dns), expiry: Arc::new(FixedExpiry(Some("2027-03-01T00:00:00Z".to_string()))) };
    let got = source.collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "domain.records.drift", None), Some(0.0));
    assert!(value(&got.samples, "domain.dns.ms", None).is_some());
    assert!(value(&got.samples, "domain.expiry.days", None).unwrap() > 20.0);
    assert!(got.gaps.is_empty());
    // no registry: a gap, and the rest still counts
    let source = DomainsSource { domains: vec![domain], dns: Arc::new(StaticDns::new()), expiry: Arc::new(NoExpiry) };
    let got = source.collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "domain.records.drift", None), Some(2.0));
    assert_eq!(got.gaps.len(), 1);
    assert_eq!(got.gaps[0].what, "expiry");
}

struct SomePages;

impl PagesApi for SomePages {
    fn read(&self) -> Outcome<Vec<PageReading>> {
        Ok(vec![PageReading { name: "docs".to_string(), up: false, cert_days: Some(20.0), response_ms: None, per_minute: Some(12.5) }])
    }
}

struct SomeRunners;

impl RunnersApi for SomeRunners {
    fn read(&self) -> Outcome<Vec<RunnerReading>> {
        Ok(vec![RunnerReading { name: "r1".to_string(), reach: Reach::Answers, queue: 3, job_seconds: Some(61.0), failed_day: 2 }])
    }
}

struct SomeStorage(Option<u64>);

impl StorageApi for SomeStorage {
    fn read(&self) -> Outcome<StorageReading> {
        Ok(StorageReading { used_bytes: 50, plan_bytes: self.0, bill_days: Some(9.0) })
    }
}

#[test]
fn pages_runners_and_storage_give_their_readings_or_say_they_are_not_set_up() {
    let ctx = Context::at(NOW);
    let pages = PagesSource(Arc::new(SomePages)).collect(&ctx);
    assert_eq!(value(&pages.samples, "pages.down", Some(("page", "docs"))), Some(2.0));
    assert!(value(&pages.samples, "pages.response.ms", None).is_none());
    assert_eq!(value(&pages.samples, "pages.cert.days", None), Some(20.0));
    let runners = RunnersSource(Arc::new(SomeRunners)).collect(&ctx);
    assert_eq!(value(&runners.samples, "runner.offline", None), Some(0.0));
    assert_eq!(value(&runners.samples, "runner.queue.length", None), Some(3.0));
    assert_eq!((value(&runners.samples, "runner.job.failed.day", None), value(&pages.samples, "pages.requests.minute", None)), (Some(2.0), Some(12.5)));
    let storage = StorageSource(Arc::new(SomeStorage(Some(200)))).collect(&ctx);
    assert_eq!(value(&storage.samples, "storage.used.pct", None), Some(25.0));
    let no_plan = StorageSource(Arc::new(SomeStorage(None))).collect(&ctx);
    assert!(value(&no_plan.samples, "storage.used.pct", None).is_none() && value(&no_plan.samples, "storage.used.bytes", None).is_some());
    for (got, key) in [
        (PagesSource(Arc::new(NoPages)).collect(&ctx), "azworkspace-gap-pages-none"),
        (RunnersSource(Arc::new(NoRunners)).collect(&ctx), "azworkspace-gap-runners-none"),
        (StorageSource(Arc::new(NoStorage)).collect(&ctx), "azworkspace-gap-storage-none"),
        (WatchSource(Arc::new(NoWatch)).collect(&ctx), "azworkspace-gap-watch-none"),
    ] {
        assert!(got.samples.is_empty());
        assert_eq!((got.gaps[0].kind, got.gaps[0].why.key.as_str()), (GapKind::NotAvailable, key));
    }
}

struct Boards(Vec<&'static str>);

impl WatchApi for Boards {
    fn read(&self) -> Outcome<Vec<azlin_watch::board::Board>> {
        Ok(self.0.iter().map(|text| azlin_watch::board::Board::parse(text).unwrap()).collect())
    }
}

#[test]
fn a_server_has_the_worst_alert_that_nobody_looked_at_and_a_silent_watch_is_a_fault() {
    let one = r#"{"v":1,"network":"n","servers":[{"id":"1","name":"a","life":{"t":"silent","since_ms":1},"approved":{"t":"not-yet"}},{"id":"2","name":"b","life":{"t":"this-server"},"approved":{"t":"not-yet"}},{"id":"3","name":"c","life":{"t":"off"},"approved":{"t":"not-yet"}}],
        "alerts":[{"id":"x","server":"b","about":"b","at_ms":1,"came_ms":1,"weight":"warning","kind":"changed","room":"program","sentence":"s","times":1,"is_seen":false,"rings":true},{"id":"y","server":"b","about":"c","at_ms":1,"came_ms":1,"weight":"critical","kind":"changed","room":"program","sentence":"s","times":1,"is_seen":true,"rings":false}],"more":[]}"#;
    let two = r#"{"v":1,"network":"m","servers":[{"id":"2","name":"b","life":{"t":"heard","ms_ago":4},"approved":{"t":"not-yet"}}],
        "alerts":[{"id":"z","server":"b","about":"b","at_ms":1,"came_ms":1,"weight":"critical","kind":"changed","room":"program","sentence":"s","times":1,"is_seen":false,"rings":true}],"more":[]}"#;
    let got = WatchSource(Arc::new(Boards(vec![one, two]))).collect(&Context::at(NOW)).samples;
    let of = |metric: &str, name: &str| value(&got, metric, Some(("member", name)));
    assert_eq!(["a", "b", "c"].map(|name| of("watch.alert", name)), [Some(0.0), Some(2.0), Some(0.0)]);
    assert_eq!(["a", "b", "c"].map(|name| of("watch.silent", name)), [Some(1.0), Some(0.0), None], "no watch runs on the last one");
}

#[test]
fn the_workspace_counts_what_it_holds() {
    let got = WorkspaceSource::of(&sample()).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "workspace.servers.count", None), Some(1.0));
    assert_eq!(value(&got.samples, "workspace.domains.count", None), Some(1.0));
    assert!(value(&got.samples, "workspace.members.count", None).is_some());
}

struct Boom;

impl Source for Boom {
    fn id(&self) -> String {
        "boom".to_string()
    }

    fn part(&self) -> Part {
        Part::Pages
    }

    fn collect(&self, _ctx: &Context) -> Collected {
        panic!("a source that fails");
    }
}

#[test]
fn sources_run_side_by_side_and_one_that_panics_is_a_gap_the_others_still_count() {
    let sources: Vec<Arc<dyn Source>> = vec![Arc::new(WorkspaceSource { members: 1, servers: 2, domains: 3 }), Arc::new(Boom), Arc::new(WorkspaceSource { members: 4, servers: 5, domains: 6 })];
    let ctx = Context::at(NOW);
    let all = collect_parallel(&sources, &ctx);
    assert_eq!(all.samples.len(), 6);
    assert_eq!(all.gaps.len(), 1);
    assert_eq!(all.gaps[0].source, "boom");
    // in the order of the list
    assert_eq!(all.samples[0].value, 1.0);
    assert_eq!(all.samples[3].value, 4.0);
    let two: Vec<Arc<dyn Source>> = vec![Arc::new(WorkspaceSource { members: 1, servers: 2, domains: 3 })];
    assert_eq!(collect_all(&two, &ctx).samples.len(), 3);
}

#[test]
fn a_label_is_added_to_every_sample_and_replaces_one_of_the_same_name() {
    let limits = Limits::default();
    let samples = vec![Sample::new("a", &[("server", "old")], Kind::Gauge, 1.0, &limits).unwrap(), Sample::new("b", &[], Kind::Gauge, 2.0, &limits).unwrap()];
    let labelled = with_label(samples, "server", "srv-1", &limits);
    assert!(labelled.iter().all(|s| s.key.label("server") == Some("srv-1")));
    assert_eq!(labelled[0].key.labels.len(), 1);
    assert_eq!(Gap::not_available(Part::Mail, "mail:x", "queue", Words::new("k")).kind, GapKind::NotAvailable);
    assert_eq!(Part::ALL.len(), 9);
    assert_eq!(Part::Drive.words_key(), "azworkspace-part-drive");
}

struct Registry {
    calls: AtomicUsize,
    status: u16,
}

impl Transport for Registry {
    fn send(&self, _call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let body = r#"{"objectClassName":"domain","ldhName":"EXAMPLE.COM","events":[{"eventAction":"expiration","eventDate":"2027-05-02T10:11:12Z"}]}"#;
        Ok(HttpReply { status: self.status, headers: Vec::new(), body: body.as_bytes().to_vec() })
    }
}

#[test]
fn the_registry_is_asked_once_and_its_answer_is_kept() {
    let registry = Arc::new(Registry { calls: AtomicUsize::new(0), status: 200 });
    let expiry = RdapExpiry::new(registry.clone());
    assert_eq!(expiry.expires("Example.com"), Ok(Some("2027-05-02T10:11:12Z".to_string())));
    assert_eq!(expiry.expires("example.com"), Ok(Some("2027-05-02T10:11:12Z".to_string())));
    assert_eq!(registry.calls.load(Ordering::SeqCst), 1, "the second question is answered from what was kept");
    // another name is another question
    let _ = expiry.expires("example.net");
    assert_eq!(registry.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_registry_that_says_no_such_name_or_has_no_service_gives_no_date_and_a_failure_is_kept_for_a_short_while() {
    let registry = Arc::new(Registry { calls: AtomicUsize::new(0), status: 404 });
    let expiry = RdapExpiry::new(registry.clone());
    assert_eq!(expiry.expires("example.com"), Ok(None));
    // an ending with no service in the list is not asked at all
    assert_eq!(expiry.expires("example.eu"), Ok(None));
    assert_eq!(registry.calls.load(Ordering::SeqCst), 1);
    let broken = Arc::new(Registry { calls: AtomicUsize::new(0), status: 500 });
    let expiry = RdapExpiry::new(broken.clone());
    assert!(expiry.expires("example.com").is_err());
    assert!(expiry.expires("example.com").is_err());
    assert_eq!(broken.calls.load(Ordering::SeqCst), 1, "a failed question is not asked again at once");
}

fn answers_with(code: i32, stdout: &str) -> FakeSsh {
    let stdout = stdout.to_string();
    FakeSsh::new(move |_| Ok(crate::ssh::Output { code, stdout: stdout.clone(), ..crate::ssh::Output::default() }))
}

#[test]
fn the_timer_is_put_on_a_server_and_a_server_that_cannot_take_it_says_why_in_words() {
    assert_eq!(source_server::install(&answers_with(0, "AZ-STATE=changed\n"), &target()), Ok(()));
    let why = |code| source_server::install(&answers_with(code, ""), &target()).unwrap_err().key;
    assert_eq!(why(20), "azworkspace-monitor-install-no-program");
    assert_eq!(why(21), "azworkspace-monitor-install-old-program");
    assert_eq!(why(1), "azworkspace-monitor-install-failed");
    let unreachable = FakeSsh::new(|_| Err(Words::new("azworkspace-ssh-timeout")));
    assert_eq!(source_server::install(&unreachable, &target()).unwrap_err().key, "azworkspace-ssh-timeout");
}

#[test]
fn a_check_of_the_timer_reads_what_the_program_said() {
    assert_eq!(source_server::check(&answers_with(0, "STATE=ok\n"), &target(), NOW), Ok(Sampler::Ok));
    assert_eq!(source_server::check(&answers_with(0, "STATE=stale\n"), &target(), NOW), Ok(Sampler::Stale));
    assert_eq!(source_server::check(&answers_with(0, "AZ-SAMPLER=missing\n"), &target(), NOW), Ok(Sampler::Missing));
    // the server judges by its own clock, and that one is wrong
    assert_eq!(source_server::check(&answers_with(0, "STATE=ok\nNEWEST=4102444800\nAGE=0\n"), &target(), NOW), Ok(Sampler::ClockAhead));
}

#[test]
fn what_a_worker_fetched_is_put_in_by_the_thread_that_owns_the_history_and_the_result_equals_a_direct_backfill() {
    let text = dump_of(10, NOW - 3600);
    let fetched = source_server::fetch(&FakeSsh::says(&text), &target(), "srv-1", 0, NOW).unwrap();
    assert_eq!(fetched.pages.len(), 1);
    let mut store = Store::standard();
    let report = source_server::absorb(&mut store, "srv-1", &fetched, NOW);
    let mut direct = Store::standard();
    let same = source_server::backfill(&FakeSsh::says(&text), &target(), "srv-1", &mut direct, 0, NOW).unwrap();
    assert_eq!(report, same);
    assert_eq!(store.len(), direct.len());
}

#[test]
fn the_numbers_of_the_pages_come_from_the_day_of_each() {
    let now = 1_800_000_123;
    let mut day = SiteDay::sample("shop.example.org", now, false);
    let last = now - now % 300 - 300;
    let requests: u64 = day.servers.iter().map(|server| server.steps.iter().find(|step| step.start == last).unwrap().requests).sum();
    let read = |day: &SiteDay| page_readings(std::slice::from_ref(day), now).into_iter().next();
    let one = read(&day).unwrap();
    assert_eq!((one.name.as_str(), one.up, one.cert_days), ("shop.example.org", true, Some(61.0)));
    assert_eq!(one.per_minute, Some(requests as f64 / 5.0));
    assert!(one.response_ms.is_some_and(|ms| ms > 30.0 && ms < 60.0), "{one:?}");
    // one server has no version of it: the other serves; none has one: down
    day.servers[0].live = None;
    day.servers[0].certificate = Certificate::Ended;
    assert!(read(&day).is_some_and(|one| one.up && one.cert_days == Some(0.0)));
    day.servers[1].live = None;
    assert!(read(&day).is_some_and(|one| !one.up));
    // counts that are old say nothing about now, and nobody who answered says nothing at all
    day.servers.iter_mut().for_each(|server| server.checked = now - 7_200);
    assert_eq!(read(&day).unwrap().per_minute, None);
    day.servers.iter_mut().for_each(|server| server.reachable = false);
    assert_eq!(read(&day), None);
}

#[test]
fn every_site_of_an_answer_is_read_and_a_server_without_it_does_not_count_for_it() {
    let answer = br#"{"proxies":[
        {"name":"a","reachable":true,"sites":[{"host":"b.example","live":{"version":2}},{"host":"a.example","live":null}]},
        {"name":"b","reachable":true,"sites":[{"host":"b.example","live":{"version":2}}]},
        {"name":"c","reachable":false}]}"#;
    let days = SiteDay::parse_all(answer).unwrap();
    let seen: Vec<_> = days.iter().map(|day| (day.host.as_str(), day.servers.len())).collect();
    assert_eq!(seen, [("a.example", 1), ("b.example", 2)]);
    let up: Vec<_> = page_readings(&days, 1_800_000_000).into_iter().map(|one| (one.up, one.per_minute)).collect();
    assert_eq!(up, [(false, None), (true, None)]);
    assert_eq!(SiteDay::parse_all(b"no"), None);
}

#[test]
fn the_numbers_of_the_runners_come_from_the_machines_and_the_runs() {
    let now = 1_800_000_000;
    let machine = |name: &str, state: MachineState| Machine { kind: MachineKind::Member, id: format!("id-{name}"), name: name.to_string(), login: String::new(), os: String::new(), arch: String::new(), version: None, update: UpdateState::Unknown, state };
    let job = |node: &str, state: RunState, seconds: u64| RunJob { name: "test".to_string(), state, code: None, node: node.to_string(), seconds, reason: String::new() };
    let run = |started_at: u64, jobs: Vec<RunJob>| Run { code: String::new(), title: String::new(), repository: String::new(), branch: String::new(), state: RunState::Running, started_at, seconds: 0, jobs, notes: Vec::new() };
    let machines = [machine("box", MachineState::Running(1)), machine("lap", MachineState::Silent(9)), machine("far", MachineState::Unasked)];
    let runs = [
        run(now - 60, vec![job("box", RunState::Waiting, 0), job("box", RunState::Running, 5), job("", RunState::Failed, 7)]),
        run(now - 600, vec![job("box", RunState::Failed, 80), job("box", RunState::Unchanged, 0), job("gone", RunState::Failed, 3)]),
        run(now - 90_000, vec![job("box", RunState::Failed, 90)]),
    ];
    let one = |name: &str, reach: Reach, queue: u64, job_seconds: Option<f64>, failed_day: u64| RunnerReading { name: name.to_string(), reach, queue, job_seconds, failed_day };
    assert_eq!(runner_readings(&machines, &runs, "desk", now), [one("box", Reach::Answers, 1, Some(80.0), 1), one("lap", Reach::Silent, 0, None, 0), one("far", Reach::NotAsked, 0, None, 0), one("desk", Reach::Answers, 0, Some(7.0), 1)]);
    assert!(runner_readings(&[], &[], "desk", now).is_empty(), "a computer that never ran a job is no runner");
    let ctx = Context::at(now);
    struct Unasked;
    impl RunnersApi for Unasked {
        fn read(&self) -> Outcome<Vec<RunnerReading>> {
            Ok(vec![RunnerReading { name: "far".to_string(), reach: Reach::NotAsked, queue: 0, job_seconds: None, failed_day: 0 }])
        }
    }
    assert!(value(&RunnersSource(Arc::new(Unasked)).collect(&ctx).samples, "runner.offline", None).is_none(), "nobody asked it: not offline");
}
