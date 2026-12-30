//! The program that asks the control database for the store.
//!
//! It has the address of the database, the token, and one way out. It has no key of the server, no file
//! and no port that a stranger can reach. What it answers the store is what the database said.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::hrana::{jwt_exp, Call, Client, HttpPost, Stmt};
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Semaphore;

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
    /// Send these statements.
    Rows { call: Call, steps: Vec<Step> },
    /// Take another token.
    Token(Offer),
    /// When does the token in use end?
    TokenEnds,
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
    Token(Taken),
    TokenEnds(Option<i64>),
}

/// An [`Answer`] without the rows, which follow it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Head {
    Said { status: u16 },
    NoAnswer(String),
    Refused(String),
    Token(Taken),
    TokenEnds(Option<i64>),
}

/// Whoever answers the questions of the store.
pub trait Answers: Send + Sync + 'static {
    fn answer(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>>;
}

/// The program, with the transport `H` to the database.
pub struct Program<H> {
    client: Client<H>,
    node_id: u64,
    texts: Texts,
    tests: Tests,
}

impl<H: HttpPost + Clone> Program<H> {
    /// `client` has the address of the database and the token this server starts with.
    #[must_use]
    pub fn new(client: Client<H>, node_id: u64, tests: Tests) -> Program<H> {
        Program {
            client,
            node_id,
            texts: Texts::new(),
            tests,
        }
    }

    async fn rows(&self, call: Call, steps: &[Step]) -> Answer {
        let stmts: Result<Vec<Stmt>, Refused> = steps
            .iter()
            .map(|step| step.stmt(&self.texts, self.node_id, self.tests))
            .collect();
        let stmts = match stmts {
            Ok(stmts) => stmts,
            Err(why) => return Answer::Refused(why.to_string()),
        };
        match self.client.send(call, &stmts).await {
            Ok((status, body)) => Answer::Said { status, body },
            Err(why) => Answer::NoAnswer(why),
        }
    }

    /// Whether the database answers to `token`.
    async fn answers_to(&self, token: &str) -> Result<(), String> {
        let with_it = Client::new(
            self.client.http().clone(),
            self.client.base_url(),
            Some(token.to_string()),
        );
        with_it
            .query("select 1", Vec::new())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn token(&self, offer: Offer) -> Taken {
        let current = self.client.token().unwrap_or_default();
        let token = offer.token.expose();
        let ends = jwt_exp(token);
        match offer.from {
            TokenFrom::Renewed => {
                if *token == current || !takes(&current, ends) {
                    return Taken::Kept("the token in use lasts as long or longer".to_string());
                }
                if let Err(why) = self.answers_to(token).await {
                    return Taken::NoAnswer(why);
                }
            }
            TokenFrom::Given => {
                if let Err(why) = self.answers_to(token).await {
                    return Taken::NoAnswer(why);
                }
                let current_answers = || async { self.answers_to(&current).await.is_ok() };
                if let Some(why) = keeps_current(&current, token, ends, current_answers).await {
                    return Taken::Kept(why);
                }
            }
        }
        match offer.then {
            Then::Say => {}
            Then::Use => self.client.set_token(Some(token.clone())),
        }
        Taken::Right { ends }
    }
}

impl<H: HttpPost + Clone> Answers for Program<H> {
    fn answer(&self, question: Question) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
        Box::pin(async move {
            match question {
                Question::Rows { call, steps } => self.rows(call, &steps).await,
                Question::Token(offer) => Answer::Token(self.token(offer).await),
                Question::TokenEnds => {
                    Answer::TokenEnds(self.client.token().as_deref().and_then(jwt_exp))
                }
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
        Answer::Token(taken) => (Head::Token(taken), None),
        Answer::TokenEnds(ends) => (Head::TokenEnds(ends), None),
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
        Head::Token(taken) => Answer::Token(taken),
        Head::TokenEnds(ends) => Answer::TokenEnds(ends),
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
pub async fn run<F>(answers: Arc<dyn Answers>, mut next: impl FnMut() -> F) -> io::Result<()>
where
    F: Future<Output = io::Result<Option<Box<dyn talk::Stream>>>>,
{
    let places = Arc::new(Semaphore::new(AT_ONCE));
    loop {
        // a question waits in its connection until one before it is answered
        let place = Arc::clone(&places)
            .acquire_owned()
            .await
            .map_err(io::Error::other)?;
        let Some(mut stream) = next().await? else {
            return Ok(());
        };
        let answers = Arc::clone(&answers);
        tokio::spawn(async move {
            if let Err(why) = serve(answers.as_ref(), stream.as_mut()).await {
                log::warn!(target: "azlin::rows", "a question of the store was not answered: {why}");
            }
            drop(place);
        });
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod tests;
