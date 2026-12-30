//! `azctl pay deliver`: what was paid for reaches the storage.
//!
//! The payments are a site ([`azlin_token::pay_asks`]), and a function of a site runs for one call. So something has to ask for
//! the next step, and this command does, once a minute from a timer:
//!
//! ```text
//!  1  pay.settle  reads what the payment companies sent, until nothing is left
//!  2  pay.settle  the periodic work
//!  3  pay.settle  gives the entitlements that the storage does not have
//!     pay.sign    signs them
//!     the storage takes them, and pay.settle hears what it said
//! ```
//!
//! It runs on a computer that is always on, for example the one of azproxy, and never on somebody's laptop. Whoever has just
//! paid does not wait for it: his app brings the signed entitlement itself. This is for the ones that nobody brought.
//!
//! The computer needs no key of the storage, because an entitlement proves itself by its signature. It has the key that lets it
//! ask `pay.settle`, in a file. With that key somebody can make the payments read and work, and he can neither sign an
//! entitlement nor change one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use azlin_client::first::{AzlinText, StorageAddress, Way};
use azlin_client::{
    Client, ClientSettings, ClientVersion, EntitlementTaken, Limits, NotDone, WhyNever,
};
use azlin_proto::b64_decode;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_token::paid::{self, Delivered};
use azlin_token::pay_asks::{Ask, Did, For, Paper, SharedKey, Signed, ToSign, Told, Work};
use serde::Serialize;
use serde_json::{json, Value};

use super::{http, out};

/// The most steps of one kind in one run. The next run goes on.
const MOST_STEPS: u32 = 500;

/// How long the site may take for a step: a function ends after a minute.
const A_STEP: Duration = Duration::from_secs(75);

/// The longest answer of the site.
const MOST_ANSWER: usize = 256 * 1024;

/// Behind every account there is.
const THE_END: &str = "ffffffffffffffffffffffffffffffff";

/// Where the payments are, and where the storage is.
#[derive(Debug, Clone)]
pub struct Between {
    /// `https://pay.example`.
    pub site: String,
    /// The `azlin://` line of the storage.
    pub storage: String,
    /// The file with the key for `pay.settle`.
    pub key_file: PathBuf,
    /// Where the client of the storage keeps the list of the servers. One run has it at a time.
    pub folder: PathBuf,
}

/// What a run did. No account stands in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Round {
    /// Deliveries of the payment companies that are in the books now.
    pub booked: u32,
    /// Deliveries of nobody we know. They are gone.
    pub junk: u32,
    /// Deliveries that stay for the next run, because a company or a database did not answer.
    pub waiting: u32,
    /// What the periodic work wrote for the watcher. `None`: another run did it.
    pub problems: Option<u32>,
    /// Entitlements that the storage has now.
    pub brought: u32,
    /// Entitlements that the storage did not take. They are brought again next time.
    pub refused: u32,
    /// Entitlements that an account never gets, because it was deleted or is of a larger kind. They do not come again, and the
    /// payments have written it down for the watcher.
    pub never: u32,
    /// Why the storage did not get the rest.
    pub storage: Option<String>,
}

impl Round {
    /// Everything that is there reached its place.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.refused == 0 && self.storage.is_none()
    }
}

/// The payments.
pub(crate) trait Site {
    /// The answer of the function `name`, as a page gets it.
    async fn call(&self, name: &str, input: &Value) -> anyhow::Result<Value>;
}

/// What the storage said to a signed entitlement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Put {
    Has,
    /// It has a higher number.
    Higher(u64),
    /// It has another one with this number.
    SameNumber,
    /// The account never gets this one.
    Never(WhyNever),
    /// It does not take this one. The words are for the log.
    Refused(String),
    /// Nobody answered, or nobody can say whether it arrived.
    NoAnswer(String),
}

/// Whoever takes the entitlements.
pub(crate) trait Storage {
    async fn put(&self, paper: Vec<u8>) -> Put;
}

/// A site behind azproxy.
pub(crate) struct LiveSite {
    base: String,
}

