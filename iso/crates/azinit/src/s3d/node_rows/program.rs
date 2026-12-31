//! The program that asks the control database for the store.
//!
//! It has the address of the database, the token, and one way out. It has no key of the server, no file
//! and no port that a stranger can reach. What it answers the store is what the database said.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use azlin_proto::dbs::databases_of;
use azlin_proto::hrana::{jwt_exp, Call, Client, HttpPost, Stmt};
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};

use super::places::{Change, Changed, Listed, Places};
use super::statement::{Refused, Step, Tests, Texts};
use super::talk;
use crate::s3d::node_token::{keeps_current, takes};

/// The most bytes of a question. The largest is the daily fold of a thousand events.
pub const QUESTION_MAX: usize = 16 << 20;
/// The most bytes of an answer without its rows.
pub const HEAD_MAX: usize = 64 << 10;
/// How long a question may take until it is there.
const QUESTION_WITHIN: Duration = Duration::from_secs(10);
/// The most questions that are answered at the same time. The rows of an answer lie in memory.
const AT_ONCE: usize = 16;

/// What the store asks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Question {
    /// Send these statements. `uses`: the databases that this program has been told to ask.
    Rows {
        call: Call,
        steps: Vec<Step>,
        uses: Uses,
    },
    /// Take another token.
    Token(Offer),
    /// When does the token in use end?
    TokenEnds,
    /// Ask the databases of this list from now on.
    Places(Box<Change>),
}

/// Which databases are asked. A later list counts more than an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Uses {
    /// The one address in node.toml.
    NodeToml,
    /// Those of the signed list with this number.
    List(u64),
}

/// Another token for the database.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub token: Secret<String>,
    pub from: TokenFrom,
    pub then: Then,
}

/// Where the token comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenFrom {
    /// The token server made it before the old one ends.
    Renewed,
    /// The operator handed it to this server.
    Given,
}

/// What is done with a token that is right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    /// Only say so. The store writes it into node.toml first.
    Say,
    /// Every question from now on is asked with it.
    Use,
}

/// What became of a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Taken {
    /// It is right, and in use when the store asked for that. `ends`: seconds since 1970.
    Right { ends: Option<i64> },
    /// The one in use is as good or better, for this reason.
    Kept(String),
    /// The database does not answer it.
    NoAnswer(String),
}

/// What the program says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The answer of the database, as it came.
    Said {
        status: u16,
        body: Vec<u8>,
    },
    /// The database did not answer. Whether it got the statements is not known.
    NoAnswer(String),
    /// Nothing was sent.
    Refused(String),
    /// Nothing was sent: this program asks the databases of an older list than the store thinks. init has started it anew, and it only
    /// knows the address in node.toml, where the rows of last year may lie.
    OlderList(Uses),
    Token(Taken),
    TokenEnds(Option<i64>),
    Places(Changed),
}

/// An [`Answer`] without the rows, which follow it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Head {
    Said { status: u16 },
    NoAnswer(String),
    Refused(String),
    OlderList(Uses),
    Token(Taken),
    TokenEnds(Option<i64>),
    Places(Changed),
}

/// Whoever answers the questions of the store.
pub trait Answers: Send + Sync + 'static {
    fn answer(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>>;
}

/// Whom the program asks.
enum Asks<H> {
    /// One address, with the token of node.toml, which the token server renews.
    One(Client<H>),
    /// The databases of the newest list that the operator signed, each with a token of its own.
    Listed {
        number: u64,
        databases: Arc<Listed<H>>,
    },
}

impl<H> Asks<H> {
    const fn uses(&self) -> Uses {
        match self {
            Asks::One(_) => Uses::NodeToml,
            Asks::Listed { number, .. } => Uses::List(*number),
        }
    }
}

impl<H> Clone for Asks<H> {
    fn clone(&self) -> Self {
        match self {
            Asks::One(client) => Asks::One(client.clone()),
            Asks::Listed { number, databases } => Asks::Listed {
                number: *number,
                databases: Arc::clone(databases),
            },
        }
    }
}

