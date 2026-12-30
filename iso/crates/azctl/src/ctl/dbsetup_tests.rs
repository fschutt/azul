//! "Make and check the databases" (ARCH29 9.12.6): the databases are made and a token minted for each, each database takes its own schema file through a handle that
//! refuses the others' tables, and the version is recorded in its own `schema_meta`.

use std::sync::Arc;

use azlin_proto::dbs::{Handle, Mode};
use azlin_proto::hrana::{Client, HttpPost};

use super::*;
use crate::ctl::turso::tests::{platform as test_platform, Turso};

/// The client's transport straight into the stand-in's handler: no socket, the same requests.
#[derive(Clone)]
pub(crate) struct Direct(Arc<crate::localdb::Standin>);

impl HttpPost for Direct {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let path = url.trim_start_matches("http://db.test");
            let auth = bearer.map(|t| format!("Bearer {t}"));
            let r = self.0.handle("POST", path, auth.as_deref(), &body);
            Ok((r.status, r.body))
        })
    }
}

/// An empty database.
pub(crate) fn empty() -> Client<Direct> {
    let stand = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
    Client::new(Direct(stand), "http://db.test", None)
}

fn standin_handle(db: Db) -> (Handle<Direct>, Client<Direct>) {
    let stand = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
    let client = Client::new(Direct(stand), "http://db.test", None);
    (Handle::new(db, client.clone(), Mode::Refuse), client)
}

/// The names the set's databases and providers have.
#[test]
fn arch31_4p_the_set_names_its_databases_and_providers() {
    assert_eq!(database_name("trial", Db::Ops), "azlin-trial-ops");
    assert_eq!(database_name("live", Db::Biz), "azlin-live-biz");
    assert_eq!(provider_name(Db::Accounts), "db-accounts");
    assert_eq!(NEW, [Db::Ops, Db::Accounts, Db::Biz]);
}

/// The three databases are made at the Platform with a token each, in order, and a refusal names the database it came on.
#[tokio::test]
async fn arch31_4p_the_new_databases_are_made_with_a_token_each() {
    let turso = Turso::new(false);
    let made = make(&test_platform(), &turso, "trial", &NEW)
        .await
        .expect("made");
    assert_eq!(
        made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["azlin-trial-ops", "azlin-trial-accounts", "azlin-trial-biz"]
    );
    assert!(made[1].url.ends_with("azlin-trial-accounts.turso.test"));
    assert_eq!(made[2].token.expose(), "tok:azlin-trial-biz:1");
    assert_eq!(turso.names().len(), 3);
    // made a second time: Turso's own refusal, with the name
    turso.refuse_suffix("-biz");
    let e = make(&test_platform(), &turso, "again", &[Db::Biz])
        .await
        .err()
        .expect("refused");
    assert!(format!("{e:#}").contains("azlin-again-biz"), "{e:#}");
}

/// Each database takes ITS schema file and no other's: accounts has the drives and not the checkouts, its `schema_meta` has the version, and the handle that
/// would apply a file naming another database's table is refused before anything is sent.
#[tokio::test]
async fn arch31_4p_each_database_takes_its_own_schema_and_records_its_version() {
    let (accounts, raw) = standin_handle(Db::Accounts);
    let n = apply(&accounts).await.expect("applied");
    assert!(n > 15, "the statements of common.sql and accounts.sql: {n}");
    raw.query("select count(*) as n from drives", vec![])
        .await
        .expect("accounts has the drives");
    assert!(
        raw.query("select count(*) as n from checkouts", vec![])
            .await
            .is_err(),
        "accounts has no table of biz"
    );
    let version = raw
        .query("select version from schema_meta where id = 1", vec![])
        .await
        .unwrap();
    assert_eq!(
        version.first().unwrap().i64("version"),
        azlin_proto::hrana::SCHEMA_VERSION
    );
    // every database has a file, and a handle that takes the tables of its own database alone accepts it
    for db in Db::ALL {
        let (_, client) = standin_handle(db);
        apply(&Handle::apart(db, client))
            .await
            .unwrap_or_else(|e| panic!("{}: {e:#}", db.name()));
    }
    // a handle of biz refuses accounts' file
    let (biz, _) = standin_handle(Db::Biz);
    let e = biz
        .apply_schema(azlin_proto::schema::ACCOUNTS)
        .await
        .expect_err("accounts' file on biz");
    assert!(
        matches!(e, azlin_proto::hrana::HranaError::WrongDatabase { .. }),
        "{e:?}"
    );
}