impl LiveSite {
    /// The site at `https://…`, or on this computer.
    pub(crate) fn at(address: &str) -> anyhow::Result<LiveSite> {
        let base = address.trim().trim_end_matches('/');
        let url = reqwest::Url::parse(base).ok();
        let is_here = |host: &str| matches!(host, "localhost" | "127.0.0.1" | "[::1]");
        let fits = url.as_ref().is_some_and(|url| {
            let host = url.host_str().unwrap_or_default();
            let plain = url.path() == "/" && url.query().is_none() && url.username().is_empty();
            plain && (url.scheme() == "https" || (url.scheme() == "http" && is_here(host)))
        });
        if !fits {
            return Err(out::err(
                out::USAGE,
                format!("{address} is no address of a payments site: write https://pay.example"),
            ));
        }
        Ok(LiveSite {
            base: base.to_string(),
        })
    }
}

impl Site for LiveSite {
    async fn call(&self, name: &str, input: &Value) -> anyhow::Result<Value> {
        let url = format!("{}/_azl/fn/{name}", self.base);
        let failed = |why: String| out::err(out::UNREACHABLE, format!("{url}: {why}"));
        let answer = http::shared()
            .post(&url)
            // azproxy takes a call only from a page of the site itself, or from a program that says that it means this site.
            .header("Origin", &self.base)
            .timeout(A_STEP)
            .json(input)
            .send()
            .await
            .map_err(|why| failed(why.without_url().to_string()))?;
        let status = answer.status();
        let text = azinit::util::http::text_capped(answer, MOST_ANSWER)
            .await
            .map_err(|why| failed(why.to_string()))?;
        if !status.is_success() {
            let shown: String = text.chars().take(300).collect();
            return Err(out::err(
                out::FAILED,
                format!("{url} answers {status}: {shown}"),
            ));
        }
        serde_json::from_str(&text).map_err(|_| failed("the answer is no JSON".to_string()))
    }
}

/// The client of the storage, without a credential.
pub(crate) struct LiveStorage {
    client: Client,
}

impl LiveStorage {
    pub(crate) async fn by(way: Way, folder: PathBuf) -> anyhow::Result<LiveStorage> {
        let Way { anchors, nodes } = way;
        let settings = ClientSettings {
            folder,
            anchors,
            nodes,
            version: ClientVersion::new(0, 1, 0),
            platform: azlin_client::Platform::Server,
            uploads: None,
            limits: Limits::STANDARD,
            provider: Arc::new(azinit::s3d::cluster::tls::hybrid_provider()),
        };
        let client = Client::start(settings)
            .await
            .map_err(|why| out::err(out::FAILED, format!("the storage client: {why}")))?;
        Ok(LiveStorage { client })
    }

    /// Says goodbye, and the folder is free for the next run.
    pub(crate) async fn stop(self) {
        self.client.stop().await;
    }
}

impl Storage for LiveStorage {
    async fn put(&self, paper: Vec<u8>) -> Put {
        match self.client.entitlement_put(paper).await {
            Ok(taken) => match *taken.to_ask_next() {
                EntitlementTaken::Now { .. } | EntitlementTaken::Already => Put::Has,
                EntitlementTaken::Older { newest } => Put::Higher(newest.get()),
                EntitlementTaken::AnotherWithThisNumber => Put::SameNumber,
                EntitlementTaken::Never { why } => Put::Never(why),
            },
            Err(why @ (NotDone::Refused(_) | NotDone::NoRightAnyMore)) => {
                Put::Refused(why.to_string())
            }
            Err(
                why @ (NotDone::NoNode(_)
                | NotDone::Later { .. }
                | NotDone::NoAnswer(_)
                | NotDone::Unknown(_)
                | NotDone::Map(_)
                | NotDone::NoMapYet
                | NotDone::NoWord(_)
                | NotDone::Stopped
                | NotDone::Disk(_)),
            ) => Put::NoAnswer(why.to_string()),
        }
    }
}

/// The two functions of the site that this command calls.
pub(crate) struct Desk<'a, S: Site> {
    pub site: &'a S,
    pub key: &'a SharedKey,
    /// The second it is.
    pub clock: &'a (dyn Fn() -> UnixSecs<WorkerClock> + Sync),
}

