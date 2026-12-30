//! Visitors of links: `link_resolve` and `link_login`.
//!
//! ```text
//!  a visitor ──► any server ──► the leader ──► the link, its account and the one who made it, as they are now
//!                                   │
//!                                   ├── "not for you", "it has ended": no entry of the log, no credential
//!                                   │
//!                                   └── it opens ──► an entry that counts it ──► a credential for a quarter of an hour
//! ```
//!
//! The leader of the metadata group answers all of it. A link that was ended a second ago opens nowhere, also when the server that the visitor
//! asked has not heard of it. And the wrong passwords of a visitor are counted at one place, whichever server he asks next.
//!
//! # What the leader remembers
//!
//! [`Visits`] is in memory only, and every table of it is bounded. With the leader goes what it says: a visitor then has his five tries once
//! more, and whoever was in the middle of a login begins again.
//!
//! - the wrong passwords of the last hour (`azlin_linkpass::guesses`),
//! - the logins between their first and their second message,
//! - which connection has shown the password of which link,
//! - who opened a link, for the ones whom we know. His credential for the link does not say it, so that nobody can take it for his own one,
//! - how often somebody asked for a link that is not there, began a login, or pressed the button,
//! - what a visitor has had of a link, and what went out over the links and stands in no entry yet ([`sent`]).
//!
//! **No address is written down.** The address of a visitor comes here with his question, cut to its network, and stays only as a hash with a key
//! that is drawn anew each day and never leaves this memory. Nothing of it goes into the log of the group.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::mem;
use std::sync::{Mutex, MutexGuard, PoisonError};

use azlin_creds::{GrantClaims, Holder};
use azlin_linkpass::guesses::{Door as DoorOf, DoorKey, Guesses, Try, Visitor, Whose};
use azlin_linkpass::Record;
use azlin_links::credential::{CredentialSpec, CREDENTIAL_TTL};
use azlin_links::misses::{
    BudgetKey, MissBudget, MissError, MissTable, MissVerdict, MISS_CAPACITY, MISS_REFILL,
};
use azlin_links::{DeviceToken, PublicLinkId};
use azlin_proto::contract4::native::Right;
use azlin_proto::random_bytes;
use azlin_regbase::{AccountId, CredentialNonce, Exporter, LeaderTime, MemberId, Place, SignerId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::{About, Asker, Known, Reach, Whether};
use azlin_registry::dispatch::links::look::{
    find, under_id, Closed, Door, Password, Today, UnderId, Visit,
};
use azlin_registry::dispatch::links::sent::Piece;
use azlin_registry::dispatch::links::{
    shown, would_open, LinksCmd, LinksReply, NoLink, Open, Would,
};
use azlin_registry::dispatch::team_log::TeamStates;
use azlin_registry::dispatch::{Answer, Command, Stopped};
use azlin_registry::entries::team_place;
use azlin_registry::restore::newest_of_storage;
use azlin_registry::said::Said;
use azlin_registry::share_rows::LinkNow;
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::Span;
use azlin_wire::bad::NotWritten;
use azlin_wire::head::Header;
use azlin_wire::ids::LoginId;
use azlin_wire::values::{CredentialBytes, GuessesLeft, Setting};
use azlin_wire::verbs::{
    AskedLink, Guesses as WhoseGuesses, LinkFace, LinkLogin, LinkLoginAnswer, LinkOpened,
    LinkResolve, LinkResolveAnswer, LinkStep, LoginOutcome, LoginStep,
};
use serde::{Deserialize, Serialize};

use super::issue::Leads;
use super::{order, right};
use crate::s3d::{Node, NodeError};

/// So many visitors, links, logins and connections each table remembers. Then the oldest one goes, or the one with the fewest wrong passwords. All tables
/// together have less than 160 MiB when they are full (est.), and most of that only when 16,384 people read links with 16,384 files each.
const REMEMBERED: usize = 16_384;
/// How long a login waits for its second message, and how long a connection has shown the password. A person types it, his device works on it
/// for some seconds, and then the link is opened.
const LOGIN_LASTS: Span = Span::minutes(10);
/// The logins that somebody may begin in a burst, and how fast they come back (est.). Everybody meets this limit, also with links that are
/// there: a limit for made-up links alone would tell which ones are made up.
const LOGINS: (u32, Span) = (60, Span::minutes(1));
/// The same for pressing the button (est.). Each press is an entry of the log. A whole office can stand behind one address.
const OPENINGS: (u32, Span) = (600, Span::secs(6));

const DAY: u64 = 24 * 60 * 60;

mod sent;

/// A visitor on his connection, as the server knows him that he talks to.
#[derive(Clone, Copy)]
pub struct Stands<'a> {
    /// The credential that he has shown. It can be his own one, or the one of the link that he goes on with.
    pub known: Option<&'a Known>,
    /// What only the two ends of the connection know. The password of a link that was shown on one connection counts on no other one.
    pub exporter: Exporter,
    /// His address, cut to its network ([`crate::s3d::native::between::ComesFrom`]).
    pub from: [u8; 16],
}

