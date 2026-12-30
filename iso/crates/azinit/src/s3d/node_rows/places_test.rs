use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use azlin_proto::placement::endpoints::NotTaken;
use azlin_proto::placement::endpoints::{NotTaken, OpenAuth};
use azlin_proto::placement::fixture::{
    databases, databases_at, issuer, map_key, map_key_of, root_of, unseal_of, vouched, vouched_by,
};
use azlin_proto::placement::sign::MapKey;

use super::super::program::{Answer, Answers, Program, Question};
use super::super::statement::Tests;
use super::*;

const T0: i64 = 1_760_000_000;

/// The databases of the world: each address, and the tokens that it lets in.
#[derive(Clone, Default)]
struct World {
    lets_in: Arc<Mutex<BTreeMap<String, Vec<String>>>>,
    /// Who was asked, with which token.
    asked: Arc<Mutex<Vec<(String, String)>>>,
}

impl World {
    fn has(self, url: &str, tokens: &[&str]) -> World {
        let tokens = tokens.iter().map(|t| (*t).to_string()).collect();
        let url = format!("https://{url}/v2/pipeline");
        self.lets_in.lock().unwrap().insert(url, tokens);
        self
    }

    fn asked(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    /// The program of server 1, which begins at `old.test`.
    fn program(&self) -> Program<World> {
        let begins = Client::new(self.clone(), "https://old.test", Some("first".to_string()));
        let world = self.clone();
        let places = Places::new(issuer(), move |at: &OpenAddress| match &at.auth {
            OpenAuth::Bearer(token) => {
                let token = Some(token.to_string());
                Ok(Client::new(world.clone(), &at.url, token))
            }
            OpenAuth::Basic { .. } => Err("a token only".to_string()),
        });
        Program::new(begins, 1, Tests::No).that_moves(places)
    }
}

impl HttpPost for World {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        _: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let token = bearer.unwrap_or_default().to_string();
        let known = self.lets_in.lock().unwrap().get(url).cloned();
        self.asked
            .lock()
            .unwrap()
            .push((url.to_string(), token.clone()));
        let rows = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}}]}"#;
        Box::pin(async move {
            match known {
                None => Err("nobody is there".to_string()),
                Some(tokens) if tokens.contains(&token) => Ok((200, rows.into())),
                Some(_) => Ok((401, "not this token".into())),
            }
        })
    }
}

/// List 2 of server `id`, all databases at `new.test`.
fn at_new(id: ServerId, key: &MapKey) -> SignedDatabases {
    databases_at(id, 2, key, |_| "https://new.test".to_string())
}

/// The change as the store of server `id` makes it. The store reads the list by the keys in `row`, whoever vouches for them, as a store
/// does that somebody took over.
fn change_by(id: ServerId, list: &SignedDatabases, row: KeyRow, first: First) -> Change {
    let issuer = row.claimed_issuer().expect("a root and a cluster");
    let trust = key_trust(Some(&issuer), &[], std::slice::from_ref(&row));
    let read = list.check_kept(&trust).expect("a list");
    Change::open(id, &read, vec![row], first, unseal_of(id)).expect("its own list")
}

fn change(id: ServerId, list: &SignedDatabases, key: &MapKey, first: First) -> Change {
    change_by(id, list, vouched(key, T0), first)
}

async fn answer(program: &Program<World>, change: Change) -> Changed {
    match program.answer(Question::Places(Box::new(change))).await {
        Answer::Places(changed) => changed,
        other => panic!("{other:?}"),
    }
}

/// Where the next question goes, and with which token.
async fn asks_now(world: &World, program: &Program<World>) -> Vec<(String, String)> {
    world.asked();
    program.answer(rows()).await;
    world.asked()
}

fn rows() -> Question {
    use azlin_proto::hrana::{Call, Stmt};
    let nodes = Stmt::new("select * from nodes where id = ?", azlin_proto::args![1i64]);
    let texts = super::super::statement::Texts::new();
    Question::Rows {
        call: Call::Each,
        steps: vec![super::super::statement::Step::of(&texts, &nodes).expect("a statement")],
    }
}

fn tokens(number: u64) -> Vec<String> {
    let names = Database::ALL.iter().map(|db| db.name());
    names.map(|db| format!("token {number} of {db}")).collect()
}

