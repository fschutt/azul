use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::hrana::{ready, Client, HttpPost, Stmt};

/// One request: the address, the token, and the statements in it.
type Sent = (String, String, Vec<String>);

/// Answers every statement with no rows and writes down who was asked what.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<Sent>>>);

impl Asked {
    fn taken(&self) -> Vec<Sent> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl HttpPost for Asked {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let requests = body["requests"].as_array().unwrap();
        let sqls: Vec<String> = requests
            .iter()
            .filter_map(|r| r["stmt"]["sql"].as_str().map(String::from))
            .collect();
        let result = json!({ "cols": [], "rows": [], "affected_row_count": 0 });
        let ok = json!({ "type": "ok", "response": { "type": "execute", "result": result } });
        let answer = json!({ "results": vec![ok; requests.len()] }).to_string();
        let sent = (url.to_string(), bearer.unwrap_or("").to_string(), sqls);
        self.0.lock().unwrap().push(sent);
        Box::pin(async move { Ok((200, answer.into_bytes())) })
    }
}

/// `rel` lies at an address of its own, everything else at the one of `ctl`.
fn rel_moved() -> (Client<Asked>, Asked) {
    let asked = Asked::default();
    let place = Place::new("libsql://rel.test", "token of rel".to_string().into());
    let moved = Moved::new(BTreeMap::from([(Db::Rel, place)]));
    let client = Client::new(
        asked.clone(),
        "https://ctl.test",
        Some("token of ctl".into()),
    );
    (client.with_moved(moved), asked)
}

const IMAGES: &str = "select version from images";
const SERVERS: &str = "select id from nodes";
const REL: (&str, &str) = ("https://rel.test/v2/pipeline", "token of rel");
const CTL: (&str, &str) = ("https://ctl.test/v2/pipeline", "token of ctl");

fn sent(to: (&str, &str), sqls: &[&str]) -> Sent {
    let sqls = sqls.iter().map(|sql| (*sql).to_string()).collect();
    (to.0.to_string(), to.1.to_string(), sqls)
}

/// RED when a statement goes to the address where its table was last year, or a token to a database that it is not for.
#[test]
fn a_statement_goes_where_its_table_lies() {
    let (client, asked) = rel_moved();
    for (sql, to) in [
        (IMAGES, REL),
        (SERVERS, CTL),
        ("select unixepoch() as now", CTL),
        ("select version from schema_meta", CTL),
        ("insert into release_blobs(version) values('1')", REL),
    ] {
        ready(client.query(sql, vec![])).unwrap();
        assert_eq!(asked.taken(), [sent(to, &[sql])], "{sql}");
    }
    let many = [IMAGES, IMAGES, SERVERS, IMAGES].map(|sql| Stmt::new(sql, vec![]));
    let rows = ready(client.execute_many(&many)).unwrap();
    assert_eq!(rows.len(), 4);
    let runs = [
        sent(REL, &[IMAGES, IMAGES]),
        sent(CTL, &[SERVERS]),
        sent(REL, &[IMAGES]),
    ];
    assert_eq!(asked.taken(), runs);
}

/// Half of a transaction is worse than none, and an answer without the rows of the other database is a wrong one.
#[test]
fn what_would_need_two_databases_is_not_sent() {
    let (client, asked) = rel_moved();
    let joined = "select i.version from images i join nodes n on n.id = i.id";
    let refused = |e: HranaError| assert!(matches!(e, HranaError::WrongDatabase { .. }), "{e}");
    refused(ready(client.query(joined, vec![])).unwrap_err());
    let both = [IMAGES, SERVERS].map(|sql| Stmt::new(sql, vec![]));
    refused(ready(client.transaction(&both)).unwrap_err());
    // the first of the two could be sent: it is not
    let late = [IMAGES, joined].map(|sql| Stmt::new(sql, vec![]));
    refused(ready(client.execute_many(&late)).unwrap_err());
    assert_eq!(asked.taken(), []);

    let one = Client::new(asked.clone(), "https://ctl.test", None);
    ready(one.query(joined, vec![])).unwrap();
    assert_eq!(asked.taken().len(), 1, "nothing has moved here");
}

/// RED when the daily backup leaves out the releases because they lie at another address, or takes the old rows that are still at the
/// one of `ctl`.
#[test]
fn the_backup_asks_every_address_which_tables_are_there() {
    let (client, asked) = rel_moved();
    let of = |table| client.moved().of_table(table);
    assert_eq!(of("images"), Some(Db::Rel));
    assert_eq!([of("nodes"), of("schema_meta")], [None, None]);

    // both answer that they have none: an export of that is refused, and says what it does not have
    let refused = ready(crate::backup::read_export(&client, "trial", 1)).unwrap_err();
    assert!(
        refused.to_string().contains("no table of ctl, rel, ops"),
        "{refused}"
    );
    let to: Vec<(String, String)> = asked
        .taken()
        .into_iter()
        .map(|(url, token, _)| (url, token))
        .collect();
    assert_eq!(
        to,
        [CTL, REL].map(|(url, token)| (url.to_string(), token.to_string()))
    );
}

#[test]
fn no_token_is_printed() {
    let (client, _) = rel_moved();
    let text = format!("{:?}", client.moved());
    assert!(
        text.contains("rel.test") && !text.contains("token"),
        "{text}"
    );
}
