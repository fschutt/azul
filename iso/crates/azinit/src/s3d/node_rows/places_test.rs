use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use azlin_proto::args;
use azlin_proto::hrana::{Call, Stmt, Value};
use azlin_proto::placement::endpoints::{NotTaken, OpenAuth};
use azlin_proto::placement::fixture::{
    databases_at, issuer, map_key, map_key_of, root_of, unseal_of, vouched, vouched_by,
};
use azlin_proto::placement::sign::MapKey;

use super::super::program::{Answer, Answers, Program, Question, Uses};
use super::super::statement::{Statement, Step, Tests, Texts};
use super::super::way::Way;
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

/// Where these statements go, and with which token.
async fn asks(world: &World, program: &Program<World>, steps: Vec<Step>) -> Vec<(String, String)> {
    world.asked();
    let question = Question::Rows {
        call: Call::Each,
        steps,
        uses: Uses::NodeToml,
    };
    program.answer(question).await;
    world.asked()
}

fn at(host: &str, token: &str) -> (String, String) {
    let url = format!("https://{host}/v2/pipeline");
    (url, token.to_string())
}

/// The statement `name` of the list, with `args`.
fn step(name: Statement, args: Vec<Value>) -> Step {
    let texts = Texts::new();
    let sql = texts.sql(name, &[]).expect("a statement without a list");
    Step::of(&texts, &Stmt::new(sql, args)).expect("a statement of the list")
}

fn nodes() -> Step {
    step(Statement::OwnRow, args![1i64])
}

/// Server 1 reports a disk.
fn disk_health() -> Step {
    let args = args![1i64, "sda", 5i64, 1i64, 0i64, 0i64, 30i64, 9i64, 0i64];
    step(Statement::DiskHealth, args)
}

fn clock() -> Step {
    step(Statement::DatabaseClock, Vec::new())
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
    let before = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(before, [at("old.test", "first")]);

    let change = change(1, &at_new(1, &key), &key, First::Knock);
    assert_eq!(answer(&program, change).await, Changed::Now { number: 2 });
    let knocked = world.asked();
    assert!(knocked.len() > 1, "each database with its own token");
    let after = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(after, [at("new.test", "token 2 of ctl")]);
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
    let asked = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(asked, [at("old.test", "first")]);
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
    let asked = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(asked, [at("old.test", "first")]);
}

/// The operator moved the database away from a provider that he does not trust any more, and somebody who took over the store hands the program
/// the list of last week. RED when the program asks the old provider again.
#[tokio::test]
async fn a_program_does_not_go_back_to_an_earlier_list() {
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    let third = databases_at(1, 3, &key, |_| "https://third.test".to_string());
    let third = || change(1, &third, &key, First::NoQuestion);
    assert_eq!(answer(&program, third()).await, Changed::Now { number: 3 });
    for first in [First::Knock, First::NoQuestion] {
        let earlier = change(1, &at_new(1, &key), &key, first);
        let changed = answer(&program, earlier).await;
        assert!(
            matches!(&changed, Changed::Refused(why) if why.contains("a later one is in use")),
            "{changed:?}"
        );
        let asked = asks(&world, &program, vec![nodes()]).await;
        assert_eq!(asked, [at("third.test", "token 3 of ctl")]);
    }
    // the same list again is none that is earlier
    assert_eq!(answer(&program, third()).await, Changed::Now { number: 3 });
}

/// The server starts anew while the database is away: the list that was in use is in use again.
#[tokio::test]
async fn after_a_restart_no_answer_is_needed() {
    let key = map_key(0);
    let program = World::default().program();
    let again = change(1, &at_new(1, &key), &key, First::NoQuestion);
    assert_eq!(answer(&program, again).await, Changed::Now { number: 2 });
}

