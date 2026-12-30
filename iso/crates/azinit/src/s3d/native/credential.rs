//! Whether a credential holds: who signed it, whether its time is over, and whether whoever shows it is the one
//! it was made for. `libs/creds` decides all of that in one call; this file brings it what it needs and says what
//! its answer means.
//!
//! Which identity keys vouch for a credential comes from the signed map and stands in no file of the server. An
//! identity key says who certified the key of the credential, and that is not enough: a server that was taken out
//! remembers the identity key and can certify a key of its own. So the registry is asked whether the group has this
//! key under this number, and whether it counts ([`Store::key_standing`]).
//!
//! | what the rows say of the key | what the client hears |
//! |---|---|
//! | it is the one of the group, and counts | he is in |
//! | it has ended, or was taken back | the credential has ended: the device asks for a new one |
//! | the group has another key with this number | no credential, and the operator is told |
//! | this server has not read of it yet | it reads as far as the leader first |
//! | the leader has no such key either | no credential, and the operator is told |
//! | the leader too has it as one that signs nothing yet | another server can say it |
//! | they cannot be read, or this server has no numbers | another server can say it |

use std::cell::Cell;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_creds::{verify_credential_bytes, AccountGroups, CredError, Shown, VerifiedCredential};
use azlin_creds::{VerifierNow, VerifyRules};
use azlin_known::Read;
use azlin_regbase::{
    AccountId, AnchorSet, AnchorsFrom, BoundError, Exporter, HardwareSignature, HelloProof,
    KeyEpoch, MetaGroupId, SetError, SignatureSet, SignerPublic,
};
use azlin_registry::check::SignedWith;
use azlin_registry::keys::KeyStanding;
use azlin_wire::verbs::{Hardware, HelloBody, Proof};
use tokio::sync::{Mutex, Semaphore};

use super::allowed::Free;
use super::answer::Refused;
use super::between::Link;
use super::names::Bucket;
use super::store::Store;
use crate::s3d::control::Looked;

/// How many credentials are checked at the same time. One takes a processor a few milliseconds, and a
/// stranger can ask for it with bytes that he made up.
const AT_A_TIME: usize = 4;
/// How many may wait for their turn. Whoever comes after them goes to another node.
const WAITING: usize = 512;
/// How many ask the leader, or wait until they may. Each of them holds a place of the door meanwhile, and a stranger
/// makes up an identity key in no time.
const AT_THE_LEADER: usize = 64;
/// How long somebody waits until it is his turn to ask the leader.
const FOR_HIS_TURN: Duration = Duration::from_secs(3);

/// Checks credentials.
#[derive(Debug)]
pub struct Judge {
    turns: Arc<Semaphore>,
    line: Semaphore,
    /// Who reads on because of a credential.
    reads_on: Looks,
}

/// What this server may not have read yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotRead {
    /// The account, in the control database.
    Account,
    /// The identity key, in the signed map. Anybody can make one up.
    Identity,
    /// The key with this number, in the registry. An identity key that counts vouches for it.
    Key(KeyEpoch),
    /// That the group signs with this key. In the registry it waits for its turn.
    Use(KeyEpoch),
}

impl Judge {
    #[must_use]
    pub fn new() -> Judge {
        Judge {
            turns: Arc::new(Semaphore::new(AT_A_TIME)),
            line: Semaphore::new(WAITING),
            reads_on: Looks::new(),
        }
    }