/// The question of a visitor, on its way from the server that he talks to, to the leader. Or what that server has sent him.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedVisit {
    asks: Asks,
    known: Option<Vec<u8>>,
    /// Empty when the server itself asks. What it has sent belongs to a credential and to no connection.
    exporter: Vec<u8>,
    from: [u8; 16],
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Asks {
    Resolve(Vec<u8>),
    Login {
        ask: Vec<u8>,
        /// The body: nothing for the first message, and 32 bytes for the second one.
        proof: Vec<u8>,
    },
    /// A piece of a file goes out to him, or has gone out.
    Sent(sent::Told),
    /// What the leader has remembered of these may be written now.
    WriteWhatWaits,
}

impl AskedVisit {
    /// # Errors
    /// The question has no spelling. It was read from one, so this does not come.
    pub fn resolve(ask: &LinkResolve, stands: &Stands<'_>) -> Result<AskedVisit, NotWritten> {
        Ok(AskedVisit::of(Asks::Resolve(ask.encode()?), stands))
    }

    /// # Errors
    /// See [`AskedVisit::resolve`].
    pub fn login(
        ask: &LinkLogin,
        proof: Vec<u8>,
        stands: &Stands<'_>,
    ) -> Result<AskedVisit, NotWritten> {
        let ask = ask.encode()?;
        Ok(AskedVisit::of(Asks::Login { ask, proof }, stands))
    }

    /// A piece of a file goes out, or has gone out, to somebody with this credential of a link.
    #[must_use]
    pub fn sent(piece: &Piece, known: &Known) -> AskedVisit {
        AskedVisit::of_the_server(Asks::Sent(sent::Told::of(piece)), known)
    }

    /// The time that the leader has named with [`Visited::Later`] is over.
    #[must_use]
    pub fn write_what_waits(known: &Known) -> AskedVisit {
        AskedVisit::of_the_server(Asks::WriteWhatWaits, known)
    }

    fn of_the_server(asks: Asks, known: &Known) -> AskedVisit {
        AskedVisit {
            asks,
            known: Some(to_vec(known)),
            exporter: Vec::new(),
            from: [0; 16],
        }
    }

    fn of(asks: Asks, stands: &Stands<'_>) -> AskedVisit {
        AskedVisit {
            asks,
            known: stands.known.map(to_vec),
            exporter: stands.exporter.as_bytes().to_vec(),
            from: stands.from,
        }
    }
}

/// Neither who it is, nor from where, nor what he types belongs into a log.
impl std::fmt::Debug for AskedVisit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.asks {
            Asks::Resolve(_) => "AskedVisit(link_resolve)",
            Asks::Login { .. } => "AskedVisit(link_login)",
            Asks::Sent(_) => "AskedVisit(sent)",
            Asks::WriteWhatWaits => "AskedVisit(write_what_waits)",
        })
    }
}

/// What came of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visited {
    /// The header of the answer, and the body behind it.
    Answer { header: Vec<u8>, body: Vec<u8> },
    /// There is no such link.
    NotThere,
    /// He asks too often. After so many seconds he may ask again.
    Slower { seconds: u64 },
    /// Nothing was done now. Asking again soon helps. A login begins with its first message again.
    NotNow,
    /// To [`AskedVisit::sent`]: the piece may go out, and it is counted.
    GoesOn,
    /// The same, and it is not in the log yet. After so many seconds the server asks with [`AskedVisit::write_what_waits`].
    Later { seconds: u64 },
    /// To [`AskedVisit::sent`]: the piece does not go out. The link was shut, or it has no download and no bytes left.
    NoMore,
}

/// A credential does not belong into a log.
impl std::fmt::Debug for Visited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Visited::Answer { body, .. } => write!(f, "Answer({} bytes)", body.len()),
            Visited::NotThere => f.write_str("NotThere"),
            Visited::Slower { seconds } => write!(f, "Slower({seconds})"),
            Visited::NotNow => f.write_str("NotNow"),
            Visited::GoesOn => f.write_str("GoesOn"),
            Visited::Later { seconds } => write!(f, "Later({seconds})"),
            Visited::NoMore => f.write_str("NoMore"),
        }
    }
}

