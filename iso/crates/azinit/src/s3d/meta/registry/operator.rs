//! The leader brings into the registry what the operator has signed about accounts and keys.
//!
//! AzCtl writes it into two tables of the control database: the words that a key has ended, and the orders about an account (lock, ban,
//! links off, archive). Every server goes by the registry. So the leader reads both tables once a minute and sends what is not done yet:
//!
//! ```text
//!  azctl account lock ─► table: order 5 about Anna ─► registry: order 4 was the last ─► an entry in the log ─► Anna's account is locked
//! ```
//!
//! Every look begins with the registry, and no list says what was sent. So a new leader goes on where the last one was, and a group that was
//! set back to a copy from Monday gets the orders of Tuesday once more, in the order in which they were signed.
//!
//! Many programs may write into the control database, and only the signature counts. The operator hears of a row that he did not sign. He also
//! hears of it when more than 20 orders in an hour take something away from accounts: somebody else may have his key.

use std::collections::BTreeMap;
use std::future::Future;

use azlin_keycert::{Role, SignerRevocation};
use azlin_oprows::{to_send, Does, Many, Watch};
use azlin_proto::args;
use azlin_proto::hrana::{ColumnError, HranaError};
use azlin_proto::placement::sign::{key_trust, MapTrust};
use azlin_proto::units::UnixSecs;
use azlin_regbase::{AccountId, LeaderTime, MetaGroupId, SignedBytes};
use azlin_registry::account::{
    AccountOutcome, KeyRevocationCmd, KeyRevocationOutcome, OperatorRowCmd,
};
use azlin_registry::apply::Refusal;
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::rows::KeyState;
use azlin_registry::{RegistryRead, StoreError};

use super::issue::Leads;
use super::signed::seconds;
use crate::s3d::{Node, NodeError};
use crate::util::http::ControlClient;

/// The most pages of a table in one look, 500 rows each.
pub(in crate::s3d) const PAGES_MOST: usize = 20;

/// The most notices that are remembered as said.
const SAID_MOST: usize = 1_000;

/// After so many seconds a notice is said again if it still holds. The alert goes away a day after the last one.
const AGAIN_AFTER: u64 = 12 * 60 * 60;

/// The two tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// The words that a payments key or a key of the metadata group has ended.
    KeyEnds,
    /// The orders about accounts.
    AccountOrders,
}

impl Table {
    /// Its name in the control database.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Table::KeyEnds => "key_ends",
            Table::AccountOrders => "account_orders",
        }
    }
}

/// A row of one of the tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its place in the table.
    pub at: i64,
    /// What the columns beside the text say it is about. Nobody has signed them: they only help to find the row.
    pub about: String,
    /// What the operator has signed.
    pub text: String,
}

/// What the operator has to hear.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Notice {
    /// Something is wrong with his orders, or with a row beside them.
    Orders(String),
    /// The control database does not have the table yet: it needs `azctl schema apply`.
    SchemaBehind(String),
}

impl Notice {
    /// Writes it down as an event of this server.
    pub fn write(&self) {
        match self {
            Notice::Orders(text) => {
                crate::event!(log::Level::Error, "operator_orders", "{text}");
            }
            Notice::SchemaBehind(text) => {
                crate::event!(log::Level::Error, "schema_behind", "{text}");
            }
        }
    }
}

/// Why a table was not read to its end. The next look reads it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    /// The control database does not have it.
    NoSuchTable(String),
    /// The database does not answer, or the group takes no entry now.
    Waits(String),
}

impl From<HranaError> for Stopped {
    fn from(why: HranaError) -> Stopped {
        if why.is_schema_gap() {
            Stopped::NoSuchTable(why.to_string())
        } else {
            Stopped::Waits(why.to_string())
        }
    }
}

impl From<ColumnError> for Stopped {
    fn from(why: ColumnError) -> Stopped {
        Stopped::Waits(why.to_string())
    }
}

impl From<NodeError> for Stopped {
    fn from(why: NodeError) -> Stopped {
        Stopped::Waits(why.to_string())
    }
}

