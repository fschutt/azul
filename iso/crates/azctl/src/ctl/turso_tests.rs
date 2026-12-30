//! The Platform API client and the group probe (X-DELTA-FACTS1-2) against a model of the service: databases in a group, tokens that end when their database's
//! (or, in the model of the worst case, their GROUP's) signing key is rotated, and a delete that leaves nothing behind.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use azlin_proto::units::Days;

use super::*;

const ONE_RESULT: &str = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;

#[derive(Default)]
struct World {
    /// name -> (group, key version of the database)
    dbs: BTreeMap<String, (String, u32)>,
    group_keys: BTreeMap<String, u32>,
    /// Whether an invalidation reaches the whole group (what the CLI's documentation warns of).
    group_revokes: bool,
    /// A name that ends with this cannot be made.
    refuse_suffix: Option<&'static str>,
    calls: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct Turso(Arc<Mutex<World>>);

impl Turso {
    pub(crate) fn new(group_revokes: bool) -> Turso {
        Turso(Arc::new(Mutex::new(World {
            group_revokes,
            ..World::default()
        })))
    }

    fn add(&self, name: &str, group: &str) {
        let mut w = self.0.lock().unwrap();
        w.dbs.insert(name.to_string(), (group.to_string(), 1));
        w.group_keys.entry(group.to_string()).or_insert(1);
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().dbs.keys().cloned().collect()
    }

    pub(crate) fn refuse_suffix(&self, suffix: &'static str) {
        self.0.lock().unwrap().refuse_suffix = Some(suffix);
    }

    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.clone()
    }
}

impl World {
    fn version(&self, name: &str) -> Option<u32> {
        let (group, own) = self.dbs.get(name)?;
        Some(if self.group_revokes {
            self.group_keys[group]
        } else {
            *own
        })
    }
}

fn answer(status: u16, v: serde_json::Value) -> Result<(u16, Vec<u8>), String> {
    Ok((status, v.to_string().into_bytes()))
}

impl Wire for Turso {
    fn call<'a>(
        &'a self,
        method: &'static str,
        url: &'a str,
        bearer: &'a str,
        body: Option<Vec<u8>>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let path = url
            .split_once("/v1/organizations/acme")
            .map_or("", |(_, rest)| rest)
            .to_string();
        let read_only = path.contains("authorization=read-only");
        let path = path.split('?').next().unwrap_or("").to_string();
        let mut w = self.0.lock().unwrap();
        w.calls.push(format!("{method} {path}"));
        let result = if bearer != "platform-token" {
            answer(401, serde_json::json!({"error": "invalid token"}))
        } else if method == "POST" && path == "/databases" {
            let v: serde_json::Value =
                serde_json::from_slice(&body.unwrap_or_default()).unwrap_or_default();
            let (name, group) = (
                v["name"].as_str().unwrap_or("").to_string(),
                v["group"].as_str().unwrap_or("").to_string(),
            );
            if w.refuse_suffix.is_some_and(|s| name.ends_with(s)) {
                answer(
                    403,
                    serde_json::json!({"error": "not allowed to make this database"}),
                )
            } else {
                w.dbs.insert(name.clone(), (group.clone(), 1));
                w.group_keys.entry(group).or_insert(1);
                answer(
                    200,
                    serde_json::json!({"database": {"Name": name, "Hostname": format!("{name}.turso.test")}}),
                )
            }
        } else if method == "GET" && path == "/databases" {
            let names: Vec<_> = w
                .dbs
                .keys()
                .map(|n| serde_json::json!({"Name": n}))
                .collect();
            answer(200, serde_json::json!({"databases": names}))
        } else if method == "GET" {
            let name = path.trim_start_matches("/databases/");
            match w.dbs.get(name) {
                Some(_) => answer(
                    200,
                    serde_json::json!({"database": {"Name": name, "Hostname": format!("{name}.turso.test")}}),
                ),
                None => answer(404, serde_json::json!({"error": "no such database"})),
            }
        } else if let Some(name) = path
            .strip_prefix("/databases/")
            .and_then(|r| r.strip_suffix("/auth/tokens"))
        {
            match w.version(name) {
                Some(v) => {
                    let tables: serde_json::Value =
                        serde_json::from_slice(&body.unwrap_or_default()).unwrap_or_default();
                    let kind = match (read_only, tables.get("fine_grained_permissions").is_some()) {
                        (true, _) => "read",
                        (false, true) => "server",
                        (false, false) => "tok",
                    };
                    answer(
                        200,
                        serde_json::json!({"jwt": format!("{kind}:{name}:{v}")}),
                    )
                }
                None => answer(404, serde_json::json!({"error": "no such database"})),
            }
        } else if let Some(name) = path
            .strip_prefix("/databases/")
            .and_then(|r| r.strip_suffix("/auth/rotate"))
        {
            match w.dbs.get(name).cloned() {
                Some((group, _)) => {
                    if w.group_revokes {
                        *w.group_keys.get_mut(&group).unwrap() += 1;
                    } else {
                        w.dbs.get_mut(name).unwrap().1 += 1;
                    }
                    answer(200, serde_json::json!({}))
                }
                None => answer(404, serde_json::json!({"error": "no such database"})),
            }
        } else if method == "DELETE" {
            let name = path.trim_start_matches("/databases/").to_string();
            match w.dbs.remove(&name) {
                Some(_) => answer(200, serde_json::json!({"database": name})),
                None => answer(404, serde_json::json!({"error": "no such database"})),
            }
        } else {
            answer(404, serde_json::json!({"error": "no route"}))
        };
        Box::pin(async move { result })
    }
}

