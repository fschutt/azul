//! Whether a credential holds: who signed it, whether its time is over, and whether whoever shows it is the one
//! it was made for. `libs/creds` decides all of that in one call; this file brings it what it needs and says what
//! its answer means.

use std::cell::Cell;
use std::sync::Arc;

use azlin_creds::{verify_credential_bytes, AccountGroups, CredError, Shown, VerifiedCredential};
use azlin_creds::{VerifierNow, VerifyRules};
use azlin_known::Read;
use azlin_proto::node_toml::{AnchorKey, AnchorsToml, IdentityAnchor, KeyAnchor};
use azlin_proto::units::UnixSecs;
use azlin_regbase::{
    AccountId, AnchorSet, AnchorsFrom, BoundError, Exporter, HardwareSignature, HelloProof,
    KeyWindow, LeaderTime, MetaGroupId, SetError, SignatureSet, SignerPublic,
};
use azlin_wire::verbs::{Hardware, HelloBody, Proof};
use tokio::sync::Semaphore;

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

/// Why the keys in node.toml are no keys.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoAnchors {
    #[error("[native.anchors]: key {number} of `{list}`: {why}")]
    Key {
        list: &'static str,
        /// Counted from 1.
        number: usize,
        why: BoundError,
    },
    #[error("[native.anchors]: {0}")]
    TooMany(BoundError),
}

/// Checks credentials.
#[derive(Debug)]
pub struct Judge {
    anchors: Arc<AnchorSet>,
    turns: Arc<Semaphore>,
    line: Semaphore,
}

impl Judge {
    /// # Errors
    /// A key that is none. The node does not start with it: every device would be refused, and nothing
    /// would say why.
    pub fn new(anchors: &AnchorsToml) -> Result<Judge, NoAnchors> {
        let anchors = AnchorSet {
            payments: windows("payments", &anchors.payments)?,
            operator: windows("operator", &anchors.operator)?,
            identity: identities(&anchors.identity)?,
            // they stand in node.toml
            from: AnchorsFrom::NoMap,
        };
        anchors.check().map_err(NoAnchors::TooMany)?;
        if anchors.identity.is_empty() {
            log::warn!(target: "azlin::native", "[native.anchors] has no key under `identity`: the door for azlin/1 refuses every credential");
        }
        Ok(Judge {
            anchors: Arc::new(anchors),
            turns: Arc::new(Semaphore::new(AT_A_TIME)),
            line: Semaphore::new(WAITING),
        })
    }

    /// The credential, when it holds and the one who shows it has its key.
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
        match self.once(store, link, &shown).await? {
            Verdict::Holds(credential) => Ok(credential),
            Verdict::Refused(why) => Err(why),
            // an account that was made a moment ago is not in the copy of this node yet
            Verdict::NobodyKnowsIt => {
                let looked = store.look_again().await;
                match (self.once(store, link, &shown).await?, looked) {
                    (Verdict::Holds(credential), _) => Ok(credential),
                    (Verdict::Refused(why), _) => Err(why),
                    (Verdict::NobodyKnowsIt, Looked::Answered) => Err(Refused::NotProven),
                    // another node may know it, and the control database may answer again in a moment
                    (Verdict::NobodyKnowsIt, Looked::NoAnswer) => Err(Refused::Busy),
                }
            }
        }
    }

    async fn once<S: Store>(
        &self,
        store: &Free<S>,
        link: &Link,
        shown: &Arc<HelloBody>,
    ) -> Result<Verdict, Refused> {
        let turn = Arc::clone(&self.turns).acquire_owned().await;
        let turn = turn.map_err(|_| Refused::Busy)?;
        let (anchors, store) = (Arc::clone(&self.anchors), store.clone());
        let (shown, exporter) = (Arc::clone(shown), Exporter::from_bytes(link.exporter));
        // four signatures, two of them with ML-DSA-87: too long for a thread that serves connections
        let judged = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            judge(&store, &anchors, &exporter, &shown)
        });
        judged.await.map_err(|broken| {
            log::error!(target: "azlin::native", "azlin/1: the check of a credential broke off: {broken}");
            Refused::NotReadable
        })
    }
}

/// What came of one check.
enum Verdict {
    Holds(VerifiedCredential),
    Refused(Refused),
    /// It is signed as it should be, and this node has no such account.
    NobodyKnowsIt,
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
        (Err(CredError::UnknownAccount), Asked::Answered) => Verdict::NobodyKnowsIt,
        (Err(CredError::UnknownAccount), Asked::NoAnswer) => Verdict::Refused(Refused::NotReadable),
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

fn windows(list: &'static str, keys: &[KeyAnchor]) -> Result<Vec<KeyWindow>, NoAnchors> {
    let keys = keys.iter().enumerate();
    keys.map(|(at, anchor)| window(list, at, &anchor.key, anchor.from, anchor.until))
        .collect()
}

fn identities(keys: &[IdentityAnchor]) -> Result<Vec<(MetaGroupId, KeyWindow)>, NoAnchors> {
    let keys = keys.iter().enumerate();
    keys.map(|(at, anchor)| {
        let window = window("identity", at, &anchor.key, anchor.from, anchor.until)?;
        Ok((MetaGroupId::new(anchor.group), window))
    })
    .collect()
}

fn window(
    list: &'static str,
    index: usize,
    key: &AnchorKey,
    from: UnixSecs,
    until: Option<UnixSecs>,
) -> Result<KeyWindow, NoAnchors> {
    let public = SignerPublic::from_bytes(key.raw()).map_err(|why| NoAnchors::Key {
        list,
        number: index.saturating_add(1),
        why,
    })?;
    Ok(KeyWindow {
        public,
        not_before: seconds(from),
        not_after: until.map(seconds),
        revoked_from: None,
    })
}

/// A time before 1970 is the beginning of time.
fn seconds(time: UnixSecs) -> LeaderTime {
    LeaderTime::from_secs(u64::try_from(time.get()).unwrap_or(0))
}

#[cfg(test)]
#[path = "credential_test.rs"]
mod tests;
