//! Files that come back, and whether files are whole: `object_restore`, `restore_as_of` and `object_verify`.
//!
//! ```text
//!  Bob deletes a pack on Friday          it is hidden, and nobody can read it
//!  Anna's laptop needs it on Monday      object_restore: it is there again, and the log of orders says who brought it back
//!
//!  a virus changed every file, and nobody has a device any more
//!    the operator signs "the files of Thursday", with the key that signs the map     restore_as_of
//! ```
//!
//! A deleted file stays for at least 14 days, or for as long as the space keeps its history. After that it is gone, here and in every copy that
//! this server can reach.

use azlin_chain::{
    verify_record, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreSig, RestoreTrust,
};
use azlin_proto::placement::names::MapKeyId;
use azlin_proto::placement::sign::MapTrust;
use azlin_registry::dispatch::sync::{
    GivenOrder, NoSync, OrderDone, OrderSays, OrderWay, RestoreAsOf as SetBack, SyncCmd, SyncReply,
};
use azlin_seams::{Hash48, VerifyError};
use azlin_wire::bad::Bad;
use azlin_wire::head::Header;
use azlin_wire::ids::ObjectName;
use azlin_wire::values::{List, WhyNotKnown};
use azlin_wire::verbs::{
    Healths, ObjectHealth, ObjectRestore, ObjectRestoreAnswer, ObjectVerify, ObjectVerifyAnswer,
    ObjectVerifyBody, Record, RestoreAsOf, SignedRestore,
};
use futures::stream::{self, StreamExt};

use super::allowed::orders::other_reply;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::limit::End;
use super::reply::{self, Reply};
use super::store::Store;

impl Asked for ObjectRestore {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for ObjectVerify {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for RestoreAsOf {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

// ---- object_restore ----

/// Brings hidden objects back. The registry knows who may do it, and which of them are gone for good.
pub(super) async fn object_restore<S: Store>(
    allowed: Allowed<S, may::Change>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: Record = reply::read(body, Record::MOST).await?;
    let order = SyncCmd::Order(GivenOrder {
        account: allowed.account(),
        space: allowed.space(),
        way: OrderWay::Back,
        record,
    });
    match allowed.order(order).await? {
        SyncReply::Ordered(OrderDone {
            again,
            says: OrderSays::Returned(returns),
        }) => Reply::document(ObjectRestoreAnswer { again }, "what came back", &returns),
        other => Err(other_reply(&other)),
    }
}

// ---- restore_as_of ----

/// The keys that sign the map at a moment.
struct MapKeys {
    keys: MapTrust,
    now: i64,
}

impl MapKeys {
    /// The names of those that count now.
    fn names(&self) -> Vec<Hash48> {
        let count = |gen| self.keys.accepts(gen, self.now);
        let pins = self.keys.trusted().iter().filter(|pin| count(pin.gen));
        pins.map(|pin| Hash48::from_bytes(*pin.key.map_key_id().bytes()))
            .collect()
    }

    fn signed(&self, record: &RestoreRecord, by: &RestoreSig) -> Result<(), RestoreRefusal> {
        let key = MapKeyId::from_bytes(*by.key.as_bytes());
        let bytes = record.signed_bytes();
        let checked = self.keys.check_restore(&key, &bytes, &by.sig, self.now);
        checked.map_err(|why| {
            log::warn!(target: "azlin::native", "azlin/1: somebody brought the record of a restore that does not count: {why}");
            RestoreRefusal::BadSignature(VerifyError::BadSignature)
        })
    }
}

/// Every signature has to count, and not only one of them. A record keeps its signatures, and each device takes the first one that it can check.
impl RestoreTrust for MapKeys {
    fn check(&self, record: &RestoreRecord) -> Result<(), RestoreRefusal> {
        if record.signatures.is_empty() {
            return Err(RestoreRefusal::Unsigned);
        }
        let mut signatures = record.signatures.iter();
        signatures.try_for_each(|by| self.signed(record, by))
    }
}

/// Sets the files of a space back to those of a former head, by the word of the operator. Or it takes one more signature for a restore that is known.
///
/// The signatures are looked at here first, so a forged paper costs the group no order.
pub(super) async fn restore_as_of<S: Store>(
    allowed: Allowed<S, may::Service>,
    ask: RestoreAsOf,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: SignedRestore = reply::read(body, SignedRestore::MOST).await?;
    let now = i64::try_from(allowed.free().now().as_secs()).map_err(|_| Refused::NotReadable)?;
    let keys = MapKeys {
        keys: allowed.free().map_keys(),
        now,
    };
    if let Err(why) = verify_record(&RestoreNotice::from(record.clone()), &keys) {
        log::warn!(target: "azlin::native", "azlin/1: the record of a restore is not taken: {why}");
        return Err(Refused::Bad(Bad::NotAllowed { field: "signed" }));
    }
    let space = ask.space;
    let account = allowed.look(move |rows| rows.space_owner(&space)).await?;
    // One of an erased account is no space any more.
    let account = account
        .and_then(azlin_registry::erase_rows::Owner::account)
        .ok_or(Refused::from(NoSync::NoSpace))?;
    let order = SyncCmd::RestoreAsOf(SetBack {
        account,
        ask,
        record,
        keys: keys.names(),
    });
    match allowed.order(order).await? {
        SyncReply::Restored(answer) => Reply::header(answer),
        other => Err(other_reply(&other)),
    }
}

// ---- object_verify ----

/// How many objects are looked at in the same moment. For each of them every server that has a piece is asked.
const AT_A_TIME: usize = 16;

/// Says for each object whether all of its pieces are there. What cannot be found out in the time that a client waits is "not known", and the client
/// asks for these again. A server that does not answer makes no object a lost one.
pub(super) async fn object_verify<S: Store>(
    allowed: Allowed<S, may::Read>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    let ObjectVerifyBody { names } = reply::read(body, ObjectVerifyBody::MOST).await?;
    // half of the time: the whole answer has to be out before the client gives up
    let end = End::after(allowed.rules().answer / 2);
    let healths = stream::iter(names.as_slice())
        .map(|name| end.or(NO_ANSWER, health(&allowed, name)))
        .buffered(AT_A_TIME)
        .collect::<Vec<ObjectHealth>>()
        .await;
    let outcomes = List::new(healths).ok_or(Refused::NotReadable)?;
    let healths = Healths { outcomes };
    Reply::document(ObjectVerifyAnswer {}, "how objects are", &healths)
}

const NO_ANSWER: ObjectHealth = ObjectHealth::NotKnown {
    why: WhyNotKnown::NoAnswer,
};

async fn health<S: Store>(allowed: &Allowed<S, may::Read>, name: &ObjectName) -> ObjectHealth {
    match allowed
        .row(name, "looking whether an object is whole")
        .await
    {
        Ok(Some(found)) => allowed.health(&found).await,
        Ok(None) => ObjectHealth::NotThere,
        Err(why) => {
            log::info!(target: "azlin::native", "azlin/1: nobody can say now how an object is: {why:?}");
            NO_ANSWER
        }
    }
}
