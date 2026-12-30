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
    testkit::{services, Ports, Server, NOW},
};
use crate::{
    admin_model::sample,
    dns::{Kind as Dns, StaticDns},
    dns_records::{Expected, Need, Role, State},
    mesh::{Machine, MachineKind, MachineState, UpdateState},
    runs::{Run, RunJob, RunState},
    server_orders::{
        drive::Looked,
        watch::{self, unreadable, Done, History, Mail, Measured, Order, Timer},
        Seen,
    },
    site_day::{Certificate, SiteDay},
    words::{Outcome, Words},
};

fn value(samples: &[Sample], name: &str, label: Option<(&str, &str)>) -> Option<f64> {
    samples.iter().find(|s| s.key.name == name && label.is_none_or(|(k, v)| s.key.label(k) == Some(v))).map(|s| s.value)
}

fn measured(name: &str, labels: &[(&str, &str)], kind: Kind, value: f64) -> Measured {
    Measured { name: name.to_string(), labels: labels.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(), kind, value }
}

fn server(asks: Server, is: watch::Server) -> ServerSource {
    ServerSource { id: "srv-1".to_string(), asks: Arc::new(asks), is }
}

#[test]
fn a_server_gives_its_numbers_with_its_id_and_that_it_answered() {
    let numbers = vec![
        measured("server.cpu.pct", &[], Kind::Gauge, 50.0),
        measured("mail.port.closed", &[("port", "443"), ("from", "server")], Kind::State, 1.0),
        // it cannot speak for another server
        measured("server.uptime.seconds", &[("server", "srv-2")], Kind::Gauge, 9.0),
        // and what no metric can be called is left out
        measured("Server CPU; $(id)", &[], Kind::Gauge, 1.0),
        measured("server.load.1m", &[], Kind::Gauge, f64::NAN),
    ];
    let asks = Arc::new(Server::says(Done::Looked(numbers)));
    let got = ServerSource { id: "srv-1".to_string(), asks: asks.clone(), is: watch::Server::Mail }.collect(&Context::at(NOW));
    assert_eq!(got.gaps, Vec::new());
    assert_eq!(value(&got.samples, "server.cpu.pct", Some(("server", "srv-1"))), Some(50.0));
    assert_eq!(value(&got.samples, "server.reach.down", Some(("server", "srv-1"))), Some(0.0));
    assert!(value(&got.samples, "server.reach.ms", None).is_some());
    assert_eq!(value(&got.samples, "mail.port.closed", Some(("port", "443"))), Some(1.0));
    assert!(got.samples.iter().all(|s| s.key.label("server") == Some("srv-1")));
    assert_eq!(got.samples.len(), 5);
    assert_eq!(asks.orders(), [Order::Look { server: watch::Server::Mail }]);
}

#[test]
fn a_server_that_does_not_answer_is_a_sample_and_a_gap_never_a_zero() {
    let got = server(Server::down(), watch::Server::Other).collect(&Context::at(NOW));
    assert_eq!(got.samples.len(), 1);
    assert_eq!(value(&got.samples, "server.reach.down", None), Some(2.0));
    assert_eq!(got.gaps.len(), 1);
    assert_eq!(got.gaps[0].kind, GapKind::Unreachable);
    assert_eq!(got.gaps[0].why.key, "azworkspace-ssh-timeout");
}

#[test]
fn a_server_that_answers_with_nothing_readable_is_to_look_at_not_down() {
    let got = server(Server::says(Done::Looked(Vec::new())), watch::Server::Other).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "server.reach.down", None), Some(1.0));
    assert_eq!((got.gaps[0].kind, &got.gaps[0].why), (GapKind::NotAvailable, &unreadable()));
}

#[test]
fn a_server_that_was_not_asked_is_not_called_dead() {
    for key in ["azworkspace-key-store-missing", "azworkspace-orders-not-yet", "azworkspace-orders-waiting"] {
        let got = server(Server::new(move |_| Err(Words::new(key))), watch::Server::Other).collect(&Context::at(NOW));
        assert!(got.samples.is_empty(), "{key}");
        assert_eq!((got.gaps[0].kind, got.gaps[0].why.key.as_str()), (GapKind::NotAvailable, key));
    }
}

#[test]
fn a_server_without_a_live_timer_says_so_on_the_page() {
    assert!(source_server::sampler_gap("srv-1", Sampler::Ok).is_none());
    let gap = source_server::sampler_gap("srv-1", Sampler::Missing).unwrap();
    assert_eq!((gap.what.as_str(), gap.kind), ("history", GapKind::NotAvailable));
    assert_eq!(gap.why.key, "azworkspace-gap-sampler-missing");
}

