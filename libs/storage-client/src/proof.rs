//! Whether a server may say "you have no right any more": the signed entries that prove it.
//!
//! [`Client::shown_end`] is what a server has sent, and here it is checked. The check itself is in `azlin-guest-proof`, the same one that the
//! storage makes before it sends something. From this device it needs the lists that were read before, and the map: that names the key that vouches for
//! the one that signed the proof.
//!
//! | what came | what the device does |
//! |---|---|
//! | the word alone, or entries that do not show it ([`NotShown`]) | it closes and keeps everything |
//! | [`Out`] with [`Disk::Keep`], or [`OutOfSpace`] | the same, and it says who ordered it |
//! | [`Out`] with [`Disk::EraseInADay`] | it writes down [`Out::entry`] and the time of its own clock, and looks again a day later |
//! | [`Out`] with [`Disk::Erase`] | it deletes the files |
//! | [`Out`] with [`What::Member`] or [`What::Account`] | it closes and keeps everything, and it says who ordered it |
//! | [`Out`] with [`What::Suspended`] | the same, with every key: that can be taken back, so it asks again when it starts the next time |
//!
//! Files are deleted only by an order about this one device that says so. An administrator of one group or somebody of the helpdesk can lock people
//! out, and the entries do not show whether that member was one of theirs. So nothing is ever deleted because of that.
//!
//! Example: somebody has broken into a server and says "you are out, delete everything" to each computer of a company. He has no entry that an
//! administrator has signed, so every computer closes, keeps its files, and asks another server.

use azlin_chain::{
    Document, DocumentRefusal, DocumentVerifier, Proven, Signed, SpaceHead, TeamHead,
};
pub use azlin_guest_proof::{Disk, MadeBy, Me, NoProof, OrderedBy, Out, OutOfSpace, What};
use azlin_guest_proof::{Heads, OwnList, OwnLog, Reader, WhoIsWrong};
use azlin_regbase::{document_verifier, RequestId};
use azlin_seams::{AccountId, SpaceId};
use azlin_spaces::Grantee;
use azlin_teamlog::TeamState;
use azlin_wire::{
    values::{CertificateBytes, Setting},
    verbs::RightProof,
};

use crate::{
    client::Client,
    clock::Now,
    ends::EndOf,
    fault::NotDone,
    group::GroupKey,
    never::NoWord,
    signed_in::{BadList, MemberList, TeamLog},
    teller::Teller,
};

/// Why this device does not go by what a server says about a right. It closes, keeps everything, and asks again.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotShown {
    /// No server has sent a signed entry. A server alone could say this to anybody.
    #[error("no server has shown a signed entry for it")]
    OnlyAWord,
    /// The storage could not be asked, or its signature cannot be checked now.
    #[error("{0}")]
    Asked(NotDone),
    /// The entries do not show it.
    #[error("{0}")]
    Entries(NoProof),
    /// The lists that this device has read before do not say how the team is now.
    #[error("{0}")]
    OwnList(BadList),
}

impl NotShown {
    /// Whether a server has lied, by what this device can tell. The person has to hear of that.
    #[must_use]
    pub fn is_alarm(&self) -> bool {
        match self {
            NotShown::Entries(why) => match why.who_is_wrong() {
                WhoIsWrong::TheStorage => true,
                WhoIsWrong::AskAgain => false,
            },
            NotShown::OwnList(why) => why.is_alarm(),
            NotShown::OnlyAWord | NotShown::Asked(_) => false,
        }
    }
}

impl From<NotDone> for NotShown {
    fn from(why: NotDone) -> NotShown {
        NotShown::Asked(why)
    }
}

impl From<NoWord> for NotShown {
    fn from(why: NoWord) -> NotShown {
        NotShown::Asked(NotDone::NoWord(why))
    }
}

impl From<NoProof> for NotShown {
    fn from(why: NoProof) -> NotShown {
        NotShown::Entries(why)
    }
}