/// init has started the program anew while the store went on. It knows only the address of node.toml again, where the rows of last year may
/// lie. So nothing goes there, and the store hears that it has to hand the list over once more.
#[tokio::test]
async fn a_program_that_started_anew_asks_nobody_until_it_has_the_list_again() {
    let (world, key) = (with_new(), map_key(0));
    let program = Arc::new(Anew(Mutex::new(Arc::new(world.program()))));
    let way = Way::here(program.clone());
    let list = || change(1, &at_new(1, &key), &key, First::NoQuestion);
    let texts = Texts::new();
    let sql = texts.sql(Statement::OwnRow, &[]).expect("a statement");
    let question = [Stmt::new(sql, args![1i64])];
    assert_eq!(way.change(list()).await, Ok(Changed::Now { number: 2 }));
    way.statements(Call::Each, &question).await.expect("rows");
    assert_eq!(world.asked(), [at("new.test", "token 2 of ctl")]);

    *program.0.lock().unwrap() = Arc::new(world.program());
    let why = way.statements(Call::Each, &question).await.unwrap_err();
    assert!(why.contains("nothing was sent"), "{why}");
    assert_eq!(world.asked(), []);
    way.lost_its_list().await;
    assert_eq!(way.change(list()).await, Ok(Changed::Now { number: 2 }));
    way.statements(Call::Each, &question).await.expect("rows");
    assert_eq!(world.asked(), [at("new.test", "token 2 of ctl")]);
}

/// A program that init can start anew.
struct Anew(Mutex<Arc<Program<World>>>);

impl Answers for Anew {
    fn answer(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
        let program = Arc::clone(&self.0.lock().unwrap());
        Box::pin(async move { program.answer(question).await })
    }
}

/// The store starts anew while the program goes on. The program knows the list already, and its first questions are answered.
#[tokio::test]
async fn a_store_that_started_anew_is_answered_from_the_list_that_the_program_has() {
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    answer(&program, change(1, &at_new(1, &key), &key, First::Knock)).await;
    let asked = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(asked, [at("new.test", "token 2 of ctl")]);
}

/// The operator has given `tele` an address of its own. What the server reads in `ctl` and what it writes in `tele` go to two addresses, each
/// with the token of that database, and one call about both is refused instead of being sent to the wrong one.
#[tokio::test]
async fn each_statement_goes_to_the_database_that_has_its_table() {
    let (world, key) = (World::default(), map_key(0));
    let program = world.program();
    let list = databases_at(1, 2, &key, |db| match db.name() {
        "tele" => "https://tele.test".to_string(),
        _ => "https://ctl.test".to_string(),
    });
    let moved = change(1, &list, &key, First::NoQuestion);
    assert_eq!(answer(&program, moved).await, Changed::Now { number: 2 });

    let read = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(read, [at("ctl.test", "token 2 of ctl")]);
    let write = asks(&world, &program, vec![disk_health()]).await;
    assert_eq!(write, [at("tele.test", "token 2 of tele")]);
    let both = asks(&world, &program, vec![nodes(), disk_health()]).await;
    assert_eq!(both, []);
}

/// All databases still lie at one address. A server only reads `ctl`, and it reports to `tele` in the same call: the token that may write
/// goes with it.
#[tokio::test]
async fn at_one_address_a_call_that_writes_has_the_token_that_may_write() {
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    answer(&program, change(1, &at_new(1, &key), &key, First::Knock)).await;
    let both = asks(&world, &program, vec![nodes(), disk_health()]).await;
    assert_eq!(both, [at("new.test", "token 2 of tele")]);
    let none = asks(&world, &program, vec![clock()]).await;
    assert_eq!(none, [at("new.test", "token 2 of ctl")]);
}

/// The tokens of a list are renewed by the next list. The token server's one for a single database would take the place of eight.
#[tokio::test]
async fn a_renewed_token_does_not_take_the_place_of_a_list() {
    use super::super::program::{Offer, Taken, Then, TokenFrom};
    let (world, key) = (with_new(), map_key(0));
    let program = world.program();
    answer(&program, change(1, &at_new(1, &key), &key, First::Knock)).await;
    let offer = Offer {
        token: Secret::from("renewed"),
        from: TokenFrom::Renewed,
        then: Then::Use,
    };
    let Answer::Token(taken) = program.answer(Question::Token(offer)).await else {
        panic!("another answer");
    };
    assert!(matches!(taken, Taken::Kept(_)), "{taken:?}");
    let asked = asks(&world, &program, vec![nodes()]).await;
    assert_eq!(asked, [at("new.test", "token 2 of ctl")]);
}
