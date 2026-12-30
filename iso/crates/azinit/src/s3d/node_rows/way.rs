//! The store's way to the control database: it asks the program that has the token.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::hrana::{Call, Stmt};
use azlin_proto::Secret;

use super::places::{Change, Changed};
use super::program::{hear, Answer, Answers, Offer, Question, Taken, Then, TokenFrom};
use super::statement::{Refused, Step, Texts};
use super::talk::{self, Opens};
use crate::util::http::HRANA_BODY_MAX;

/// How long the store waits for an answer. The program itself gives the database 20 seconds, so this
/// ends only for a program that hangs.
const ANSWER_WITHIN: Duration = Duration::from_secs(45);

/// Whoever answers.
#[derive(Clone)]
enum Whom {
    /// This process. A server of the local test cluster has no init that could start another one.
    Here(Arc<dyn Answers>),
    /// The program that init started beside the store.
    There(Arc<dyn Opens>),
}

/// The way to the control database.
#[derive(Clone)]
pub struct Way {
    whom: Whom,
    texts: Arc<Texts>,
}

impl Way {
    /// Questions are answered in this process.
    #[must_use]
    pub fn here(answers: Arc<dyn Answers>) -> Way {
        Way {
            whom: Whom::Here(answers),
            texts: Arc::new(Texts::new()),
        }
    }

    /// Questions go to another program, each over a connection that `opens` makes.
    #[must_use]
    pub fn there(opens: Arc<dyn Opens>) -> Way {
        Way {
            whom: Whom::There(opens),
            texts: Arc::new(Texts::new()),
        }
    }

    async fn ask(&self, question: Question) -> Result<Answer, String> {
        match &self.whom {
            Whom::Here(answers) => Ok(answers.answer(question).await),
            Whom::There(opens) => {
                let asked = async {
                    let mut stream = opens.open()?;
                    talk::put(&mut stream, &question).await?;
                    hear(&mut stream, HRANA_BODY_MAX).await
                };
                let told = tokio::time::timeout(ANSWER_WITHIN, asked)
                    .await
                    .unwrap_or_else(|_| Err(io::Error::from(io::ErrorKind::TimedOut)));
                told.map_err(|e| format!("the program that asks the control database did not answer, so it is not known what it did: {e}"))
            }
        }
    }

    /// Sends the statements of one call. The answer is what the database said, with its status.
    ///
    /// # Errors
    /// A statement is not on the list, or no answer came.
    pub async fn statements(&self, call: Call, stmts: &[Stmt]) -> Result<(u16, Vec<u8>), String> {
        let steps: Result<Vec<Step>, Refused> = stmts
            .iter()
            .map(|stmt| Step::of(&self.texts, stmt))
            .collect();
        let steps = steps.map_err(|why| why.to_string())?;
        match self.ask(Question::Rows { call, steps }).await? {
            Answer::Said { status, body } => Ok((status, body)),
            Answer::NoAnswer(why) | Answer::Refused(why) => Err(why),
            answer @ (Answer::Token(_) | Answer::TokenEnds(_) | Answer::Places(_)) => {
                Err(another(&answer))
            }
        }
    }

    /// Hands the program another token.
    ///
    /// # Errors
    /// The program did not answer.
    pub async fn offer(&self, token: &str, from: TokenFrom, then: Then) -> Result<Taken, String> {
        let offer = Offer {
            token: Secret::from(token),
            from,
            then,
        };
        match self.ask(Question::Token(offer)).await? {
            Answer::Token(taken) => Ok(taken),
            Answer::NoAnswer(why) | Answer::Refused(why) => Err(why),
            answer @ (Answer::Said { .. } | Answer::TokenEnds(_) | Answer::Places(_)) => {
                Err(another(&answer))
            }
        }
    }

    /// When the token in use ends, in seconds since 1970. None: it has no end.
    ///
    /// # Errors
    /// The program did not answer.
    pub async fn token_ends(&self) -> Result<Option<i64>, String> {
        match self.ask(Question::TokenEnds).await? {
            Answer::TokenEnds(ends) => Ok(ends),
            Answer::NoAnswer(why) | Answer::Refused(why) => Err(why),
            answer @ (Answer::Said { .. } | Answer::Token(_) | Answer::Places(_)) => {
                Err(another(&answer))
            }
        }
    }

    /// Has the program ask the databases of another list from now on.
    ///
    /// # Errors
    /// The program did not answer.
    pub async fn change(&self, change: Change) -> Result<Changed, String> {
        match self.ask(Question::Places(Box::new(change))).await? {
            Answer::Places(changed) => Ok(changed),
            Answer::NoAnswer(why) | Answer::Refused(why) => Err(why),
            answer @ (Answer::Said { .. } | Answer::Token(_) | Answer::TokenEnds(_)) => {
                Err(another(&answer))
            }
        }
    }
}

/// The program answered another question.
fn another(answer: &Answer) -> String {
    let what = match answer {
        Answer::Said { .. } => "rows",
        Answer::Token(_) => "what became of a token",
        Answer::TokenEnds(_) => "the end of a token",
        Answer::Places(_) => "what became of a list of databases",
        Answer::NoAnswer(_) | Answer::Refused(_) => "an error",
    };
    format!("the program that asks the control database answered {what} to another question")
}

#[cfg(test)]
#[path = "way_test.rs"]
mod tests;
