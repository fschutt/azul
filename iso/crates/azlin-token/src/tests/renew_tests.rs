//! The token server's cron renews the nodes' certificates: what it plans for a node, which
//! requests count, and the whole loop against the mock CA, the rows it writes carried into the
//! next tick's answers the way Turso keeps them.

use std::sync::Arc;

use azlin_proto::acme::mock::MockCa;
use azlin_proto::acme::node::TlsRequest;
use azlin_proto::acme::order::{Phase, Timing};
use azlin_proto::acme::{AcmeHttp, BoxFut, Es256, HttpRequest, Reply};
use azlin_proto::control::{Block, Node};
use azlin_proto::keys::Seed;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, RowSig};
use serde_json::{json, Value};

use crate::renew::{
    check_request, plan, renew, CertView, OrderView, Plan, Renewer, EVENT_RENEW, MAX_ATTEMPTS,
    RETRY_AFTER_FAILURE_SECS,
};
use crate::sqlite_db::master_of_these_tests;
use crate::tests::{ready, scripted_sent, Row};

const CSR: &str = include_str!("../../../../fixtures/acme/csr-p256.pem");
const CERT: &str = include_str!("../../../../fixtures/acme/cert-p256.pem");
/// The fixtures' key hash (`openssl pkey -pubout -outform DER | sha256`).
const KEY: &str = "0bd423167ad7aa8782f3c63fe16f69cfad47b292f92ac97f6599d625fe76a3df";
const NAMES: &str = "n1.s3-trial.azlin.io,b1.s3-trial.azlin.io";
const ZONE: &str = "acme.azlin-challenge.test";
const DAY: i64 = 86_400;
/// 2026-10-02: the fixture certificate (2026-10-01 to 2049-12-30) is valid.
const T: i64 = 1_790_900_000;

fn names() -> Vec<String> {
    NAMES.split(',').map(String::from).collect()
}

fn domains() -> Vec<String> {
    vec!["s3-trial.azlin.io".to_string()]
}

fn cert(key: &str, names: &str, nb: i64, na: i64) -> CertView {
    CertView {
        key_sha256: key.into(),
        names: names.into(),
        not_before: nb,
        not_after: na,
        cert_sha256: "c1".into(),
    }
}

fn order(key: &str, names: &str, phase: Phase, next_at: i64, updated_at: i64) -> OrderView {
    OrderView {
        key_sha256: key.into(),
        names: names.into(),
        phase,
        next_at,
        attempts: 0,
        updated_at,
        error: None,
        issued_until: None,
        issued_sha256: None,
    }
}

#[test]
fn a_node_without_a_certificate_gets_an_order() {
    assert_eq!(plan(KEY, NAMES, None, None, T), Plan::Start);
}

#[test]
fn a_fresh_certificate_needs_nothing_and_one_two_thirds_through_its_life_is_renewed() {
    let c = cert(KEY, NAMES, T, T + 90 * DAY);
    assert_eq!(
        plan(KEY, NAMES, Some(&c), None, T + 59 * DAY),
        Plan::Nothing
    );
    assert_eq!(plan(KEY, NAMES, Some(&c), None, T + 61 * DAY), Plan::Start);
}

#[test]
fn a_new_key_or_new_names_start_a_new_order_even_while_an_old_one_runs() {
    let c = cert(KEY, NAMES, T, T + 90 * DAY);
    let running = order(KEY, NAMES, Phase::Validate, T, T);
    let other_key = "ab".repeat(32);
    assert_eq!(
        plan(&other_key, NAMES, Some(&c), Some(&running), T),
        Plan::Start
    );
    assert_eq!(
        plan(KEY, "n1.s3-trial.azlin.io", Some(&c), Some(&running), T),
        Plan::Start
    );
}

#[test]
fn a_running_order_is_stepped_once_its_time_has_come() {
    let o = order(KEY, NAMES, Phase::Answer, T + 60, T);
    assert_eq!(plan(KEY, NAMES, None, Some(&o), T), Plan::Nothing);
    assert_eq!(plan(KEY, NAMES, None, Some(&o), T + 60), Plan::Step);
}