/// A leader who can log an order for a person. [`Leads::log`] is for orders that nobody asked for.
pub trait Opens: Leads {
    /// Writes an order into the log, with the right by which it was asked, and waits until it is applied.
    fn log_for(
        &self,
        whether: &Whether,
        order: &Command,
    ) -> impl Future<Output = Result<Answer, NodeError>> + Send;
}

impl Opens for Node {
    async fn log_for(&self, whether: &Whether, order: &Command) -> Result<Answer, NodeError> {
        let request = right::asked(whether, order::request(order));
        let said = self.propose(request).await?;
        Ok(order::every_answer(said)?)
    }
}

/// Answers the question of a visitor.
///
/// Only the leader of the metadata group calls it.
///
/// # Errors
/// The rows were not read, or the log did not answer. The question can be asked again: an opening that is counted twice is no harm, because the
/// first time and the devices are the same ones.
pub async fn visit(
    leader: &impl Opens,
    visits: &Visits,
    asked: &AskedVisit,
) -> Result<Visited, NodeError> {
    // the server in between has written all of this, so it is a fault of that server
    let broken = || NodeError::Internal("the question of a visitor does not read".into());
    let known = asked.known.as_deref().map(from_slice::<Known>);
    let known = known.transpose().map_err(|_| broken())?;
    let stands = || {
        let exporter: [u8; Exporter::LEN] =
            asked.exporter.as_slice().try_into().map_err(|_| broken())?;
        Ok::<_, NodeError>(Stands {
            known: known.as_ref(),
            exporter: Exporter::from_bytes(exporter),
            from: asked.from,
        })
    };
    match &asked.asks {
        Asks::Sent(told) => {
            let known = known.as_ref().ok_or_else(broken)?;
            sent::sent(leader, visits, known, told).await
        }
        Asks::WriteWhatWaits => {
            let known = known.as_ref().ok_or_else(broken)?;
            sent::write_what_waits(leader, visits, known).await
        }
        Asks::Resolve(ask) => {
            let ask = LinkResolve::decode(ask).map_err(|_| broken())?;
            resolve(leader, visits, ask, stands()?).await
        }
        Asks::Login { ask, proof } => {
            let ask = LinkLogin::decode(ask).map_err(|_| broken())?;
            let stands = stands()?;
            match ask.step {
                LoginStep::First => first(leader, visits, ask.asked, stands).await,
                LoginStep::Second { login } => {
                    let proof = proof.as_slice().try_into().map_err(|_| broken())?;
                    second(leader.now()?, visits, &ask.asked, login, &proof, &stands)
                }
            }
        }
    }
}

// ---- link_resolve ----

/// A link that opens for this visitor, and everything for his credential. All of it is from one state of the rows.
struct Ready {
    account: AccountId,
    row: LinkNow,
    spec: CredentialSpec,
    /// The person, if we know him and the rows of today say that he is one.
    member: Option<MemberId>,
    rules: azlin_regbase::PolicyEpoch,
    place: Place,
}

enum Found {
    NotThere,
    Says(LinkOpened),
    Face(Box<LinkFace>),
    Opens(Box<Ready>),
}

impl From<Closed> for Found {
    fn from(why: Closed) -> Found {
        match why {
            Closed::NotThere => Found::NotThere,
            Closed::Says(outcome) => Found::Says(outcome),
        }
    }
}

impl Ready {
    fn of(view: &dyn RegistryRead, door: &Door, spec: CredentialSpec) -> Result<Ready, StoreError> {
        let account = door.account;
        let gone = |what| StoreError::Corrupt(what);
        let row = view
            .account(&account)?
            .ok_or(gone("a link of no account"))?;
        let place = team_place(view, &account, newest_of_storage(view)?)?;
        Ok(Ready {
            account,
            row: door.now.clone(),
            spec,
            member: door.visitor().member().copied(),
            rules: row.policy_epoch,
            place: place.ok_or(gone("the link of an account without a team log"))?,
        })
    }
}

/// The person on this connection. Somebody with the credential of a link is nobody whom we know, and neither is an app.
fn person(known: Option<&Known>) -> Option<Known> {
    let known = known?;
    match known.reach {
        Reach::AllOfThePerson => Some(known.clone()),
        Reach::Only(_) => None,
    }
}