/// Reads the two tables.
pub trait Tables: Sync {
    /// The first rows behind the place `after`. No row: that was all.
    fn page(
        &self,
        table: Table,
        after: i64,
    ) -> impl Future<Output = Result<Vec<Row>, Stopped>> + Send;
}

impl Tables for Node {
    async fn page(&self, table: Table, after: i64) -> Result<Vec<Row>, Stopped> {
        match self.control.client() {
            Some(client) => page_of(client, table, after).await,
            None => Ok(Vec::new()),
        }
    }
}

/// One byte more of a text than a signed one may have, so a longer one is refused as too long and not read whole.
async fn page_of(client: &ControlClient, table: Table, after: i64) -> Result<Vec<Row>, Stopped> {
    let sql = match table {
        Table::KeyEnds => "select rowid as at, substr(key, 1, 8) as about, substr(text, 1, 16385) as text from key_ends where rowid > ? order by rowid limit 500",
        Table::AccountOrders => "select rowid as at, substr(account, 1, 8) || ' ' || substr(number, 1, 20) as about, substr(text, 1, 16385) as text from account_orders where rowid > ? order by rowid limit 500",
    };
    let found = client.query(sql, args![after]).await?;
    let rows = found.iter().map(|row| -> Result<Row, Stopped> {
        Ok(Row {
            at: row.int("at")?,
            about: row.str("about"),
            // a row without a text is refused like any other text that says nothing
            text: row.str("text"),
        })
    });
    rows.collect()
}

/// The leader's side of it.
#[derive(Debug, Default)]
pub struct Operator {
    /// Counts the orders that take something away.
    watch: Watch,
    /// What the operator has heard already, and when.
    said: BTreeMap<Notice, LeaderTime>,
}

/// What one look has to say.
struct News {
    now: LeaderTime,
    notices: Vec<Notice>,
}

/// What came of one order.
enum Sent {
    /// The registry has heard it: carried out, or refused by a rule.
    Heard,
    /// Another leader was faster.
    Before,
    /// The group cannot apply it, so it is still to be done.
    Failed,
}

impl Operator {
    /// Brings in what is not done yet. The answer is what the operator has to hear and has not heard yet.
    pub async fn look(&mut self, leader: &impl Leads, tables: &impl Tables) -> Vec<Notice> {
        let now = match leader.now() {
            Ok(now) => now,
            // With a wrong clock an order of today looks like one of next year. The next look tries again, and by then another server may lead.
            Err(why) => {
                log::warn!(target: "azlin::registry", "the orders of the operator wait: {why}");
                return Vec::new();
            }
        };
        let mut news = News {
            now,
            notices: Vec::new(),
        };
        for table in [Table::KeyEnds, Table::AccountOrders] {
            let name = table.name();
            match self.read(leader, tables, table, &mut news).await {
                Ok(()) => {}
                Err(Stopped::Waits(why)) => {
                    log::warn!(target: "azlin::registry", "the table {name} was not read to its end: {why}");
                }
                Err(Stopped::NoSuchTable(why)) => {
                    let text = format!("the control database has no table {name}, so nothing in it reaches the registry: {why}");
                    self.say(&mut news, Notice::SchemaBehind(text));
                }
            }
        }
        news.notices
    }

    /// One table, page by page, and from its first row each time. AzCtl can put a new text into an old row: a key was stolen two days earlier than
    /// the operator thought. The row keeps its place then, so a look that goes on behind the last place would miss it.
    async fn read(
        &mut self,
        leader: &impl Leads,
        tables: &impl Tables,
        table: Table,
        news: &mut News,
    ) -> Result<(), Stopped> {
        let mut after = i64::MIN;
        for _ in 0..PAGES_MOST {
            let rows = tables.page(table, after).await?;
            let Some(last) = rows.last() else {
                return Ok(());
            };
            after = last.at;
            match table {
                Table::KeyEnds => self.end_keys(leader, rows, news).await?,
                Table::AccountOrders => self.carry_out(leader, rows, news).await?,
            }
        }
        if !tables.page(table, after).await?.is_empty() {
            let name = table.name();
            let text = format!("the table {name} has so many rows that the last ones are not read");
            self.say(news, Notice::Orders(text));
        }
        Ok(())
    }