/// The program, with the transport `H` to the database.
pub struct Program<H> {
    /// The databases that are asked now. A question on its way keeps the ones it began with.
    asks: RwLock<Asks<H>>,
    /// How it finds another one. None: this server knows no root key, so no list counts for it.
    places: Option<Places<H>>,
    node_id: u64,
    texts: Texts,
    tests: Tests,
}

impl<H: HttpPost + Clone> Program<H> {
    /// `client` has the address of the database and the token this server starts with.
    #[must_use]
    pub fn new(client: Client<H>, node_id: u64, tests: Tests) -> Program<H> {
        Program {
            asks: RwLock::new(Asks::One(client)),
            places: None,
            node_id,
            texts: Texts::new(),
            tests,
        }
    }

    /// The same program, which can change over to the databases that the operator names.
    #[must_use]
    pub fn that_moves(mut self, places: Places<H>) -> Program<H> {
        self.places = Some(places);
        self
    }

    fn asks(&self) -> Asks<H> {
        self.asks.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    async fn change(&self, change: &Change) -> Changed {
        let Some(places) = &self.places else {
            return Changed::Refused("node.toml names no root key of the cluster".to_string());
        };
        match places.find(self.node_id, change).await {
            Ok(found) => {
                let listed = Asks::Listed {
                    number: found.number,
                    databases: Arc::new(found.databases),
                };
                let mut asks = self.asks.write().unwrap_or_else(|p| p.into_inner());
                // The operator signed the older list too, and its databases can have the rows of last year. So a store that somebody took over
                // cannot send this program back to them.
                if listed.uses() < asks.uses() {
                    return Changed::Refused(format!(
                        "this is list {}, and a later one is in use",
                        found.number
                    ));
                }
                *asks = listed;
                Changed::Now {
                    number: found.number,
                }
            }
            Err(not) => not,
        }
    }

    async fn rows(&self, call: Call, steps: &[Step], uses: Uses) -> Answer {
        let asks = self.asks();
        // A store that has just started asks with the address of node.toml, and this program may know a list already. That one is right.
        if asks.uses() < uses {
            return Answer::OlderList(asks.uses());
        }
        let stmts: Result<Vec<Stmt>, Refused> = steps
            .iter()
            .map(|step| step.stmt(&self.texts, self.node_id, self.tests))
            .collect();
        let stmts = match stmts {
            Ok(stmts) => stmts,
            Err(why) => return Answer::Refused(why.to_string()),
        };
        let client = match asks {
            Asks::One(client) => client,
            Asks::Listed { databases, .. } => {
                let about = stmts.iter().flat_map(|stmt| databases_of(&stmt.sql));
                match databases.client(&about.collect()) {
                    Ok(client) => client,
                    Err(why) => return Answer::Refused(why),
                }
            }
        };
        match client.send(call, &stmts).await {
            Ok((status, body)) => Answer::Said { status, body },
            Err(why) => Answer::NoAnswer(why),
        }
    }

    /// Whether the database of `now` answers to `token`.
    async fn answers_to(&self, now: &Client<H>, token: &str) -> Result<(), String> {
        let with_it = Client::new(now.http().clone(), now.base_url(), Some(token.to_string()));
        with_it
            .query("select 1", Vec::new())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn token(&self, offer: Offer) -> Taken {
        let client = match self.asks() {
            Asks::One(client) => client,
            Asks::Listed { .. } => {
                return Taken::Kept(
                    "the tokens come with the list that the operator signs".to_string(),
                )
            }
        };
        let current = client.token().unwrap_or_default();
        let token = offer.token.expose();
        let ends = jwt_exp(token);
        match offer.from {
            TokenFrom::Renewed => {
                if *token == current || !takes(&current, ends) {
                    return Taken::Kept("the token in use lasts as long or longer".to_string());
                }
                if let Err(why) = self.answers_to(&client, token).await {
                    return Taken::NoAnswer(why);
                }
            }
            TokenFrom::Given => {
                if let Err(why) = self.answers_to(&client, token).await {
                    return Taken::NoAnswer(why);
                }
                let current_answers = || async { self.answers_to(&client, &current).await.is_ok() };
                if let Some(why) = keeps_current(&current, token, ends, current_answers).await {
                    return Taken::Kept(why);
                }
            }
        }
        match offer.then {
            Then::Say => {}
            Then::Use => client.set_token(Some(token.clone())),
        }
        Taken::Right { ends }
    }
}

impl<H: HttpPost + Clone> Answers for Program<H> {
    fn answer(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
        Box::pin(async move {
            match question {
                Question::Rows { call, steps, uses } => self.rows(call, &steps, uses).await,
                Question::Token(offer) => Answer::Token(self.token(offer).await),
                Question::TokenEnds => {
                    let ends = match self.asks() {
                        Asks::One(client) => client.token().as_deref().and_then(jwt_exp),
                        Asks::Listed { databases, .. } => databases.end(),
                    };
                    Answer::TokenEnds(ends)
                }
                Question::Places(change) => Answer::Places(self.change(&change).await),
            }
        })
    }
}

/// Sends `answer` to the store.
///
/// # Errors
/// The store is gone.
async fn say(to: &mut (impl AsyncWrite + Unpin), answer: Answer) -> io::Result<()> {
    let (head, body) = match answer {
        Answer::Said { status, body } => (Head::Said { status }, Some(body)),
        Answer::NoAnswer(why) => (Head::NoAnswer(why), None),
        Answer::Refused(why) => (Head::Refused(why), None),
        Answer::OlderList(uses) => (Head::OlderList(uses), None),
        Answer::Token(taken) => (Head::Token(taken), None),
        Answer::TokenEnds(ends) => (Head::TokenEnds(ends), None),
        Answer::Places(changed) => (Head::Places(changed), None),
    };
    talk::put(to, &head).await?;
    if let Some(body) = body {
        talk::put_bytes(to, &body).await?;
        talk::put_end(to).await?;
    }
    Ok(())
}

/// The store's half: the answer, with at most `most` bytes of rows.
///
/// # Errors
/// The program is gone, or it says something else than an answer.
pub(super) async fn hear(from: &mut (impl AsyncRead + Unpin), most: usize) -> io::Result<Answer> {
    Ok(match talk::take(from, HEAD_MAX).await? {
        Head::Said { status } => Answer::Said {
            status,
            body: talk::take_bytes(from, most).await?,
        },
        Head::NoAnswer(why) => Answer::NoAnswer(why),
        Head::Refused(why) => Answer::Refused(why),
        Head::OlderList(uses) => Answer::OlderList(uses),
        Head::Token(taken) => Answer::Token(taken),
        Head::TokenEnds(ends) => Answer::TokenEnds(ends),
        Head::Places(changed) => Answer::Places(changed),
    })
}

/// Reads the one question of a connection and answers it. A question that is cut off or does not read
/// is not answered: the connection ends.
///
/// # Errors
/// The store is gone, or its question does not read.
pub async fn serve(answers: &dyn Answers, stream: &mut dyn talk::Stream) -> io::Result<()> {
    let mut stream = stream;
    let question = tokio::time::timeout(QUESTION_WITHIN, talk::take(&mut stream, QUESTION_MAX))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the question did not end"))??;
    let answer = answers.answer(question).await;
    say(&mut stream, answer).await
}

/// Answers every question whose connection `next` brings, until there is none any more.
///
/// # Errors
/// What `next` says.
pub async fn run<N>(answers: Arc<dyn Answers>, next: impl FnMut() -> N) -> io::Result<()>
where
    N: Future<Output = io::Result<Option<Box<dyn talk::Stream>>>>,
{
    talk::each(AT_ONCE, next, |mut connection| {
        let answers = Arc::clone(&answers);
        async move {
            if let Err(why) = serve(answers.as_ref(), connection.as_mut()).await {
                log::warn!(target: "azlin::rows", "a question of the store was not answered: {why}");
            }
        }
    })
    .await
}

#[cfg(test)]
#[path = "program_test.rs"]
mod tests;