async fn resolve(
    leader: &impl Opens,
    visits: &Visits,
    ask: LinkResolve,
    stands: Stands<'_>,
) -> Result<Visited, NodeError> {
    let now = leader.now()?;
    let (whom, shown) = {
        let mut visits = visits.held();
        let whom = visits.whom(&stands, now);
        if let Some(seconds) = visits.misses.wait(whom, now) {
            return Ok(Visited::Slower { seconds });
        }
        if matches!(ask.step, LinkStep::Open | LinkStep::OpenAndBeNamed) {
            if let Some(seconds) = visits.openings.wait(whom, now) {
                return Ok(Visited::Slower { seconds });
            }
            visits.openings.one_more(whom, now);
        }
        (whom, visits.shown_on(&stands.exporter, now))
    };
    let said = match ask.step {
        LinkStep::Look => front(leader, ask, person(stands.known), now).await,
        LinkStep::Open | LinkStep::OpenAndBeNamed => {
            open(leader, visits, ask, person(stands.known), shown, now).await
        }
        LinkStep::GoOn => go_on(leader, visits, ask, stands.known, now).await,
    };
    if matches!(said, Ok(Visited::NotThere)) {
        visits.held().misses.one_more(whom, now);
    }
    said
}

fn device_of(ask: &LinkResolve) -> Option<DeviceToken> {
    match &ask.device {
        Setting::Is(token) => Some(DeviceToken::from_bytes(*token.as_bytes())),
        Setting::Unset => None,
    }
}

/// The page in front of a link. It counts nothing: the program of a mail server looks at every address in a mail.
async fn front(
    leader: &impl Opens,
    ask: LinkResolve,
    by: Option<Known>,
    now: LeaderTime,
) -> Result<Visited, NodeError> {
    let found = leader.look_with(move |view, checks| {
        let Some(door) = Door::find(view, checks.teams, &ask.asked, by.as_ref(), now)? else {
            return Ok(Found::NotThere);
        };
        let visit = Visit {
            asked: &ask.asked,
            by: by.as_ref(),
            device: device_of(&ask),
            // the page itself says that there is a password
            password: Password::Shown,
            today: Today::NOT_ASKED,
        };
        Ok(match door.opens(&visit, now) {
            Ok(_) => Found::Face(Box::new(shown::face(&door.now))),
            Err(why) => why.into(),
        })
    });
    match found.await? {
        Found::Face(face) => answer(LinkOpened::Face, face.encode()),
        Found::Says(outcome) => says(outcome),
        Found::NotThere => Ok(Visited::NotThere),
        Found::Opens(_) => Err(NodeError::Internal("a look opened a link".into())),
    }
}

/// A person has pressed the button. The rows decide twice, as for a new credential of a device ([`super::issue`]): first here, where a no costs no
/// entry, and then in the entry that counts the opening.
async fn open(
    leader: &impl Opens,
    visits: &Visits,
    ask: LinkResolve,
    by: Option<Known>,
    shown: BTreeSet<PublicLinkId>,
    now: LeaderTime,
) -> Result<Visited, NodeError> {
    let key = match leader.signs().open().await {
        Ok(key) => key,
        Err(why) => return Ok(not_now("no credential key", &why)),
    };
    let whoever = by.clone();
    let found =
        leader.look_with(move |view, checks| before(view, checks.teams, ask, whoever, &shown, now));
    let (cmd, ready) = match found.await? {
        Some((cmd, Found::Opens(ready))) => (cmd, *ready),
        Some((_, Found::Says(outcome))) => return says(outcome),
        Some((_, Found::NotThere | Found::Face(_))) | None => return Ok(Visited::NotThere),
    };
    let whether = Whether {
        asker: by
            .clone()
            .map_or(Asker::Stranger, |by| Asker::Known(Box::new(by))),
        right: Right::Anybody,
        about: About::Account,
    };
    let order = Command::Links(LinksCmd::Open(cmd));
    match leader.log_for(&whether, &order).await? {
        Answer::Links(LinksReply::Opened(said)) => match said.into_header().outcome {
            LinkOpened::Open => {}
            // somebody else had the last opening, or the link was ended in this moment
            other => return says(other),
        },
        Answer::Links(LinksReply::Refused(NoLink::NoSuchLink))
        | Answer::Stopped(Stopped::NoSuchAccount) => return Ok(Visited::NotThere),
        Answer::Stopped(Stopped::Account(_)) => return says(LinkOpened::NoPublicLinks),
        other => return Ok(not_now("the entry was not carried out", &other)),
    }
    let who = GetsIt { by, old: None };
    opened(leader, visits, key, ready, who, now).await
}