fn page(text: String) -> Done {
    Done::History(History::Page(text))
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
    let asks = Server::says(page(dump_of(10, NOW - 3600)));
    let mut store = Store::standard();
    let report = source_server::backfill(&asks, "srv-1", &mut store, 0, NOW).unwrap();
    assert_eq!((report.lines, report.skipped, report.sampler), (10, 0, None));
    assert_eq!(report.newest, NOW - 3600 + 9 * 60);
    assert_eq!(store.iter().next().unwrap().0.label("server"), Some("srv-1"));
    assert_eq!(asks.orders(), [Order::History { since: 0 }]);
}

#[test]
fn a_long_history_is_read_in_pages() {
    let asks = Server::new(|order| {
        let Order::History { since } = *order else { panic!("{order:?}") };
        let first = if since == 0 { NOW - 7200 } else { since + 60 };
        let mut text = dump_of(5, first);
        if since == 0 {
            text = text.replace("AZ-TRUNCATED=0", "AZ-TRUNCATED=1");
        }
        Ok(page(text))
    });
    let mut store = Store::standard();
    let report = source_server::backfill(&asks, "srv-1", &mut store, 0, NOW).unwrap();
    assert_eq!(report.lines, 10, "two pages, the second one is the last");
    assert_eq!(asks.orders(), [Order::History { since: 0 }, Order::History { since: NOW - 7200 + 4 * 60 }]);
}

#[test]
fn a_server_without_the_timer_has_no_history_and_the_page_says_so() {
    for (history, expected) in [(History::NoProgram, Sampler::Missing), (History::NoTimer, Sampler::None), (History::OldProgram, Sampler::Old)] {
        let mut store = Store::standard();
        let report = source_server::backfill(&Server::says(Done::History(history)), "srv-1", &mut store, 0, NOW).unwrap();
        assert_eq!(report.sampler, Some(expected));
        assert!(store.is_empty());
    }
    let error = source_server::backfill(&Server::down(), "srv-1", &mut Store::standard(), 0, NOW).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-timeout");
}

fn mail(waiting: Seen<u64>, certificate_ends: Seen<&str>) -> Mail {
    let certificate_ends = match certificate_ends {
        Seen::Known(text) => Seen::Known(text.into()),
        Seen::NotKnown => Seen::NotKnown,
    };
    Mail { waiting, certificate_ends, now: Seen::Known(1_804_586_400) }
}

fn mail_source(asks: Server, mail_host: &str, ports: Vec<u16>) -> MailSource {
    MailSource { server: "srv-1".to_string(), asks: Arc::new(asks), host: "203.0.113.7".to_string(), reach: Arc::new(Ports(ports)), mail_host: mail_host.to_string() }
}

#[test]
fn a_mail_server_without_a_name_is_not_asked() {
    for bad in ["", "a b", "x'; reboot; '", "$(id)", "a/b"] {
        let got = mail_source(Server::new(|order| panic!("{order:?}")), bad, Vec::new()).collect(&Context::at(NOW));
        assert_eq!(got.gaps[0].why.key, "azworkspace-gap-mail-host", "{bad:?}");
    }
}

#[test]
fn the_queue_and_the_days_of_the_certificate_are_read() {
    let got = source_mail::samples_of(&mail(Seen::Known(12), Seen::Known("Mar 19 10:00:00 2027 GMT")), "srv-1", &Limits::default());
    assert_eq!(value(&got.samples, "mail.queue.length", None), Some(12.0));
    // the clock of the server is at the 9th of March, 10:00
    assert_eq!(value(&got.samples, "mail.cert.days", None), Some(10.0));
    assert!(got.gaps.is_empty());
}

#[test]
fn a_queue_that_is_not_known_is_a_gap_and_a_certificate_too() {
    for ends in [Seen::NotKnown, Seen::Known("soon")] {
        let got = source_mail::samples_of(&mail(Seen::NotKnown, ends), "srv-1", &Limits::default());
        assert!(got.samples.is_empty());
        let whats: Vec<&str> = got.gaps.iter().map(|g| g.what.as_str()).collect();
        assert_eq!(whats, ["queue", "certificate"]);
        assert!(got.gaps.iter().all(|g| g.kind == GapKind::NotAvailable));
    }
}