    /// The credential, when it holds and the one who shows it has its key.
    ///
    /// Example: Bob made his account a moment ago, and the group has a new credential key since this morning. A server
    /// that was away since yesterday has read neither. It looks for each of the two once, and then lets him in.
    ///
    /// # Errors
    /// It does not, or this node cannot tell now.
    pub async fn check<S: Store>(
        &self,
        store: &Free<S>,
        link: &Link,
        shown: HelloBody,
    ) -> Result<VerifiedCredential, Refused> {
        let _place = self.line.try_acquire().map_err(|_| Refused::Busy)?;
        let shown = Arc::new(shown);
        let (mut accounts, mut keys) = (None, None);
        loop {
            let what = match self.once(store, link, &shown).await? {
                Verdict::Holds(credential) => return Ok(credential),
                Verdict::Refused(why) => return Err(why),
                Verdict::NobodyKnows(what) => what,
            };
            let looked = match what {
                NotRead::Account => &mut accounts,
                NotRead::Identity | NotRead::Key(_) | NotRead::Use(_) => &mut keys,
            };
            match *looked {
                None => {
                    *looked = Some(match what {
                        NotRead::Account => store.look_again().await,
                        NotRead::Identity | NotRead::Key(_) | NotRead::Use(_) => {
                            self.read_on(store).await
                        }
                    });
                }
                Some(Looked::Answered) => return Err(after_a_look(what)),
                // another node may know it, and whoever was asked may answer again in a moment
                Some(Looked::NoAnswer) => return Err(Refused::Busy),
            }
        }
    }

    /// Reads as far as the leader has read.
    async fn read_on<S: Store>(&self, store: &Free<S>) -> Looked {
        let asks = async {
            match store.catch_up().await {
                Ok(()) => Looked::Answered,
                Err(why) => {
                    log::info!(target: "azlin::native", "azlin/1: this server has not read of the key of a credential, and reads no further now: {why}");
                    Looked::NoAnswer
                }
            }
        };
        self.reads_on.look(asks).await
    }

    async fn once<S: Store>(
        &self,
        store: &Free<S>,
        link: &Link,
        shown: &Arc<HelloBody>,
    ) -> Result<Verdict, Refused> {
        let turn = Arc::clone(&self.turns).acquire_owned().await;
        let turn = turn.map_err(|_| Refused::Busy)?;
        let anchors = match store.identity_keys().await {
            Read::Known(anchors) => anchors,
            Read::NotThere | Read::NotKnown(_) => return Err(Refused::NotReadable),
        };
        if anchors.from == AnchorsFrom::NoMap {
            return Err(Refused::NoMap);
        }
        let (own, shown) = (store.clone(), Arc::clone(shown));
        let exporter = Exporter::from_bytes(link.exporter);
        // four signatures, two of them with ML-DSA-87: too long for a thread that serves connections
        let judged = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            judge(&own, &anchors, &exporter, &shown)
        });
        let judged = judged.await.map_err(|broken| {
            log::error!(target: "azlin::native", "azlin/1: the check of a credential broke off: {broken}");
            Refused::NotReadable
        })?;
        match judged {
            Verdict::Holds(credential) => Ok(by_the_rows(store, credential).await),
            other @ (Verdict::Refused(_) | Verdict::NobodyKnows(_)) => Ok(other),
        }
    }
}

impl Default for Judge {
    fn default() -> Judge {
        Judge::new()
    }
}

/// What somebody hears of whom this server knows no more after it has read as far as the leader.
fn after_a_look(what: NotRead) -> Refused {
    match what {
        NotRead::Account | NotRead::Identity => {
            log::info!(target: "azlin::native", "azlin/1: a credential was refused: nobody knows its {what:?}");
            Refused::NotProven
        }
        // The rows have a key before it signs its first credential. So the group did not make this one.
        NotRead::Key(number) => {
            crate::event!(
                log::Level::Error,
                "group_keys",
                "somebody has shown a credential of a key that the group does not have: an identity key vouches for it as number {}. Unless the registry was set back to an earlier day, somebody makes credentials with that identity key: sign a map with a new one",
                number.get()
            );
            Refused::NotProven
        }
        // A new leader may not have read its own newest rows yet, and another server has. "Not proven" would make the
        // device throw its newest credential away.
        NotRead::Use(number) => {
            log::info!(target: "azlin::native", "azlin/1: a credential was refused: its key {} signs nothing yet", number.get());
            Refused::Busy
        }
    }
}