/// What an opening would do, and the order for it. It names the link by its id, also when the visitor came with a readable name: between this look
/// and the entry the name can come to another link, and then that one would be counted.
fn before(
    view: &dyn RegistryRead,
    teams: &dyn TeamStates,
    ask: LinkResolve,
    by: Option<Known>,
    shown: &BTreeSet<PublicLinkId>,
    now: LeaderTime,
) -> Result<Option<(Open, Found)>, StoreError> {
    let Some((account, link)) = find(view, &ask.asked)? else {
        return Ok(None);
    };
    let ask = LinkResolve {
        asked: AskedLink::Id { link },
        ..ask
    };
    let cmd = Open {
        account,
        ask: Said::new(ask).map_err(|_| StoreError::Corrupt("a question that nobody can write"))?,
        by,
        password: if shown.contains(&link) {
            Password::Shown
        } else {
            Password::NotShown
        },
    };
    let found = match would_open(view, teams, &cmd, now)? {
        Would::Open(door, spec) => Found::Opens(Box::new(Ready::of(view, &door, spec)?)),
        Would::Hear(outcome) => Found::Says(outcome),
        Would::NotThere => Found::NotThere,
    };
    Ok(Some((cmd, found)))
}

/// Somebody goes on with a link that he has opened. Nothing is counted, and no entry is written.
///
/// For a link that is not for everybody, the person is asked about again by the rows of today: whoever was taken out of the account since then
/// does not go on. When this leader did not give out his credential, it knows no person, and he opens the link once more.
async fn go_on(
    leader: &impl Opens,
    visits: &Visits,
    ask: LinkResolve,
    known: Option<&Known>,
    now: LeaderTime,
) -> Result<Visited, NodeError> {
    let Some((known, before)) = known.and_then(|known| Some((known, shown::shown(known)?))) else {
        return says(LinkOpened::OldCredential);
    };
    let by = visits.held().people.get(&known.nonce, now).cloned();
    let (account, person, old) = (known.who.account, by.clone(), known.nonce);
    let key = match leader.signs().open().await {
        Ok(key) => key,
        Err(why) => return Ok(not_now("no credential key", &why)),
    };
    let found = leader.look_with(move |view, checks| {
        let Some(door) = Door::find(view, checks.teams, &ask.asked, by.as_ref(), now)? else {
            return Ok(Found::NotThere);
        };
        if door.account != account {
            return Ok(Found::Says(LinkOpened::OldCredential));
        }
        let visit = Visit {
            asked: &ask.asked,
            by: by.as_ref(),
            device: device_of(&ask),
            password: Password::Shown,
            today: Today::NOT_ASKED,
        };
        Ok(match door.goes_on(&visit, &before, now) {
            Ok(spec) => Found::Opens(Box::new(Ready::of(view, &door, spec)?)),
            Err(why) => why.into(),
        })
    });
    match found.await? {
        Found::Opens(ready) => {
            let who = GetsIt {
                by: person,
                old: Some(old),
            };
            opened(leader, visits, key, *ready, who, now).await
        }
        Found::Says(outcome) => says(outcome),
        Found::NotThere | Found::Face(_) => Ok(Visited::NotThere),
    }
}

/// Who gets a credential for a link.
struct GetsIt {
    /// The person, if we know him.
    by: Option<Known>,
    /// The credential with which he goes on. What he has had with it counts for the new one too.
    old: Option<CredentialNonce>,
}

/// Has the credential signed and writes the answer.
///
/// The credential names the account of the link and no person: whoever has it can read what the link shows, and that is all that it says. It has
/// no key of its own, because a link has none.
async fn opened(
    leader: &impl Opens,
    visits: &Visits,
    key: SignerId,
    ready: Ready,
    GetsIt { by, old }: GetsIt,
    now: LeaderTime,
) -> Result<Visited, NodeError> {
    let Ready {
        account,
        row,
        spec,
        member,
        rules,
        place,
    } = ready;
    let fault = |what: &str| NodeError::Internal(format!("the credential of a link: {what}"));
    let until = now.checked_add(spec.ttl).ok_or_else(|| fault("its end"))?;
    let scopes = shown::scopes(&spec).map_err(|why| fault(&why.to_string()))?;
    let mut nonce = [0; 16];
    random_bytes(&mut nonce);
    let nonce = CredentialNonce::from_bytes(nonce);
    let facts = GrantClaims {
        account,
        member: NOBODY,
        device: None,
        policy_epoch: rules,
        scopes: Some(scopes),
        issued_at: now,
        expires_at: until,
        nonce,
        sso: None,
        holder: Holder::WhoeverHasIt,
        hardware: None,
        place,
    };
    let credential = match leader.signs().credential(key, facts).await {
        Ok(credential) => credential,
        Err(why) => return Ok(not_now("it was not signed", &why)),
    };
    let credential = CredentialBytes::new(credential).ok_or_else(|| fault("it is too long"))?;
    if let (Some(by), Some(_)) = (by, member) {
        visits.held().people.put(nonce, by, now);
    }
    if let Some(old) = old {
        visits.held().sent.goes_on(&old, nonce, now);
    }
    let open = shown::opened(&row, credential, until, member.as_ref());
    answer(LinkOpened::Open, open.encode())
}

