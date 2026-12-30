//! `azctl db check-scope` (ARCH29 9.12.3, 4PD-6): the report of a check over four databases with their own keys, a set that is not split, a database whose
//! token is not stored, and the descriptors an environment's providers make.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use super::*;
use crate::ctl::providers::configured::ProviderConfig;

const ONE_RESULT: &str = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;

/// A transport that answers by the pair of the URL and the bearer.
#[derive(Clone)]
struct Keyed(Arc<Vec<(&'static str, &'static str)>>);

impl HttpPost for Keyed {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let opens = self
            .0
            .iter()
            .any(|(u, t)| url.contains(u) && Some(*t) == bearer);
        let (status, body) = if opens {
            (200, ONE_RESULT)
        } else {
            (401, "unauthorized")
        };
        Box::pin(async move { Ok((status, body.as_bytes().to_vec())) })
    }
}

fn descriptor(db: Db, url: &str, token: Option<&str>, described: bool) -> Descriptor {
    Descriptor {
        db,
        url: url.to_string(),
        token: token.map(|t| Secret::new(t.to_string())),
        described,
    }
}

fn split_set() -> Vec<Descriptor> {
    vec![
        descriptor(Db::Ctl, "libsql://ctl.test", Some("t-ctl"), true),
        descriptor(Db::Ops, "libsql://ops.test", Some("t-ops"), true),
        descriptor(Db::Accounts, "libsql://accounts.test", Some("t-acc"), true),
        descriptor(Db::Biz, "libsql://biz.test", Some("t-biz"), true),
    ]
}

fn opens(pairs: &[(&'static str, &'static str)]) -> Keyed {
    Keyed(Arc::new(pairs.to_vec()))
}

/// Four databases with their own keys: `ALL GOOD`, sixteen pair lines, none of them with a token in it. The same set with a key that opens another
/// database is `STOP: azctl biz opened accounts`.
#[tokio::test]
async fn arch31_4p_a_split_set_with_its_own_keys_is_all_good_and_a_leak_is_a_stop() {
    let http = opens(&[
        ("ctl.test", "t-ctl"),
        ("ops.test", "t-ops"),
        ("accounts.test", "t-acc"),
        ("biz.test", "t-biz"),
    ]);
    let r = check_with(&http, &split_set(), Vec::new()).await;
    assert_eq!(r.line(), "ALL GOOD");
    assert!(r.good());
    let lines = r.pair_lines();
    assert_eq!(lines.len(), 16);
    assert!(lines.iter().all(|l| l.starts_with("ok  ")), "{lines:?}");
    assert!(
        lines
            .iter()
            .all(|l| !l.contains("t-ctl") && !l.contains("t-biz")),
        "no token in a line"
    );
    let leaky = opens(&[
        ("ctl.test", "t-ctl"),
        ("ops.test", "t-ops"),
        ("accounts.test", "t-acc"),
        ("biz.test", "t-biz"),
        ("accounts.test", "t-biz"),
    ]);
    let r = check_with(&leaky, &split_set(), Vec::new()).await;
    assert_eq!(r.line(), "STOP: azctl biz opened accounts");
    assert!(!r.good());
    assert!(r
        .pair_lines()
        .iter()
        .any(|l| l.starts_with("STOP azctl biz on accounts")));
}

/// A database with no provider is `ctl`'s own, and the set is `NOT SPLIT`, never `ALL GOOD`; a described database whose token is not stored stops the
/// check before any probe says anything.
#[tokio::test]
async fn arch31_4p_an_undescribed_database_is_not_split_and_a_missing_token_is_a_stop() {
    let one = vec![
        descriptor(Db::Ctl, "libsql://one.test", Some("t"), true),
        descriptor(Db::Ops, "libsql://one.test", None, false),
        descriptor(Db::Accounts, "libsql://one.test", None, false),
        descriptor(Db::Biz, "libsql://one.test", None, false),
    ];
    let http = opens(&[("one.test", "t")]);
    let r = check_with(&http, &one, Vec::new()).await;
    assert!(r.line().starts_with("NOT SPLIT: "), "{}", r.line());
    assert!(!r.good());
    let mut missing = split_set();
    missing[1].token = None;
    let http = opens(&[("ctl.test", "t-ctl")]);
    let r = check_with(&http, &missing, Vec::new()).await;
    assert!(
        r.line()
            .starts_with("STOP: azctl has no stored token for ops"),
        "{}",
        r.line()
    );
    assert!(!r.good());
}