    /// The keys that have ended.
    async fn end_keys(
        &mut self,
        leader: &impl Leads,
        rows: Vec<Row>,
        news: &mut News,
    ) -> Result<(), NodeError> {
        let now = news.now;
        let found = leader.look(move |view| open_ends(view, &rows, now)).await?;
        for (about, why) in found.left_out {
            self.does_not_count(news, Table::KeyEnds, &about, &why);
        }
        for word in found.send {
            let order = Command::KeyRevocation(KeyRevocationCmd {
                signed: signed(word.to_text())?,
            });
            let refused = match leader.log(&order).await {
                Ok(Answer::KeyRevocation(KeyRevocationOutcome::Done(_))) => continue,
                Ok(Answer::KeyRevocation(KeyRevocationOutcome::Refused(why))) => {
                    why.reason().to_string()
                }
                Ok(other) => format!("{other:?}"),
                Err(why) => not_now(why)?,
            };
            let text = format!(
                "the operator has ended the {} key {:?}, and the metadata group still goes by it: {refused}",
                word.role, word.key
            );
            self.say(news, Notice::Orders(text));
        }
        Ok(())
    }

    /// The orders about accounts, for each account the lowest number first.
    async fn carry_out(
        &mut self,
        leader: &impl Leads,
        rows: Vec<Row>,
        news: &mut News,
    ) -> Result<(), NodeError> {
        let now = seconds(news.now);
        let (about, texts): (Vec<String>, Vec<String>) =
            rows.into_iter().map(|row| (row.about, row.text)).unzip();
        let found = leader
            .look(move |view| {
                let texts = texts.iter().map(String::as_str);
                to_send(texts, &trust(view)?, now, |account| newest(view, account))
            })
            .await?;
        for left_out in found.left_out {
            let about = about.get(left_out.row).map_or("", String::as_str);
            let why = left_out.why.to_string();
            self.does_not_count(news, Table::AccountOrders, about, &why);
        }
        let mut stands_still = None;
        for order in found.send {
            let said = *order.claims();
            // Order 5 before order 4 would mean that 4 is never carried out.
            if stands_still == Some(said.account) {
                continue;
            }
            let order = Command::Operator(OperatorRowCmd {
                signed: signed(order.to_text())?,
            });
            let (sent, refused) = match leader.log(&order).await {
                Ok(Answer::Account(AccountOutcome::Done(_))) => (Sent::Heard, None),
                Ok(Answer::Account(AccountOutcome::Stale { .. })) => (Sent::Before, None),
                Ok(Answer::Account(AccountOutcome::Refused(why))) => {
                    (Sent::Heard, Some(why.reason().to_string()))
                }
                Ok(other) => (Sent::Failed, Some(format!("{other:?}"))),
                Err(why) => (Sent::Failed, Some(not_now(why)?)),
            };
            if let Some(why) = refused {
                let text = format!(
                    "order {} about the account {:?} ({}) was not carried out: {why}",
                    said.number, said.account, said.does
                );
                self.say(news, Notice::Orders(text));
            }
            match sent {
                Sent::Heard if takes_away(said.does) => {
                    let many = self.watch.saw(UnixSecs::new(now));
                    news.notices.extend(many.map(too_many));
                }
                Sent::Heard | Sent::Before => {}
                Sent::Failed => stands_still = Some(said.account),
            }
        }
        Ok(())
    }

    /// A row that is not sent. Its column can say anything, so its signs are escaped.
    fn does_not_count(&mut self, news: &mut News, table: Table, about: &str, why: &str) {
        let name = table.name();
        let text = format!("the row {about:?} of the table {name} does not count: {why}. If you did not write it, somebody else writes into your control database");
        self.say(news, Notice::Orders(text));
    }