/// The member in the credential of a link. No person has this number: it is drawn, and 16 zeros do not come.
const NOBODY: MemberId = MemberId::from_bytes([0; 16]);

fn answer(outcome: LinkOpened, body: Result<Vec<u8>, NotWritten>) -> Result<Visited, NodeError> {
    let written = |why: NotWritten| NodeError::Internal(format!("an open link: {why}"));
    Ok(Visited::Answer {
        header: LinkResolveAnswer { outcome }.encode().map_err(written)?,
        body: body.map_err(written)?,
    })
}

fn says(outcome: LinkOpened) -> Result<Visited, NodeError> {
    answer(outcome, Ok(Vec::new()))
}

fn not_now(what: &'static str, why: &dyn std::fmt::Debug) -> Visited {
    log::warn!(target: "azlin::registry", "no link is opened now, {what}: {why:?}");
    Visited::NotNow
}

// ---- link_login ----

/// What the rows say about the password of a link.
enum OfTheLink {
    NoLink,
    NoPassword,
    Password(PublicLinkId, Vec<u8>),
}

fn password_of(view: &dyn RegistryRead, asked: &AskedLink) -> Result<OfTheLink, StoreError> {
    let Some((account, link)) = find(view, asked)? else {
        return Ok(OfTheLink::NoLink);
    };
    Ok(match under_id(view, &account, &link)? {
        Some(UnderId::Link(row)) => match &row.parts.header().password {
            Setting::Is(record) => OfTheLink::Password(link, record.as_bytes().to_vec()),
            Setting::Unset => OfTheLink::NoPassword,
        },
        Some(UnderId::Replaced(_)) | None => OfTheLink::NoLink,
    })
}

/// The address as it was typed, for the tables of addresses without a link.
fn address(asked: &AskedLink) -> Vec<u8> {
    match asked {
        AskedLink::Id { link } => [&[1][..], link.as_bytes()].concat(),
        AskedLink::Slug { slug } => [&[2][..], slug.as_str().as_bytes()].concat(),
    }
}

/// 16 bytes that stand for `parts`.
fn short(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 16] {
    let mut hasher = blake3::Hasher::new_keyed(key);
    for part in parts {
        hasher.update(&(part.len() as u64).to_be_bytes());
        hasher.update(part);
    }
    let mut short = [0; 16];
    hasher.finalize_xof().fill(&mut short);
    short
}

/// The salt and the work for the device. The try is taken here, before anybody looks at a password.
async fn first(
    leader: &impl Opens,
    visits: &Visits,
    asked: AskedLink,
    stands: Stands<'_>,
) -> Result<Visited, NodeError> {
    let now = leader.now()?;
    let (whom, nobody) = {
        let mut visits = visits.held();
        let whom = visits.whom(&stands, now);
        if let Some(seconds) = visits.logins.wait(whom, now) {
            return Ok(Visited::Slower { seconds });
        }
        visits.logins.one_more(whom, now);
        (whom, visits.nobody)
    };
    let address = address(&asked);
    let found = leader.look(move |view| password_of(view, &asked)).await?;
    let made_up = || {
        let record = Record::of_nobody(&nobody, &address);
        record.map_err(|why| NodeError::Internal(format!("the password of no link: {why}")))
    };
    let (link, record) = match found {
        OfTheLink::NoPassword => return login(LoginOutcome::NoPassword, Vec::new()),
        OfTheLink::NoLink => (None, made_up()?),
        OfTheLink::Password(link, record) => match Record::from_bytes(&record) {
            Ok(record) => (Some(link), record),
            // whoever made the link sent bytes that are no record, so no password opens it
            Err(why) => {
                log::info!(target: "azlin::registry", "a link has a password that nobody can type: {why}");
                (Some(link), made_up()?)
            }
        },
    };
    let door = match &link {
        Some(link) => DoorOf::Link(DoorKey::from_bytes(short(&nobody, &[link.as_bytes()]))),
        None => DoorOf::Nowhere(DoorKey::from_bytes(short(&nobody, &[&address]))),
    };
    let challenge = record.challenge().to_bytes().to_vec();
    let mut visits = visits.held();
    let visitor = Visitor::from_bytes(whom);
    let taken = match visits.guesses.take(visitor, door, now.as_secs()) {
        Ok(taken) => taken,
        Err(too_many) => {
            let whose = match too_many.whose {
                Whose::Yours => WhoseGuesses::Yours,
                Whose::Everybodys => WhoseGuesses::Everybodys,
            };
            let until = LeaderTime::from_secs(too_many.until);
            return login(LoginOutcome::TooMany { whose, until }, Vec::new());
        }
    };
    let mut id = [0; 16];
    random_bytes(&mut id);
    let id = LoginId::from_bytes(id);
    let begun = Begun {
        exporter: *stands.exporter.as_bytes(),
        address,
        visitor,
        door,
        link,
        record,
        login: Login::Waits(taken),
    };
    // made-up links have a table of their own, so nobody pushes out the login of somebody at a real one
    match link {
        Some(_) => visits.begun.put(id, begun, now),
        None => visits.begun_nowhere.put(id, begun, now),
    }
    login(LoginOutcome::GoOn { login: id }, challenge)
}