#[test]
fn the_mail_ports_are_looked_at_from_the_app_and_say_from_app() {
    let asks = Server::says(Done::Mail(mail(Seen::Known(0), Seen::Known("Mar 19 10:00:00 2027 GMT"))));
    let got = mail_source(asks, "mail.example.org", vec![25, 993]).collect(&Context::at(NOW));
    let closed = |port: &str| value(&got.samples, "mail.port.closed", Some(("port", port)));
    assert_eq!((closed("25"), closed("465"), closed("993"), closed("443")), (Some(0.0), Some(1.0), Some(0.0), Some(1.0)));
    assert!(got.samples.iter().filter(|s| s.key.name == "mail.port.closed").all(|s| s.key.label("from") == Some("app")));
    assert_eq!(got.samples.iter().filter(|s| s.key.name == "mail.port.closed").count(), MAIL_PORTS.len());
}

#[test]
fn the_ports_are_still_looked_at_when_the_server_cannot_be_asked() {
    let got = mail_source(Server::down(), "mail.example.org", Vec::new()).collect(&Context::at(NOW));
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

#[test]
fn the_drive_gives_the_link_the_lag_the_stuck_files_and_the_mail_counts() {
    let got = source_drive::samples_of(&services(UPLOAD_DOWN, DELIVER_OK), "srv-1", &Limits::default());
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
    let got = source_drive::samples_of(&services(waiting, "{}"), "s", &Limits::default());
    assert_eq!(value(&got.samples, "drive.storage.down", None), Some(1.0));
    let got = source_drive::samples_of(&services(fine, "{}"), "s", &Limits::default());
    assert_eq!(value(&got.samples, "drive.storage.down", None), Some(0.0));
    assert_eq!(value(&got.samples, "drive.unsynced.oldest.seconds", None), Some(0.0));
}

#[test]
fn a_side_that_is_not_readable_is_a_gap_not_a_zero() {
    let got = source_drive::samples_of(&services("", "not json"), "srv-1", &Limits::default());
    assert!(got.samples.is_empty());
    let whats: Vec<&str> = got.gaps.iter().map(|g| g.what.as_str()).collect();
    assert_eq!(whats, ["upload", "deliver"]);
    let missing = source_drive::samples_of(&Looked::NoProgram, "srv-1", &Limits::default());
    assert_eq!(missing.gaps[0].why.key, "azworkspace-gap-drive-missing");
}

#[test]
fn the_numbers_of_the_drive_have_the_label_of_the_server() {
    let asks = |asks: Server| DriveSource { server: "srv-1".to_string(), asks: Arc::new(asks) }.collect(&Context::at(NOW));
    let got = asks(Server::down().with_drive(services(UPLOAD_DOWN, DELIVER_OK)));
    assert!(!got.samples.is_empty() && got.samples.iter().all(|s| s.key.label("server") == Some("srv-1")));
    assert_eq!(asks(Server::down()).gaps[0].kind, GapKind::Unreachable);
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

#[test]
fn a_check_of_the_timer_reads_what_the_server_said() {
    let check = |timer| source_server::check(&Server::says(Done::Timer(timer)), NOW);
    let year_2100 = 4_102_444_800;
    for (timer, sampler) in [
        (Timer::NoProgram, Sampler::Missing),
        (Timer::OldProgram, Sampler::Old),
        (Timer::NoTimer, Sampler::None),
        (Timer::Empty, Sampler::None),
        (Timer::Stale { newest: NOW - 3600 }, Sampler::Stale),
        (Timer::Alive { newest: NOW - 60 }, Sampler::Ok),
        // the server judges by its own clock, and that one is wrong
        (Timer::Alive { newest: year_2100 }, Sampler::ClockAhead),
        (Timer::Stale { newest: year_2100 }, Sampler::ClockAhead),
    ] {
        assert_eq!(check(timer), Ok(sampler), "{timer:?}");
    }
    assert_eq!(source_server::check(&Server::says(Done::TimerSet), NOW), Err(unreadable()));
}

#[test]
fn what_a_worker_fetched_is_put_in_by_the_thread_that_owns_the_history_and_the_result_equals_a_direct_backfill() {
    let text = dump_of(10, NOW - 3600);
    let fetched = source_server::fetch(&Server::says(page(text.clone())), "srv-1", 0, NOW).unwrap();
    assert_eq!(fetched.pages.len(), 1);
    let mut store = Store::standard();
    let report = source_server::absorb(&mut store, "srv-1", &fetched, NOW);
    let mut direct = Store::standard();
    let same = source_server::backfill(&Server::says(page(text)), "srv-1", &mut direct, 0, NOW).unwrap();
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