impl Client {
    /// Whether this device is out of the account, and who ordered that: the check of `shown_end(EndOf::Account)`. `log` is what this device has read
    /// of the team log. It can be empty, and then the entries alone have to show it.
    ///
    /// Nothing is asked of a server, because none answers a device that is out. It is asked before [`Client::sign_out`], which forgets the entries.
    ///
    /// # Errors
    ///
    /// [`NotShown`].
    pub async fn was_taken_out(&self, me: Me, log: &TeamLog) -> Result<Out, NotShown> {
        let proof = self.shown_end(EndOf::Account);
        let proof = proof.ok_or(NotShown::OnlyAWord)?.to_check();
        let (log, certificate) = (log.clone(), proof.certificate.clone());
        self.with_the_key(log.account(), certificate, move |key| {
            out_of_the_account(key, &me, &proof, &log)
        })
        .await
    }

    /// Whether every right that `me` had in the space has ended, and who ended the last one: the check of `shown_end(EndOf::Space(..))`. `list` is what
    /// this device has read of the member list.
    ///
    /// Somebody can have let him in again since then. So the device closes the space, and it asks the person before it deletes the last copy of
    /// something.
    ///
    /// # Errors
    ///
    /// [`NotShown`]. Also when this device has never read the list: then it has no files of the space.
    pub async fn was_taken_out_of(
        &self,
        me: Grantee,
        log: &TeamLog,
        list: &MemberList,
    ) -> Result<OutOfSpace, NotShown> {
        let proof = self.shown_end(EndOf::Space(list.space()));
        let proof = proof.ok_or(NotShown::OnlyAWord)?.to_check();
        let now = self.time().await?.ok();
        let (log, list) = (log.clone(), list.clone());
        let certificate = proof.certificate.clone();
        self.with_the_key(log.account(), certificate, move |key| {
            out_of_a_space(key, now, &me, &proof, (&log, &list))
        })
        .await
    }

    /// Asks who has made a file request and with which key, and checks it. Whoever sends files seals them to this key.
    ///
    /// Example: Bob may send his invoice to a request of another department. He cannot read the list of its space. So the storage shows him the entry of
    /// Carl, who made the request, and the entries that let Carl manage the space.
    ///
    /// `account` is the one that has the space. `log` is its team log, when this device may read that.
    ///
    /// The number of a space proves nothing about its list. So the program keeps [`MadeBy::first_entry`] with the address of the request, and another one
    /// in a later answer is an alarm.
    ///
    /// When the entries of one server do not show it, another one is asked. Example: the disk of server 2 came back from a copy of Friday, and it does
    /// not know yet that Carl manages the space. The next server does.
    ///
    /// # Errors
    ///
    /// [`NotShown`]. Then nothing is sent. When one of the servers has lied, it is that ([`NotShown::is_alarm`]).
    pub async fn checked_request(
        &self,
        account: AccountId,
        of: (SpaceId, RequestId),
        log: Option<&TeamLog>,
    ) -> Result<MadeBy, NotShown> {
        let mut teller = Teller::default();
        let mut alarm = None;
        loop {
            let why = match self.request_by(account, of, log, &mut teller).await {
                Ok(made) => return Ok(made),
                Err(why) => why,
            };
            let asks_another = match &why {
                NotShown::Entries(_) => teller.goes_to_another(),
                NotShown::Asked(why) => teller.asks_another(why),
                NotShown::OnlyAWord | NotShown::OwnList(_) => false,
            };
            if why.is_alarm() && alarm.is_none() {
                alarm = Some(why.clone());
            }
            if !asks_another {
                return Err(alarm.unwrap_or(why));
            }
        }
    }

    /// The answer of one server, checked.
    async fn request_by(
        &self,
        account: AccountId,
        (space, request): (SpaceId, RequestId),
        log: Option<&TeamLog>,
        teller: &mut Teller,
    ) -> Result<MadeBy, NotShown> {
        let proof = self.who_made_request_by(space, request, teller);
        let proof = proof.await?.to_check();
        let now = self.time().await?.ok();
        let log = log.filter(|log| log.account() == account).cloned();
        let certificate = proof.certificate.clone();
        self.with_the_key(account, certificate, move |key| {
            let heads = heads(key, now, (account, space), &proof)?;
            let signatures = document_verifier();
            let team = log.as_ref().map(|log| (log, log.at(heads.team.signed)));
            let reader = Reader {
                account,
                signatures: &signatures,
                own: team.as_ref().and_then(|(log, team)| own(log, team)),
                list: None,
                passkeys: None,
            };
            Ok(reader.who_made(space, &request, &proof, &heads)?)
        })
        .await
    }