#[test]
fn a_done_order_whose_chain_never_reached_tls_node_certs_is_written() {
    let o = order(KEY, NAMES, Phase::Done, 0, T);
    assert_eq!(plan(KEY, NAMES, None, Some(&o), T), Plan::Write);
    let c = cert(KEY, NAMES, T, T + 90 * DAY);
    assert_eq!(plan(KEY, NAMES, Some(&c), Some(&o), T + DAY), Plan::Nothing);
    assert_eq!(
        plan(KEY, NAMES, Some(&c), Some(&o), T + 61 * DAY),
        Plan::Start,
        "the certificate it wrote is due in turn"
    );
    // a renewal whose write was lost: the order holds a newer chain than the row
    let renewed = OrderView {
        issued_until: Some(T + 150 * DAY),
        issued_sha256: Some("c2".into()),
        ..o.clone()
    };
    assert_eq!(
        plan(KEY, NAMES, Some(&c), Some(&renewed), T + 61 * DAY),
        Plan::Write
    );
}

/// The row holds the very certificate the done order issued: its write was not lost, whatever
/// the row's dates say. Two thirds through the row's life it is renewed with a new order, not
/// written over with the same chain (tls-renewal ages the row and got "the same certificate").
#[test]
fn a_row_holding_the_done_order_s_certificate_is_renewed_when_due() {
    let issued = OrderView {
        issued_until: Some(T + 90 * DAY),
        issued_sha256: Some("c1".into()),
        ..order(KEY, NAMES, Phase::Done, 0, T)
    };
    let aged = cert(KEY, NAMES, T - 80 * DAY, T + 10 * DAY);
    assert_eq!(plan(KEY, NAMES, Some(&aged), Some(&issued), T), Plan::Start);
}

#[test]
fn after_a_failed_order_the_next_one_waits_six_hours() {
    let o = order(KEY, NAMES, Phase::Failed, 0, T);
    assert_eq!(plan(KEY, NAMES, None, Some(&o), T + 3600), Plan::Nothing);
    assert_eq!(
        plan(
            KEY,
            NAMES,
            None,
            Some(&o),
            T + RETRY_AFTER_FAILURE_SECS.to_i64()
        ),
        Plan::Start
    );
}

fn master() -> MasterKey {
    MasterKey::new(1, [9; 32])
}

fn node(seed: &Seed, name: &str) -> Node {
    let (sign_pubkey, box_pubkey) = seed.public_keys();
    Node {
        id: 1,
        block_id: 1,
        slot: 0,
        name: name.into(),
        sign_pubkey,
        mesh_id: String::new(),
        box_pubkey,
        cluster_addr: "10.0.0.1:7000".into(),
        public_url: format!("https://{name}.s3-trial.azlin.io"),
        desired_release: None,
        created_at: 1,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    }
}

fn block() -> Block {
    Block {
        id: 1,
        name: "b1".into(),
        endpoint: "https://b1.s3-trial.azlin.io".into(),
        box_pubkey: String::new(),
        k: 4,
        m: 2,
        backend: "local".into(),
        created_at: 1,
    }
}

fn signed_node(n: &Node, m: &MasterKey) -> (Node, RowSig) {
    let sig = m.sign_row(&rowsig::node_msg(n, 3));
    (
        n.clone(),
        RowSig {
            sig: Some(sig),
            version: 3,
        },
    )
}

fn signed_block(b: &Block, m: &MasterKey) -> (Block, RowSig) {
    let sig = m.sign_row(&rowsig::block_msg(b));
    (
        b.clone(),
        RowSig {
            sig: Some(sig),
            version: 0,
        },
    )
}