    /// The same is said twice a day at most.
    fn say(&mut self, news: &mut News, notice: Notice) {
        let now = news.now.as_secs();
        let last = self.said.get(&notice);
        if last.is_some_and(|last| now.saturating_sub(last.as_secs()) < AGAIN_AFTER) {
            return;
        }
        if self.said.len() >= SAID_MOST {
            self.said.clear();
        }
        self.said.insert(notice.clone(), news.now);
        news.notices.push(notice);
    }
}

/// The words about keys, sorted out.
struct Ends {
    /// They go to the registry.
    send: Vec<SignerRevocation>,
    /// They do not: what the row is about, and why.
    left_out: Vec<(String, String)>,
}

/// The words that change something, with a signature that counts.
fn open_ends(view: &dyn RegistryRead, rows: &[Row], now: LeaderTime) -> Result<Ends, StoreError> {
    let trust = trust(view)?;
    let payments = view.anchors()?.payments;
    let of_the_group = view.key_epochs(MetaGroupId::FIRST)?;
    let mut ends = Ends {
        send: Vec::new(),
        left_out: Vec::new(),
    };
    for row in rows {
        let word = match SignerRevocation::parse(&row.text) {
            Ok(word) => word,
            Err(why) => {
                ends.left_out.push((row.about.clone(), why.to_string()));
                continue;
            }
        };
        let is_open = match word.role {
            Role::Payments => payments.iter().any(|window| {
                window.id() == word.key
                    && window
                        .revoked_from
                        .is_none_or(|from| seconds(from) > word.from.get())
            }),
            Role::Group => of_the_group
                .iter()
                .any(|key| key.public.id() == word.key && key.state != KeyState::Revoked),
        };
        // It is done, or nobody goes by this key any more. The map key that signed the word may have been replaced since, so its signature
        // is only asked for when the word still changes something.
        if !is_open {
            continue;
        }
        match word.check(&trust, seconds(now)) {
            Ok(()) => ends.send.push(word),
            Err(why) => ends.left_out.push((row.about.clone(), why.to_string())),
        }
    }
    Ok(ends)
}

/// The map keys of the registry, as far as the root key vouches for them.
fn trust(view: &dyn RegistryRead) -> Result<MapTrust, StoreError> {
    Ok(key_trust(view.issuer()?.as_ref(), &view.map_keys()?, &[]))
}

/// The number of the last order about this account. For an account that is not there every order is an old one: it has gone, or nobody has
/// opened it yet.
fn newest(view: &dyn RegistryRead, account: &AccountId) -> Result<u64, StoreError> {
    Ok(view
        .account(account)?
        .map_or(u64::MAX, |row| row.operator_seq))
}

const fn takes_away(does: Does) -> bool {
    match does {
        Does::Lock
        | Does::Ban { .. }
        | Does::Close
        | Does::LinksOff
        | Does::BlockLink { .. }
        | Does::Archive
        | Does::EraseAgain { .. } => true,
        Does::Unlock
        | Does::Unban
        | Does::Reopen
        | Does::LinksOn
        | Does::UnblockLink { .. }
        | Does::Unarchive => false,
    }
}

fn too_many(many: Many) -> Notice {
    Notice::Orders(format!(
        "{} orders in one hour have taken something away from accounts. If you did not sign them, somebody else has your map key",
        many.count
    ))
}

fn signed(text: String) -> Result<SignedBytes, NodeError> {
    SignedBytes::new(text.into_bytes()).map_err(|why| NodeError::Internal(why.to_string()))
}

/// Whether the group could not take an order now, because another server leads or most of them are away. That ends the look. Any other error is
/// about this one order.
fn not_now(why: NodeError) -> Result<String, NodeError> {
    match why {
        NodeError::Unavailable(_) | NodeError::MaybeApplied(_) => Err(why),
        why => Ok(why.to_string()),
    }
}

#[cfg(test)]
#[path = "operator_test.rs"]
mod tests;