    /// Runs a check on a thread that may take its time, with the key that the certificate names. It has to be one of the group that signs for `account`.
    async fn with_the_key<T: Send + 'static>(
        &self,
        account: AccountId,
        certificate: CertificateBytes,
        check: impl FnOnce(&GroupKey) -> Result<T, NotShown> + Send + 'static,
    ) -> Result<T, NotShown> {
        let key = self.key_of_a_proof(account, certificate);
        let checking = self
            .tasks
            .blocking(move || check(&key().map_err(NoWord::NoKey)?));
        checking.await.map_err(|_| NotDone::Stopped)?
    }
}

fn out_of_the_account(
    key: &GroupKey,
    me: &Me,
    proof: &RightProof,
    log: &TeamLog,
) -> Result<Out, NotShown> {
    let account = log.account();
    let head = team_head(key, account, proof)?;
    let signatures = document_verifier();
    let team = log.at(head.signed);
    let reader = Reader {
        account,
        signatures: &signatures,
        own: own(log, &team),
        list: None,
        passkeys: log.passkeys(),
    };
    Ok(reader.out_of_the_account(me, proof, head)?)
}

fn out_of_a_space(
    key: &GroupKey,
    now: Option<Now>,
    me: &Grantee,
    proof: &RightProof,
    (log, list): (&TeamLog, &MemberList),
) -> Result<OutOfSpace, NotShown> {
    let (account, space) = (log.account(), list.space());
    let heads = heads(key, now, (account, space), proof)?;
    let signatures = document_verifier();
    let (team, list, _) = list
        .both_at(log, heads.team.signed)
        .map_err(NotShown::OwnList)?;
    let reader = Reader {
        account,
        signatures: &signatures,
        own: own(log, &team),
        list: Some(OwnList {
            space: list.state(),
            log: &list,
        }),
        passkeys: None,
    };
    Ok(reader.out_of_a_space(space, me, proof, &heads)?)
}

/// The team log as the check compares with it. `None`: this device has read nothing of it.
fn own<'a>(log: &'a TeamLog, team: &'a TeamState) -> Option<OwnLog<'a>> {
    let (_, signed) = log.place().zip(log.signed())?;
    Some(OwnLog { team, log, signed })
}

/// Both heads, signed by the group a moment ago.
fn heads<'a>(
    key: &GroupKey,
    now: Option<Now>,
    (account, space): (AccountId, SpaceId),
    proof: &'a RightProof,
) -> Result<Heads<'a>, NoWord> {
    let team = team_head(key, account, proof)?;
    let Setting::Is(list) = &proof.space_head else {
        return Err(NoWord::NotSigned);
    };
    let list: Proven<'a, SpaceHead> =
        by_the_group(key, list, |head, by| head.check(account, space, by))?;
    // The clock of another group says nothing about the age of what this one has signed.
    let now = now.filter(|now| now.group() == key.group());
    let now = now.ok_or(NoWord::NoTime)?;
    Ok(Heads {
        team: now.fresh(team).map_err(NoWord::NotFresh)?,
        space: now.fresh(list).map_err(NoWord::NotFresh)?,
    })
}

fn team_head<'a>(
    key: &GroupKey,
    account: AccountId,
    proof: &'a RightProof,
) -> Result<Proven<'a, TeamHead>, NoWord> {
    by_the_group(key, &proof.team_head, |head, by| head.check(account, by))
}

fn by_the_group<'a, T: Document>(
    key: &GroupKey,
    head: &'a Signed<T>,
    check: impl FnOnce(&'a Signed<T>, DocumentVerifier<'_>) -> Result<Proven<'a, T>, DocumentRefusal>,
) -> Result<Proven<'a, T>, NoWord> {
    if !key.is_named_by(head) {
        return Err(NoWord::OtherKey);
    }
    key.checks(|by| check(head, by)).map_err(NoWord::Refused)
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod tests;