/// The proof. A message that comes twice gets the same answer, and each login is one try, whatever comes the second time.
fn second(
    now: LeaderTime,
    visits: &Visits,
    asked: &AskedLink,
    id: LoginId,
    proof: &[u8; 32],
    stands: &Stands<'_>,
) -> Result<Visited, NodeError> {
    let mut visits = visits.held();
    let State {
        guesses,
        begun,
        begun_nowhere,
        shown,
        ..
    } = &mut *visits;
    let found = match begun.get(&id, now) {
        Some(begun) => Some(begun),
        None => begun_nowhere.get(&id, now),
    };
    let same = |begun: &&mut Begun| {
        begun.exporter == *stands.exporter.as_bytes() && begun.address == address(asked)
    };
    // It waited too long, another server leads now, or it is the login of somebody else.
    let Some(begun) = found.filter(same) else {
        return Ok(Visited::NotNow);
    };
    let is_right = begun.record.verify(proof);
    let said = if is_right {
        LoginOutcome::Right
    } else {
        let left = guesses.left(begun.visitor, begun.door, now.as_secs());
        let left = GuessesLeft::new(u64::from(left));
        let left = left.ok_or_else(|| NodeError::Internal("more tries than there are".into()))?;
        LoginOutcome::Wrong { left }
    };
    let said = match mem::replace(&mut begun.login, Login::Said(said)) {
        Login::Said(before) => {
            begun.login = Login::Said(before);
            before
        }
        Login::Waits(taken) => {
            if is_right {
                guesses.right(taken);
            }
            said
        }
    };
    if let (LoginOutcome::Right, Some(link)) = (said, begun.link) {
        let mut links = shown.take(&begun.exporter, now).unwrap_or_default();
        links.insert(link);
        shown.put(begun.exporter, links, now);
    }
    login(said, Vec::new())
}

fn login(outcome: LoginOutcome, body: Vec<u8>) -> Result<Visited, NodeError> {
    let header = LinkLoginAnswer { outcome }.encode();
    let header = header.map_err(|why| NodeError::Internal(format!("a login: {why}")))?;
    Ok(Visited::Answer { header, body })
}

// ---- the memory ----

/// What the leader remembers of the visitors. See the top of this file.
pub struct Visits {
    state: Mutex<State>,
}

struct State {
    /// For the answers about links that are not there. It is drawn when the server starts and never told.
    nobody: [u8; 32],
    day: OfTheDay,
    guesses: Guesses,
    begun: Kept<LoginId, Begun>,
    begun_nowhere: Kept<LoginId, Begun>,
    /// The links whose password was shown on a connection.
    shown: Kept<[u8; Exporter::LEN], BTreeSet<PublicLinkId>>,
    /// Who opened a link, by the number of the credential that he got for it.
    people: Kept<CredentialNonce, Known>,
    misses: Often,
    logins: Often,
    openings: Often,
    sent: sent::Sent,
}

/// The key of a day. The hashes of addresses that were made with the one of yesterday belong to nobody any more.
struct OfTheDay {
    day: u64,
    key: [u8; 32],
}

/// A login between its two messages.
struct Begun {
    exporter: [u8; Exporter::LEN],
    address: Vec<u8>,
    visitor: Visitor,
    door: DoorOf,
    /// `None`: there is no link with this address, and no password is right.
    link: Option<PublicLinkId>,
    record: Record,
    login: Login,
}

enum Login {
    /// The try that was taken for it. It is given back when the password is right.
    Waits(Try),
    Said(LoginOutcome),
}