/// Who asks the leader now. One at a time, and all who wait go by one answer: a stranger who comes without a break, each
/// time with an identity key that he made up, costs the leader one question at a time and keeps nobody else out.
///
/// Whoever comes in the middle of a look does not go by it, because the leader may have answered before the key was there
/// for which he comes. He goes by the next one, and either he begins it himself or somebody who waited beside him.
#[derive(Debug)]
struct Looks {
    line: Semaphore,
    /// How many have begun.
    begun: AtomicU64,
    /// The last one that came to its end. Whoever holds this looks.
    last: Mutex<Look>,
}

#[derive(Debug)]
struct Look {
    /// The first one has 1.
    number: u64,
    looked: Looked,
}

impl Looks {
    fn new() -> Looks {
        Looks {
            line: Semaphore::new(AT_THE_LEADER),
            begun: AtomicU64::new(0),
            last: Mutex::new(Look {
                number: 0,
                looked: Looked::NoAnswer,
            }),
        }
    }

    /// What came of a look that began after this was asked: of `asks`, or of the same question of somebody else.
    async fn look(&self, asks: impl Future<Output = Looked>) -> Looked {
        let Ok(_place) = self.line.try_acquire() else {
            return Looked::NoAnswer;
        };
        let before = self.begun.load(Ordering::SeqCst);
        let turn = tokio::time::timeout(FOR_HIS_TURN, self.last.lock());
        let Ok(mut last) = turn.await else {
            return Looked::NoAnswer;
        };
        if last.number > before {
            return last.looked;
        }
        let number = self.begun.fetch_add(1, Ordering::SeqCst) + 1;
        // Whoever hangs up in the middle leaves the last one as it was, and somebody else begins another.
        let looked = asks.await;
        *last = Look { number, looked };
        looked
    }
}

/// What came of one check.
enum Verdict {
    Holds(VerifiedCredential),
    Refused(Refused),
    /// It is signed as it should be, as far as this node can tell, and it has no such account or no such key.
    NobodyKnows(NotRead),
}

/// Whether the metadata group uses the key that has signed this credential. Its signatures were checked before.
async fn by_the_rows<S: Store>(store: &Free<S>, credential: VerifiedCredential) -> Verdict {
    let signed = SignedWith {
        group: credential.group(),
        epoch: credential.key_epoch(),
    };
    let standing = match store.key_standing(signed, credential.signer()).await {
        Read::Known(standing) => standing,
        // that says nothing about the credential
        Read::NotThere | Read::NotKnown(_) => return Verdict::Refused(Refused::NotReadable),
    };
    let number = signed.epoch.get();
    match standing {
        KeyStanding::Good => Verdict::Holds(credential),
        // the leader gives out credentials of a new key in the second in which it counts
        KeyStanding::Unknown => Verdict::NobodyKnows(NotRead::Key(signed.epoch)),
        KeyStanding::NotInUse => Verdict::NobodyKnows(NotRead::Use(signed.epoch)),
        KeyStanding::Ended | KeyStanding::Revoked => Verdict::Refused(Refused::Expired),
        // both speak of this server
        KeyStanding::RowsBehind => {
            log::warn!(target: "azlin::native", "azlin/1: by the registry key {number} of the group counts, and this server remembers that it is over");
            Verdict::Refused(Refused::Busy)
        }
        KeyStanding::NoNumbers(why) => {
            log::warn!(target: "azlin::native", "azlin/1: nobody gets in here: {why}");
            Verdict::Refused(Refused::Busy)
        }
        KeyStanding::AnotherKey => {
            crate::event!(
                log::Level::Error,
                "group_keys",
                "somebody has shown a credential of a key that is not the group's: an identity key vouches for it as number {number}, and the group has another key with this number. Whoever has that identity key makes credentials: sign a map with a new one"
            );
            Verdict::Refused(Refused::NotProven)
        }
    }
}