impl HttpPost for Turso {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let w = self.0.lock().unwrap();
        let opens = w.dbs.keys().any(|name| {
            let token = w.version(name).map(|v| format!(":{name}:{v}"));
            url.contains(&format!("{name}.turso.test"))
                && token.is_some_and(|t| bearer.is_some_and(|b| b.ends_with(&t)))
        });
        let (status, body) = if opens {
            (200, ONE_RESULT)
        } else {
            (401, "unauthorized")
        };
        Box::pin(async move { Ok((status, body.as_bytes().to_vec())) })
    }
}

pub(crate) fn platform() -> Platform {
    Platform {
        api_token: Secret::new("platform-token".to_string()),
        org: "acme".to_string(),
        group: "default".to_string(),
        base: None,
    }
}

/// The calls of the Platform API: a database is made (its address comes back), a token of it is minted, the databases are listed, and one is deleted.
#[tokio::test]
async fn arch31_4p_the_platform_makes_mints_lists_and_deletes() {
    let turso = Turso::new(false);
    let p = platform();
    let url = p
        .create_database(&turso, "azlin-trial-ops")
        .await
        .expect("made");
    assert_eq!(url, "libsql://azlin-trial-ops.turso.test");
    assert_eq!(
        p.mint_full(&turso, "azlin-trial-ops", Days::new(30))
            .await
            .unwrap(),
        "tok:azlin-trial-ops:1"
    );
    assert_eq!(p.databases(&turso).await.unwrap(), ["azlin-trial-ops"]);
    p.delete_database(&turso, "azlin-trial-ops")
        .await
        .expect("deleted");
    assert!(turso.names().is_empty());
    // a token of the wrong kind is Turso's refusal, in words
    let wrong = Platform {
        api_token: Secret::new("nope".to_string()),
        ..platform()
    };
    let e = wrong
        .create_database(&turso, "x")
        .await
        .expect_err("refused");
    assert!(e.contains("401") && e.contains("invalid token"), "{e}");
}

/// A group that revokes as a whole: the second database's token stops, the line says `yes`, both throw-away databases are gone, and a leftover of an
/// interrupted earlier run was swept before.
#[tokio::test]
async fn arch31_4p_a_group_that_revokes_as_a_whole_is_found_and_nothing_is_left() {
    let turso = Turso::new(true);
    turso.add("azlin-check-old-a", "default");
    turso.add("azlin-trial", "default");
    let found = group_revoke(&platform(), &turso, &turso, "run1").await;
    assert_eq!(found, GroupRevoke::Yes);
    assert_eq!(found.line(), "GROUP-REVOKE: yes");
    assert_eq!(
        turso.names(),
        ["azlin-trial"],
        "the environment's own database is untouched, the throw-aways and the leftover are gone"
    );
    assert!(turso
        .calls()
        .contains(&"DELETE /databases/azlin-check-old-a".to_string()));
}

/// A group that revokes per database: the second database's token still opens it, the line says `no`.
#[tokio::test]
async fn arch31_4p_a_group_that_revokes_per_database_is_found_too() {
    let turso = Turso::new(false);
    let found = group_revoke(&platform(), &turso, &turso, "run2").await;
    assert_eq!(found, GroupRevoke::No);
    assert_eq!(found.line(), "GROUP-REVOKE: no");
    assert!(turso.names().is_empty());
}

/// A probe that cannot be made says why and is information, never a STOP: no right to make databases, a database that could not be made after the first
/// (which is deleted), a wrong Platform token.
#[tokio::test]
async fn arch31_4p_a_probe_that_cannot_be_made_says_why_and_leaves_nothing() {
    let turso = Turso::new(true);
    turso.0.lock().unwrap().refuse_suffix = Some("-b");
    let found = group_revoke(&platform(), &turso, &turso, "run3").await;
    let GroupRevoke::NotTried(why) = &found else {
        panic!("{found:?}");
    };
    assert!(why.contains("second database could not be made"), "{why}");
    assert!(
        found.line().starts_with("GROUP-REVOKE: not tried ("),
        "{}",
        found.line()
    );
    assert!(
        turso.names().is_empty(),
        "the first throw-away is deleted again"
    );
    let wrong = Platform {
        api_token: Secret::new("nope".to_string()),
        ..platform()
    };
    let found = group_revoke(&wrong, &turso, &turso, "run4").await;
    assert!(
        matches!(&found, GroupRevoke::NotTried(w) if w.contains("no right to make a database")),
        "{found:?}"
    );
}

/// RED when a server gets a token that writes where the plan has it read: Turso makes a full one when nobody says otherwise.
#[tokio::test]
async fn a_token_says_what_its_holder_may_do() {
    let turso = Turso::new(false);
    let p = platform();
    let name = "azlin-trial-rel";
    p.create_database(&turso, name).await.unwrap();
    for (may, kind) in [
        (May::Read, "read"),
        (May::Write, "tok"),
        (May::AsServer, "server"),
    ] {
        let token = p.mint(&turso, name, Days::new(1), may).await.unwrap();
        assert_eq!(token, format!("{kind}:{name}:1"));
    }
    let there = p.address(&turso, name).await.unwrap();
    assert_eq!(
        there.as_deref(),
        Some("libsql://azlin-trial-rel.turso.test")
    );
    assert_eq!(p.address(&turso, "azlin-trial-ops").await, Ok(None));
}