fn with_new() -> World {
    let tokens = tokens(2);
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    World::default()
        .has("old.test", &["first"])
        .has("new.test", &tokens)
}

#[tokio::test]
async fn the_program_asks_the_new_database_from_the_moment_every_token_opens_it() {
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    let old = ("https://old.test/v2/pipeline", "first");
    let new = ("https://new.test/v2/pipeline", "token 2 of ctl");
    let asks = |(url, token): (&str, &str)| vec![(url.to_string(), token.to_string())];
    assert_eq!(asks_now(&world, &program).await, asks(old));

    let change = change(1, &at_new(1, &key), &key, First::Knock);
    assert_eq!(answer(&program, change).await, Changed::Now { number: 2 });
    let knocked = world.asked();
    assert!(knocked.len() > 1, "each database with its own token");
    assert_eq!(asks_now(&world, &program).await, asks(new));
}

/// The provider has not taken over the token of `fleet` yet.
#[tokio::test]
async fn one_token_that_does_not_open_keeps_everything_as_it_was() {
    let key = map_key(0);
    let mut some = tokens(2);
    some.retain(|token| token != "token 2 of fleet");
    let some: Vec<&str> = some.iter().map(String::as_str).collect();
    let world = World::default()
        .has("old.test", &["first"])
        .has("new.test", &some);
    let program = world.program();
    let changed = answer(&program, change(1, &at_new(1, &key), &key, First::Knock)).await;
    let Changed::Stayed(shut) = changed else {
        panic!("{changed:?}");
    };
    let names: Vec<_> = shut.iter().map(|s| s.database.as_str()).collect();
    assert_eq!(names, ["fleet"]);
    assert!(shut[0].why.contains("https://new.test"));
    assert!(!shut[0].why.contains("token 2"), "{}", shut[0].why);
    let asked = asks_now(&world, &program).await;
    assert_eq!(asked[0].0, "https://old.test/v2/pipeline");
}

/// Somebody took over the store. He signs a list with a root key of his own, he shows the list of another server, and he changes the
/// address in the operator's list. The program goes on asking the database of the operator, and nobody else hears of a token.
#[tokio::test]
async fn a_store_that_was_taken_over_cannot_send_the_program_to_an_address_of_its_own() {
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    let his = map_key_of(&root_of(9), 0, 9);
    let his_list = databases_at(1, 9, &his, |_| "https://his.test".to_string());
    let refused = |changed| match changed {
        Changed::Refused(why) => why,
        other => panic!("{other:?}"),
    };
    let row = vouched_by(&root_of(9), &his, T0);
    let change_of_his = change_by(1, &his_list, row, First::NoQuestion);
    refused(answer(&program, change_of_his).await);

    let mut other_server = change(2, &at_new(2, &key), &key, First::NoQuestion);
    refused(answer(&program, other_server.clone()).await);
    other_server.opened.clear();
    refused(answer(&program, other_server).await);

    let mut changed = change(1, &at_new(1, &key), &key, First::NoQuestion);
    changed.list.body = changed.list.body.replace("new.test", "his.test");
    let why = refused(answer(&program, changed).await);
    assert_eq!(why, NotTaken::BadSignature { gen: 0 }.to_string());

    assert_eq!(world.asked(), []);
    let asked = asks_now(&world, &program).await;
    assert_eq!(asked[0].0, "https://old.test/v2/pipeline");
}

/// The server starts anew while the database is away: the list that was in use is in use again.
#[tokio::test]
async fn after_a_restart_no_answer_is_needed() {
    let key = map_key(0);
    let program = World::default().program();
    let again = change(1, &at_new(1, &key), &key, First::NoQuestion);
    assert_eq!(answer(&program, again).await, Changed::Now { number: 2 });
}

/// The operator gives `fleet` an address of its own. A release that sends every statement to one address says so, instead of looking for
/// the rows of `fleet` in `ctl`.
#[tokio::test]
async fn a_release_that_asks_one_address_does_not_take_a_list_with_two() {
    let key = map_key(0);
    let program = World::default().program();
    let list = databases(1, 2, "example.net", &key);
    let changed = answer(&program, change(1, &list, &key, First::NoQuestion)).await;
    let Changed::Stayed(shut) = changed else {
        panic!("{changed:?}");
    };
    assert!(shut.iter().any(|s| s.database == "fleet"));
    assert!(shut.iter().all(|s| s.database != "ctl"));
}