impl<S: Site> Desk<'_, S> {
    /// One step of `pay.settle`.
    async fn asks(&self, work: Work) -> anyhow::Result<Did> {
        let at = (self.clock)();
        let ask = serde_json::to_string(&Ask { at, work })?;
        let seal = self.key.seal(&ask);
        let answer = self
            .site
            .call("pay.settle", &json!({ "ask": ask, "seal": seal }))
            .await?;
        read("pay.settle", &answer)
    }

    /// The entitlements of `to_sign`, signed.
    pub(crate) async fn signs(&self, to_sign: &ToSign) -> anyhow::Result<Vec<Vec<u8>>> {
        let ask = serde_json::to_string(to_sign)?;
        let answer = self.site.call("pay.sign", &json!({ "ask": ask })).await?;
        let Signed { papers } = read("pay.sign", &answer)?;
        let wanted = match to_sign {
            ToSign::Owed { papers } => papers.len(),
            ToSign::Invitation(_) => 1,
        };
        let papers: Option<Vec<Vec<u8>>> = papers.iter().map(|paper| b64_decode(paper)).collect();
        papers
            .filter(|papers| papers.len() == wanted)
            .ok_or_else(|| odd("pay.sign"))
    }

    /// The deliveries, the periodic work, and the entitlements.
    pub(crate) async fn round(&self, storage: &impl Storage) -> anyhow::Result<Round> {
        let mut round = Round::default();
        for _ in 0..MOST_STEPS {
            let Did::Heard {
                booked,
                junk,
                wait,
                more,
            } = self.asks(Work::Heard).await?
            else {
                return Err(odd("pay.settle"));
            };
            round.booked += booked;
            round.junk += junk;
            round.waiting = wait;
            // What waits is the oldest, so another step would read the same ones again.
            if !more || booked + junk == 0 {
                break;
            }
        }
        round.problems = match self.asks(Work::Tick).await? {
            Did::Tick { problems } => Some(problems),
            Did::LeftOut => None,
            Did::Heard { .. } | Did::Owed { .. } | Did::Again { .. } => {
                return Err(odd("pay.settle"))
            }
        };
        self.brings(storage, &mut round).await?;
        Ok(round)
    }

    /// Brings every entitlement that is owed, page by page, and tells what the storage said to it.
    async fn brings(&self, storage: &impl Storage, round: &mut Round) -> anyhow::Result<()> {
        let (mut told, mut after) = (Vec::new(), None);
        for _ in 0..MOST_STEPS {
            let work = Work::Owed { told, after };
            let Did::Owed { papers, next, .. } = self.asks(work).await? else {
                return Err(odd("pay.settle"));
            };
            told = Vec::new();
            if !papers.is_empty() {
                let signed = self
                    .signs(&ToSign::Owed {
                        papers: papers.clone(),
                    })
                    .await?;
                for (paper, signed) in papers.into_iter().zip(signed) {
                    told.extend(self.puts(storage, paper, signed, round).await);
                    if round.storage.is_some() {
                        break;
                    }
                }
            }
            let is_last = next.is_none() || round.storage.is_some();
            if is_last && told.is_empty() {
                return Ok(());
            }
            // The last page is only told: behind the last account there is nobody. From the first one on, the ones that the
            // storage refused would come again, without an end.
            after = if is_last {
                Some(THE_END.to_string())
            } else {
                next
            };
        }
        Ok(())
    }

    async fn puts(
        &self,
        storage: &impl Storage,
        paper: Paper,
        signed: Vec<u8>,
        round: &mut Round,
    ) -> Option<Told> {
        let version = paper.version;
        let said = match storage.put(signed).await {
            Put::Has => {
                round.brought += 1;
                Delivered::Has { version }
            }
            // The next run brings one with a number above it.
            Put::Higher(newest) => Delivered::HasAnother { newest },
            Put::SameNumber => Delivered::HasAnother { newest: version },
            Put::Never(why) => {
                let why = match why {
                    WhyNever::Erased => paid::WhyNever::Erased,
                    WhyNever::SmallerKind => paid::WhyNever::SmallerKind,
                    // That is said to an invitation, and this one is for an account.
                    WhyNever::Over => {
                        round.refused += 1;
                        log::error!("the storage calls an entitlement an invitation");
                        return None;
                    }
                };
                round.never += 1;
                Delivered::Never { version, why }
            }
            Put::Refused(why) => {
                round.refused += 1;
                log::error!("the storage does not take an entitlement: {why}");
                return None;
            }
            Put::NoAnswer(why) => {
                round.storage = Some(why);
                return None;
            }
        };
        Some(Told {
            account: paper.account,
            said,
        })
    }

    /// Every account gets a new entitlement ([`Work::Again`]). How many there are.
    pub(crate) async fn all_again(&self) -> anyhow::Result<u32> {
        let (mut all, mut after) = (0, None);
        loop {
            let Did::Again { accounts, next } = self.asks(Work::Again { after }).await? else {
                return Err(odd("pay.settle"));
            };
            all += accounts;
            match next {
                Some(_) => after = next,
                None => return Ok(all),
            }
        }
    }
}

