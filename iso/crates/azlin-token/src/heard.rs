//! What the payment companies sent, before anybody looked at it.
//!
//! Whoever knows the address of a webhook can send there. So the function that takes a delivery only writes it down, in a
//! database that has nothing else in it: it knows no secret of a payment company, no key and no order. Another function
//! reads it later, checks the signature, and asks the company itself what happened ([`crate::settle`]).
//!
//! ```text
//!  a payment company ──► pay.heard.stripe ──► [deliveries] ──► pay.settle ──► the books
//!                        only this database                    signature, then a question to the company
//! ```
//!
//! The database is full after [`MOST`] deliveries or [`MOST_BYTES`]. A company sends again for days when it hears a 503, and
//! an order whose delivery never came is asked for once an hour. So somebody who fills it delays a payment and loses none.

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Stmt};
use azlin_proto::units::{ByteSize, Days, UnixSecs, WorkerClock};
use azlin_proto::{b64, b64_decode, sha256};

/// How many deliveries wait at most.
pub const MOST: i64 = 4096;

/// How many bytes they have at most together.
pub const MOST_BYTES: ByteSize = ByteSize::new(64 * 1024 * 1024);

/// How long one waits at most. Every company has stopped sending it by then.
pub const KEPT: Days = Days::new(7);

const TABLE: &str = "create table if not exists deliveries (\
    id text primary key, provider text not null, at integer not null, tries integer not null, \
    bytes integer not null, headers text not null, body text not null)";

/// The database of the deliveries. It makes its table itself, because no other program looks into it.
pub struct Inbox<H: HttpPost> {
    db: Client<H>,
}

/// One delivery.
#[derive(Clone, PartialEq, Eq)]
pub struct Delivery {
    /// The hash over all of it.
    pub id: String,
    /// `stripe`, from the name of the function that took it.
    pub provider: String,
    /// The second it came.
    pub at: UnixSecs<WorkerClock>,
    /// The headers that its signature is in.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// It has the name and the address of somebody who paid.
impl std::fmt::Debug for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delivery")
            .field("provider", &self.provider)
            .field("at", &self.at)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl Delivery {
    #[must_use]
    pub fn new(
        provider: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        at: UnixSecs<WorkerClock>,
    ) -> Delivery {
        // With the headers: somebody who sends the body of a real one with a signature of his own must not take its place.
        let mut all = provider.as_bytes().to_vec();
        for part in headers.iter().flat_map(|(name, value)| [name, value]) {
            all.push(0);
            all.extend_from_slice(part.as_bytes());
        }
        all.push(0);
        all.extend_from_slice(&body);
        Delivery {
            id: hex::encode(sha256(&all)),
            provider: provider.to_string(),
            at,
            headers,
            body,
        }
    }

    /// How much of [`MOST_BYTES`] it takes.
    fn bytes(&self) -> i64 {
        let headers: usize = self
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum();
        i64::try_from(self.body.len() + headers).unwrap_or(i64::MAX)
    }
}

/// What came of a delivery that somebody brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// It waits here now, or it did already.
    Waits,
    /// There is no room.
    Full,
}

/// What a look at the oldest ones gave.
#[derive(Debug)]
pub struct Oldest {
    pub deliveries: Vec<Delivery>,
    /// These rows cannot be read. Nobody but this program writes here.
    pub unreadable: Vec<String>,
}

impl<H: HttpPost> Inbox<H> {
    #[must_use]
    pub fn new(db: Client<H>) -> Inbox<H> {
        Inbox { db }
    }

    /// Writes `delivery` down.
    ///
    /// # Errors
    ///
    /// The database did not answer. The company sends it again.
    pub async fn take(&self, delivery: &Delivery) -> Result<Taken, HranaError> {
        let headers = serde_json::to_string(&delivery.headers).unwrap_or_default();
        let answers = self
            .db
            .execute_many(&[
                Stmt::new(TABLE, vec![]),
                Stmt::new(
                    "insert into deliveries(id, provider, at, tries, bytes, headers, body) select ?, ?, ?, 0, ?, ?, ? \
                     where (select count(*) from deliveries) < ? and (select coalesce(sum(bytes), 0) from deliveries) < ? \
                     on conflict(id) do nothing",
                    args![
                        delivery.id.as_str(),
                        delivery.provider.as_str(),
                        delivery.at.get(),
                        delivery.bytes(),
                        headers,
                        b64(&delivery.body),
                        MOST,
                        MOST_BYTES
                    ],
                ),
                Stmt::new(
                    "select count(*) as n from deliveries where id = ?",
                    args![delivery.id.as_str()],
                ),
            ])
            .await?;
        let waits = answers
            .last()
            .and_then(|rows| rows.first().map(|row| row.i64("n")));
        Ok(match waits {
            Some(1) => Taken::Waits,
            Some(_) | None => Taken::Full,
        })
    }

    /// The oldest ones, at most `most`. One that had to wait already comes behind those that nobody tried.
    ///
    /// # Errors
    ///
    /// The database did not answer.
    pub async fn oldest(&self, most: u32) -> Result<Oldest, HranaError> {
        let answers = self
            .db
            .execute_many(&[
                Stmt::new(TABLE, vec![]),
                Stmt::new(
                    "select id, provider, at, headers, body from deliveries order by tries, at, id limit ?",
                    args![i64::from(most)],
                ),
            ])
            .await?;
        let mut found = Oldest {
            deliveries: Vec::new(),
            unreadable: Vec::new(),
        };
        for row in answers.last().into_iter().flat_map(|rows| rows.iter()) {
            let headers = serde_json::from_str(&row.str("headers"));
            match (headers, b64_decode(&row.str("body"))) {
                (Ok(headers), Some(body)) => found.deliveries.push(Delivery {
                    id: row.str("id"),
                    provider: row.str("provider"),
                    at: UnixSecs::new(row.i64("at")),
                    headers,
                    body,
                }),
                (Err(_), _) | (_, None) => found.unreadable.push(row.str("id")),
            }
        }
        Ok(found)
    }

    /// Forgets the ones in `done`, and puts the ones in `wait` behind the others.
    ///
    /// # Errors
    ///
    /// The database did not answer. They are read again, and what is in the books is not booked twice.
    pub async fn note(&self, done: &[String], wait: &[String]) -> Result<(), HranaError> {
        let forget = done
            .iter()
            .map(|id| Stmt::new("delete from deliveries where id = ?", args![id.as_str()]));
        let later = wait.iter().map(|id| {
            Stmt::new(
                "update deliveries set tries = tries + 1 where id = ?",
                args![id.as_str()],
            )
        });
        let all: Vec<Stmt> = forget.chain(later).collect();
        self.db.execute_many(&all).await.map(|_| ())
    }
}

#[cfg(test)]
#[path = "heard_test.rs"]
mod tests;