#[test]
fn a_request_counts_only_under_a_signed_nodes_row_and_for_the_nodes_own_names() {
    let seed = Seed([7; 32]);
    let m = master();
    let signers = [m.clone()];
    let req = TlsRequest::sign(&seed, 1, CSR, &names(), T).unwrap();
    let n1 = signed_node(&node(&seed, "n1"), &m);
    let b1 = signed_block(&block(), &m);
    let csr = check_request(&req, Some(&n1), Some(&b1), &domains(), &signers).unwrap();
    assert_eq!(csr.key_sha256(), KEY);
    // a nodes row no master signed
    let planted = (n1.0.clone(), RowSig::default());
    let err = check_request(&req, Some(&planted), Some(&b1), &domains(), &signers).unwrap_err();
    assert!(err.contains("nodes row"), "{err}");
    // a request another key signed
    let forged = TlsRequest::sign(&Seed([8; 32]), 1, CSR, &names(), T).unwrap();
    assert!(check_request(&forged, Some(&n1), Some(&b1), &domains(), &signers).is_err());
    // the names of another node
    let n2 = signed_node(&node(&seed, "n2"), &m);
    let err = check_request(&req, Some(&n2), Some(&b1), &domains(), &signers).unwrap_err();
    assert!(err.contains("n2.s3-trial.azlin.io"), "{err}");
    // the block's name only from a signed block row
    let planted_block = (block(), RowSig::default());
    let err =
        check_request(&req, Some(&n1), Some(&planted_block), &domains(), &signers).unwrap_err();
    assert!(err.contains("b1.s3-trial.azlin.io"), "{err}");
    // no nodes row at all
    assert!(check_request(&req, None, Some(&b1), &domains(), &signers).is_err());
}

/// An account key whose "signature" is SHA-256 of the input twice (as in the proto tests).
struct FakeKey;

fn fake_sig(input: &[u8]) -> Vec<u8> {
    let h = azlin_proto::sha256(input);
    [h, h].concat()
}

impl Es256 for FakeKey {
    fn jwk(&self) -> Value {
        let csr = azlin_proto::acme::csr::Csr::from_pem(CSR).unwrap();
        azlin_proto::acme::jwk_of_point(&csr.p256.unwrap()).unwrap()
    }
    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>> {
        Box::pin(async move { Ok(fake_sig(input)) })
    }
}

/// The mock CA shared between ticks (each tick builds its server anew).
struct SharedCa(Arc<MockCa>);

impl AcmeHttp for SharedCa {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        self.0.send(req)
    }
}

fn mock() -> Arc<MockCa> {
    let mut ca = MockCa::new(
        "http://127.0.0.1:8785",
        Box::new(|_jwk: &Value, input: &[u8], sig: &[u8]| sig == fake_sig(input).as_slice()),
        Box::new(|_csr: &[u8], _names: &[String]| -> Result<String, String> {
            Ok(CERT.to_string())
        }),
    );
    ca.challenge_zone = Some(ZONE.into());
    ca.dns_token = Some("zone-token".into());
    Arc::new(ca)
}

fn renewer(ca: &Arc<MockCa>) -> Renewer {
    Renewer {
        http: Box::new(SharedCa(ca.clone())),
        key: Box::new(FakeKey),
        directory: ca.directory(),
        dns_api: ca.dns_api(),
        zone_id: "z1".into(),
        zone_name: ZONE.into(),
        zone_token: "zone-token".into(),
        timing: Timing::CRON,
    }
}

/// The columns of the two rows the cron writes, in the order its statements name them.
const ORDER_COLS: [&str; 10] = [
    "node_id",
    "key_sha256",
    "names",
    "phase",
    "state",
    "attempts",
    "next_at",
    "error",
    "created_at",
    "updated_at",
];
const CERT_COLS: [&str; 7] = [
    "node_id",
    "cert_pem",
    "key_sha256",
    "names",
    "not_before",
    "not_after",
    "updated_at",
];