fn judge<S: Store>(
    store: &Free<S>,
    anchors: &AnchorSet,
    exporter: &Exporter,
    shown: &HelloBody,
) -> Verdict {
    let proof = match proof_of(&shown.proof) {
        Ok(proof) => proof,
        Err(why) => {
            log::info!(target: "azlin::native", "azlin/1: a proof was refused: {why}");
            return Verdict::Refused(Refused::NotProven);
        }
    };
    let groups = Accounts {
        store,
        asked: Cell::new(Asked::Answered),
    };
    let checked = verify_credential_bytes(
        shown.credential.as_bytes(),
        &Shown {
            exporter,
            proof: proof.as_ref(),
        },
        anchors,
        &groups,
        VerifierNow::trusted(store.now()),
        &VerifyRules::DEFAULT,
    );
    match (checked, groups.asked.get()) {
        (Ok(credential), _) => Verdict::Holds(credential),
        (Err(CredError::UnknownAccount), Asked::Answered) => Verdict::NobodyKnows(NotRead::Account),
        (Err(CredError::UnknownAccount), Asked::NoAnswer) => Verdict::Refused(Refused::NotReadable),
        // the newest map may name it, and the registry of the leader has that map
        (Err(CredError::UnknownIdentity), _) => Verdict::NobodyKnows(NotRead::Identity),
        (Err(why), _) => Verdict::Refused(refusal(why)),
    }
}

/// What a client hears of an error. The log gets the rest, once for each connection: a stranger is counted by
/// the door, so he cannot fill it.
fn refusal(why: CredError) -> Refused {
    match why {
        CredError::Expired => Refused::Expired,
        // that may be the clock of this node, and another one has a better one
        CredError::ClockUntrusted | CredError::NotYetValid => {
            log::warn!(target: "azlin::native", "azlin/1: {why}: is the clock of this node right?");
            Refused::Busy
        }
        CredError::GroupMismatch => {
            log::error!(target: "azlin::native", "azlin/1: {why}");
            Refused::NotProven
        }
        CredError::Malformed
        | CredError::LifetimeTooLong
        | CredError::CertMalformed
        | CredError::CertMismatch
        | CredError::CertWindow
        | CredError::UnknownIdentity
        | CredError::IdentityWindow
        | CredError::BadCert
        | CredError::BadSignature
        | CredError::UnknownAccount
        | CredError::Proof(_)
        | CredError::UnknownScope => {
            log::info!(target: "azlin::native", "azlin/1: a credential was refused: {why}");
            Refused::NotProven
        }
    }
}

/// Whether the control database could be asked about an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Answered,
    NoAnswer,
}

/// The accounts that this node knows. All of them are on its one metadata group.
struct Accounts<'a, S: Store> {
    store: &'a Free<S>,
    /// "I could not look" must not become "there is none".
    asked: Cell<Asked>,
}

impl<S: Store> AccountGroups for Accounts<'_, S> {
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId> {
        match self.store.account(&Bucket::of(account)) {
            Read::Known(_) => Some(MetaGroupId::FIRST),
            Read::NotThere => None,
            Read::NotKnown(_) => {
                self.asked.set(Asked::NoAnswer);
                None
            }
        }
    }
}

/// The proof that came with a credential, as `libs/creds` takes it.
fn proof_of(proof: &Proof) -> Result<Option<HelloProof>, NoProof> {
    let (public, signatures, hardware) = match proof {
        Proof::None => return Ok(None),
        Proof::Key { public, signatures } => (public, signatures, None),
        Proof::KeyAndHardware {
            public,
            signatures,
            hardware: Hardware::P256 { signature },
        } => {
            let signature = HardwareSignature::from_bytes(*signature.as_bytes());
            (public, signatures, Some(signature))
        }
    };
    Ok(Some(HelloProof {
        public: SignerPublic::from_bytes(public.as_bytes()).map_err(NoProof::Key)?,
        signature: SignatureSet::from_bytes(signatures.as_bytes()).map_err(NoProof::Signatures)?,
        hardware,
    }))
}

/// Why bytes are no proof. It is for the log: the client hears the same for all of them.
#[derive(Debug, thiserror::Error)]
enum NoProof {
    #[error("its key: {0}")]
    Key(BoundError),
    #[error("its signatures: {0}")]
    Signatures(SetError),
}

#[cfg(test)]
#[path = "credential_test.rs"]
mod tests;