impl Visits {
    /// An empty memory.
    ///
    /// # Errors
    /// One of the limits in this file is none.
    pub fn new() -> Result<Visits, MissError> {
        let mut nobody = [0; 32];
        random_bytes(&mut nobody);
        let state = State {
            nobody,
            day: OfTheDay {
                day: 0,
                key: [0; 32],
            },
            guesses: Guesses::new(REMEMBERED),
            begun: Kept::new(LOGIN_LASTS),
            begun_nowhere: Kept::new(LOGIN_LASTS),
            shown: Kept::new(LOGIN_LASTS),
            people: Kept::new(CREDENTIAL_TTL),
            misses: Often::new((MISS_CAPACITY, MISS_REFILL))?,
            logins: Often::new(LOGINS)?,
            openings: Often::new(OPENINGS)?,
            sent: sent::Sent::new(),
        };
        Ok(Visits {
            state: Mutex::new(state),
        })
    }

    fn held(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for Visits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Visits(..)")
    }
}

impl State {
    /// The visitor, as the tables tell him apart: a person by his account, and everybody else by the network that he comes from.
    fn whom(&mut self, stands: &Stands<'_>, now: LeaderTime) -> [u8; 16] {
        let day = now.as_secs() / DAY;
        if self.day.day != day {
            self.day.day = day;
            random_bytes(&mut self.day.key);
        }
        match person(stands.known) {
            Some(known) => {
                let who = known.who;
                let parts = [&[1][..], who.account.as_bytes(), who.member.as_bytes()];
                short(&self.day.key, &parts)
            }
            None => short(&self.day.key, &[&[2], &stands.from]),
        }
    }

    fn shown_on(&mut self, exporter: &Exporter, now: LeaderTime) -> BTreeSet<PublicLinkId> {
        let links = self.shown.get(exporter.as_bytes(), now);
        links.cloned().unwrap_or_default()
    }
}

/// How often somebody did something lately.
struct Often(MissTable);

impl Often {
    fn new((most, back): (u32, Span)) -> Result<Often, MissError> {
        MissTable::new(MissBudget::new(most, back)?, REMEMBERED).map(Often)
    }

    /// How many seconds he waits before the next one. `None`: he does not have to.
    fn wait(&self, whom: [u8; 16], now: LeaderTime) -> Option<u64> {
        match self.0.admit(BudgetKey::from_bytes(whom), now) {
            MissVerdict::Proceed => None,
            MissVerdict::Retry { after } => Some(after.as_secs()),
        }
    }

    fn one_more(&mut self, whom: [u8; 16], now: LeaderTime) {
        // whether he may go on is asked at his next question
        let _: MissVerdict = self.0.record_miss(BudgetKey::from_bytes(whom), now);
    }
}

/// Things that are remembered for some minutes, at most [`REMEMBERED`] of them. When there are more, the oldest goes.
struct Kept<K, V> {
    lasts: Span,
    of: BTreeMap<K, Entry<V>>,
    /// The same ones in the order in which they came. All last equally long, so they also go in this order.
    order: BTreeMap<u64, K>,
    next: u64,
}

struct Entry<V> {
    number: u64,
    until: Option<LeaderTime>,
    value: V,
}

impl<K: Ord + Clone, V> Kept<K, V> {
    fn new(lasts: Span) -> Kept<K, V> {
        Kept {
            lasts,
            of: BTreeMap::new(),
            order: BTreeMap::new(),
            next: 0,
        }
    }

    fn put(&mut self, key: K, value: V, now: LeaderTime) {
        self.remove(&key);
        while self.of.len() >= REMEMBERED {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.of.remove(&oldest);
        }
        let number = self.next;
        self.next = number.saturating_add(1);
        self.order.insert(number, key.clone());
        let entry = Entry {
            number,
            until: now.checked_add(self.lasts),
            value,
        };
        self.of.insert(key, entry);
    }

    /// `None`: it never was here, or its time is over.
    fn get(&mut self, key: &K, now: LeaderTime) -> Option<&mut V> {
        let over = |entry: &Entry<V>| entry.until.is_none_or(|until| now >= until);
        if self.of.get(key).is_some_and(over) {
            self.remove(key);
        }
        self.of.get_mut(key).map(|entry| &mut entry.value)
    }

    fn take(&mut self, key: &K, now: LeaderTime) -> Option<V> {
        self.get(key, now)?;
        self.remove(key)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        let entry = self.of.remove(key)?;
        self.order.remove(&entry.number);
        Some(entry.value)
    }
}

#[cfg(test)]
#[path = "../registry_visitors_test.rs"]
pub(crate) mod tests;