/// Tokens other roles hold join the check as `extra` subjects and are tried on every database like AzCtl's own.
#[tokio::test]
async fn arch31_4p_the_tokens_of_other_roles_are_tried_on_every_database_too() {
    let http = opens(&[
        ("ctl.test", "t-ctl"),
        ("ops.test", "t-ops"),
        ("accounts.test", "t-acc"),
        ("biz.test", "t-biz"),
        ("ctl.test", "t-node"),
        ("ops.test", "t-node"),
    ]);
    let node = Subject {
        label: "node-shaped".to_string(),
        own: Db::Ctl,
        token: Secret::new("t-node".to_string()),
    };
    let r = check_with(&http, &split_set(), vec![node]).await;
    assert_eq!(
        r.line(),
        "STOP: node-shaped opened ops",
        "the launch gate: a node reaches no private database"
    );
}

/// An environment is split when any database of the set besides ctl has a provider; its ctl then applies its own schema file.
#[test]
fn arch31_4p_an_environment_with_a_database_provider_is_split() {
    let mut cfg = CtlConfig::default();
    assert!(!is_split(&cfg, "trial"));
    let fields: BTreeMap<String, String> = [("database".to_string(), "biz".to_string())]
        .into_iter()
        .collect();
    cfg.envs
        .entry("trial".into())
        .or_default()
        .providers
        .insert(
            "db-biz".into(),
            ProviderConfig {
                kind: "turso-database".into(),
                fields,
            },
        );
    assert!(is_split(&cfg, "trial"));
    assert!(
        !is_split(&cfg, "live"),
        "another environment's providers are not this one's"
    );
}

/// The descriptors of an environment: `ctl` from its URL, a database with a provider from the provider, a database without one as `ctl`'s own.
#[test]
fn arch31_4p_the_descriptors_name_ctl_and_the_databases_that_have_a_provider() {
    let mut cfg = CtlConfig::default();
    cfg.set("envs.trial.turso_url", "libsql://ctl.test")
        .unwrap();
    let fields: BTreeMap<String, String> = [
        ("database".to_string(), "accounts".to_string()),
        ("url".to_string(), "libsql://accounts.test".to_string()),
    ]
    .into_iter()
    .collect();
    cfg.envs
        .entry("trial".into())
        .or_default()
        .providers
        .insert(
            "db-accounts".into(),
            ProviderConfig {
                kind: "turso-database".into(),
                fields,
            },
        );
    if crate::ctx::var("AZLIN_TURSO_URL").is_ok() {
        return;
    }
    let ds = descriptors(&cfg, "trial").expect("descriptors");
    assert_eq!(ds.iter().map(|d| d.db).collect::<Vec<_>>(), SET);
    let by = |db: Db| ds.iter().find(|d| d.db == db).unwrap();
    assert_eq!(by(Db::Accounts).url, "libsql://accounts.test");
    assert!(by(Db::Accounts).described);
    assert_eq!(
        by(Db::Ops).url,
        "libsql://ctl.test",
        "no provider: ctl's own"
    );
    assert!(!by(Db::Ops).described && !by(Db::Biz).described);
    let shown = format!("{ds:?}");
    assert!(
        !shown.contains("token\": Some(\""),
        "a descriptor prints no token: {shown}"
    );
}

/// `rel` has an address of its own: azctl's connection asks there for the images, and the check tries its token too. One without a token
/// stops the command: the old place still has the rows of last year.
#[test]
fn a_moved_database_is_asked_at_its_own_address() {
    let mut cfg = CtlConfig::default();
    let e = cfg.envs.entry("trial".to_string()).or_default();
    e.turso_url = Some("libsql://ctl.test".to_string());
    let rel = ProviderConfig {
        kind: "turso-database".to_string(),
        fields: BTreeMap::from([
            ("database".to_string(), "rel".to_string()),
            ("url".to_string(), "libsql://rel.test".to_string()),
        ]),
    };
    e.providers.insert("db-rel".to_string(), rel);
    let e = moved(&cfg, "trial").expect_err("no token is stored");
    assert!(e.to_string().contains("no token"), "{e:#}");

    let ds = descriptors(&cfg, "trial").expect("descriptors");
    let listed: Vec<(Db, bool)> = ds.iter().map(|d| (d.db, d.described)).collect();
    let own = |db| (db, true);
    let at_ctl = |db| (db, false);
    assert_eq!(
        listed,
        [
            own(Db::Ctl),
            own(Db::Rel),
            at_ctl(Db::Ops),
            at_ctl(Db::Accounts),
            at_ctl(Db::Biz)
        ]
    );
}