/// The text in `answer` of a function, read as `T`.
fn read<T: serde::de::DeserializeOwned>(name: &str, answer: &Value) -> anyhow::Result<T> {
    let text = answer["answer"].as_str().ok_or_else(|| odd(name))?;
    serde_json::from_str(text).map_err(|_| odd(name))
}

fn odd(name: &str) -> anyhow::Error {
    out::err(
        out::FAILED,
        format!(
            "{name} gave an answer that this azctl does not know: is the site of another version?"
        ),
    )
}

/// The key in `file`, for `whom`.
pub(crate) fn key_in(file: &Path, whom: For) -> anyhow::Result<SharedKey> {
    let shown = file.display();
    let text = crate::token_native::read_secret_file(&file.to_string_lossy())
        .map_err(|why| out::err(out::USAGE, format!("{shown}: {why}")))?;
    SharedKey::parse(&text, whom).map_err(|why| out::err(out::USAGE, format!("{shown}: {why}")))
}

/// The storage of an `azlin://` line.
pub(crate) fn storage_of(line: &str) -> anyhow::Result<StorageAddress> {
    let none = |why: String| out::err(out::USAGE, format!("the line of the storage: {why}"));
    match AzlinText::read(line) {
        Ok(AzlinText::Storage(address)) => Ok(address),
        Ok(AzlinText::Account(account)) => Ok(account.storage),
        Ok(AzlinText::Person(person)) => Ok(person.account.storage),
        Ok(AzlinText::Invited(invited)) => Ok(invited.storage),
        Ok(AzlinText::App(_)) => Err(none("it is for an app and names no storage".to_string())),
        Err(why) => Err(none(why.to_string())),
    }
}

/// The second it is, by the clock of this computer.
pub(crate) fn now() -> UnixSecs<WorkerClock> {
    UnixSecs::new(azinit::util::now())
}

/// One run.
///
/// # Errors
///
/// The site does not answer, or the settings do not read. A storage that does not answer is no error: it stands in the
/// [`Round`], and what the payment companies sent is in the books all the same.
pub async fn deliver(between: &Between) -> anyhow::Result<Round> {
    let site = LiveSite::at(&between.site)?;
    let key = key_in(&between.key_file, For::Settle)?;
    let address = storage_of(&between.storage)?;
    let storage = LiveStorage::by(Way::by_text(&address), between.folder.clone()).await?;
    let desk = Desk {
        site: &site,
        key: &key,
        clock: &now,
    };
    let round = desk.round(&storage).await;
    storage.stop().await;
    round
}

/// Somebody stole the payments key, and the site has a new one: every account gets a new entitlement, and the next runs of
/// [`deliver`] bring them.
///
/// # Errors
///
/// The site does not answer. It can be started again: an account gets one more number then.
pub async fn all_again(site: &str, key_file: &Path) -> anyhow::Result<u32> {
    let site = LiveSite::at(site)?;
    let key = key_in(key_file, For::Settle)?;
    let desk = Desk {
        site: &site,
        key: &key,
        clock: &now,
    };
    desk.all_again().await
}

/// The line of a run, for the log of the timer.
#[must_use]
pub fn text(round: &Round) -> String {
    let mut line = format!(
        "{} payments booked, {} entitlements brought",
        round.booked, round.brought
    );
    for (count, what) in [
        (round.waiting, "deliveries wait"),
        (round.junk, "deliveries of nobody we know"),
        (
            round.problems.unwrap_or_default(),
            "problems for the watcher",
        ),
        (round.refused, "entitlements refused by the storage"),
        (round.never, "entitlements that an account never gets"),
    ] {
        if count > 0 {
            line.push_str(&format!(", {count} {what}"));
        }
    }
    if let Some(why) = &round.storage {
        line.push_str(&format!("; the storage did not get the rest: {why}"));
    }
    line
}

#[cfg(test)]
#[path = "pay_deliver_tests.rs"]
mod tests;