/// A statement's typed arguments as an answer row.
fn row_of(cols: &[&'static str], args: &Value) -> Row {
    let args = args.as_array().cloned().unwrap_or_default();
    cols.iter()
        .zip(args)
        .map(|(c, a)| {
            let v = match a["type"].as_str() {
                Some("integer") => json!(a["value"].as_str().unwrap().parse::<i64>().unwrap()),
                Some("text") => a["value"].clone(),
                _ => Value::Null,
            };
            (*c, v)
        })
        .collect()
}

/// What Turso holds between ticks.
#[derive(Default, Clone)]
struct Db {
    order: Vec<Row>,
    cert: Vec<Row>,
}

fn request_row(r: &TlsRequest) -> Row {
    vec![
        ("node_id", json!(r.node_id)),
        ("csr_pem", json!(r.csr_pem)),
        ("key_sha256", json!(r.key_sha256)),
        ("names", json!(r.names)),
        ("created_at", json!(r.created_at)),
        ("sig", json!(r.sig)),
    ]
}

fn node_row(n: &Node) -> Row {
    vec![
        ("id", json!(n.id)),
        ("block_id", json!(n.block_id)),
        ("slot", json!(n.slot)),
        ("name", json!(n.name)),
        ("sign_pubkey", json!(n.sign_pubkey)),
        ("box_pubkey", json!(n.box_pubkey)),
        ("cluster_addr", json!(n.cluster_addr)),
        ("public_url", json!(n.public_url)),
        ("created_at", json!(n.created_at)),
        ("version", json!(0)),
        (
            "sig",
            json!(master_of_these_tests().sign_row(&rowsig::node_msg(n, 0))),
        ),
    ]
}

fn block_row(b: &Block) -> Row {
    vec![
        ("id", json!(b.id)),
        ("name", json!(b.name)),
        ("endpoint", json!(b.endpoint)),
        ("box_pubkey", json!(b.box_pubkey)),
        ("k", json!(b.k)),
        ("m", json!(b.m)),
        ("backend", json!(b.backend)),
        ("created_at", json!(b.created_at)),
        (
            "sig",
            json!(master_of_these_tests().sign_row(&rowsig::block_msg(b))),
        ),
    ]
}

/// One cron tick at `now` against `db`: the rows it wrote carried into `db`; what it reported.
fn tick(ca: &Arc<MockCa>, req: &TlsRequest, seed: &Seed, db: &mut Db, now: i64) -> Vec<String> {
    let answers = vec![
        (
            "from node_config",
            vec![vec![
                ("value", json!("s3-trial.azlin.io")),
                ("version", json!(0)),
                (
                    "sig",
                    json!(master_of_these_tests().sign_row(&rowsig::config_msg(
                        azlin_proto::acme::node::TLS_DOMAINS_KEY,
                        "s3-trial.azlin.io",
                        0
                    ))),
                ),
            ]],
        ),
        ("from tls_requests", vec![request_row(req)]),
        ("from nodes", vec![node_row(&node(seed, "n1"))]),
        ("from blocks", vec![block_row(&block())]),
        ("from tls_node_certs", db.cert.clone()),
        ("from acme_orders", db.order.clone()),
    ];
    let (svc, _, sent) = scripted_sent(answers);
    let svc = svc.with_renewer(Some(renewer(ca)));
    let problems = ready(renew(&svc, now));
    for st in sent.lock().unwrap().iter() {
        let sql = st["sql"].as_str().unwrap_or("");
        if sql.starts_with("insert into acme_orders") {
            db.order = vec![row_of(&ORDER_COLS, &st["args"])];
        }
        if sql.starts_with("insert into tls_node_certs") {
            db.cert = vec![row_of(&CERT_COLS, &st["args"])];
        }
    }
    problems
        .iter()
        .map(|p| {
            assert_eq!(p.kind, EVENT_RENEW);
            p.message.clone()
        })
        .collect()
}

fn field(row: &[(&'static str, Value)], name: &str) -> Value {
    row.iter()
        .find(|(c, _)| *c == name)
        .map(|(_, v)| v.clone())
        .unwrap_or(Value::Null)
}

#[test]
fn the_cron_orders_a_nodes_certificate_one_step_per_tick_and_writes_it_back() {
    let ca = mock();
    let seed = Seed([7; 32]);
    let req = TlsRequest::sign(&seed, 1, CSR, &names(), T).unwrap();
    let mut db = Db::default();
    let mut now = T;
    let mut phases = Vec::new();
    for _ in 0..12 {
        let reported = tick(&ca, &req, &seed, &mut db, now);
        assert!(reported.is_empty(), "{reported:?}");
        phases.push(field(&db.order[0], "phase"));
        now += 300;
        if !db.cert.is_empty() {
            break;
        }
    }
    assert_eq!(
        phases.first(),
        Some(&json!("authorize")),
        "the first tick opens the order: {phases:?}"
    );
    assert_eq!(phases.last(), Some(&json!("done")), "{phases:?}");
    let c = &db.cert[0];
    assert_eq!(field(c, "node_id"), json!(1));
    assert_eq!(field(c, "cert_pem"), json!(CERT));
    assert_eq!(field(c, "key_sha256"), json!(KEY));
    assert_eq!(field(c, "names"), json!(NAMES));
    assert_eq!(field(c, "not_after"), json!(2_524_435_200_i64));
    assert_eq!(ca.issued(), 1);
    assert_eq!(ca.record_count(), 0, "every TXT record is gone");
    // the next tick has nothing to do: the certificate is fresh
    let asked = ca.log().len();
    let order_before = db.order.clone();
    assert!(tick(&ca, &req, &seed, &mut db, now).is_empty());
    assert_eq!(ca.log().len(), asked);
    assert_eq!(db.order, order_before);
}

#[test]
fn a_request_that_does_not_verify_is_refused_said_once_and_ordered_never() {
    let ca = mock();
    let seed = Seed([7; 32]);
    // signed with another key than the node's
    let req = TlsRequest::sign(&Seed([8; 32]), 1, CSR, &names(), T).unwrap();
    let mut db = Db::default();
    let first = tick(&ca, &req, &seed, &mut db, T);
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].contains("refused"), "{first:?}");
    assert_eq!(field(&db.order[0], "phase"), json!("failed"));
    assert!(ca.log().is_empty(), "nothing went to the CA");
    let again = tick(&ca, &req, &seed, &mut db, T + 300);
    assert!(again.is_empty(), "said once: {again:?}");
}

#[test]
fn a_ca_that_stays_down_fails_the_order_after_its_attempts_and_says_so() {
    let ca = mock();
    ca.set_faults(|f| f.down = true);
    let seed = Seed([7; 32]);
    let req = TlsRequest::sign(&seed, 1, CSR, &names(), T).unwrap();
    let mut db = Db::default();
    let mut said = Vec::new();
    let mut now = T;
    for _ in 0..(MAX_ATTEMPTS + 2) {
        said.extend(tick(&ca, &req, &seed, &mut db, now));
        now += 300;
    }
    assert_eq!(field(&db.order[0], "phase"), json!("failed"));
    let error = field(&db.order[0], "error");
    assert!(error.as_str().unwrap_or("").contains("503"), "{error}");
    assert_eq!(said.len(), 1, "one report when it fails: {said:?}");
    assert!(db.cert.is_empty());
}

#[test]
fn a_failed_challenge_fails_the_order_with_what_the_ca_saw() {
    let ca = mock();
    ca.set_faults(|f| f.corrupt_dns = true);
    let seed = Seed([7; 32]);
    let req = TlsRequest::sign(&seed, 1, CSR, &names(), T).unwrap();
    let mut db = Db::default();
    let mut said = Vec::new();
    let mut now = T;
    for _ in 0..8 {
        said.extend(tick(&ca, &req, &seed, &mut db, now));
        now += 300;
    }
    assert_eq!(field(&db.order[0], "phase"), json!("failed"));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("Incorrect TXT record"), "{said:?}");
    assert_eq!(ca.record_count(), 0);
}

#[test]
fn without_tls_domains_or_a_renewer_the_cron_does_nothing() {
    let ca = mock();
    let seed = Seed([7; 32]);
    let req = TlsRequest::sign(&seed, 1, CSR, &names(), T).unwrap();
    let (svc, seen, _) = scripted_sent(vec![("from tls_requests", vec![request_row(&req)])]);
    assert!(ready(renew(&svc, T)).is_empty());
    assert!(
        seen.lock().unwrap().is_empty(),
        "no renewer: not even a query"
    );
    let svc = svc.with_renewer(Some(renewer(&ca)));
    assert!(ready(renew(&svc, T)).is_empty());
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains("tls_requests")),
        "no tls_domains: the requests are not read"
    );
    assert!(ca.log().is_empty());
}
