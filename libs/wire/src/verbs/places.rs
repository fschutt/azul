//! The values that come up in many messages: a place in a signed list, an object by its name and its hash, "it is there already", and who signed.
//!
//! `Place`, `RecordPlace`, `Named`, `Again`, `Way`, `PasskeyProof` and `Cosigner` belong to `azlin_regbase`, because the signed entries name them too.
//! This crate writes their bytes and keeps the names.

use azlin_content::PackName;
use azlin_regbase::{DeviceId, MemberId};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::{
    ids::{LogName, ObjectName, RecordNumber},
    values::{PasskeyDocument, PasskeyId, PasskeySignature, Signatures},
};

header! {
    /// A place in the team log or in the list of the members of a space. The number alone would not do: a server can show two people two lists
    /// with one number, and with the hash they notice it.
    #[derive(Copy)]
    Place {
        1 must seq: ChainSeq,
        /// The hash of the entry at this place.
        2 must hash: Hash48,
        /// The newest restore of the metadata that the author of this place knew. After a fire the numbers can come a second time.
        3 must restores: RestoreEpoch,
    }
}

header! {
    /// A place in a log of records.
    #[derive(Copy)]
    RecordPlace {
        1 must number: RecordNumber,
        /// The hash over the running hash before this record and the text of this record. So it names every record up to here.
        2 must running: Hash48,
    }
}

header! {
    /// An object by its name and its hash. An object never changes, so another hash under the same name is not the one that somebody meant.
    Named {
        1 must name: ObjectName,
        2 must hash: PackName,
    }
}

impl Named {
    /// Whether no name stands twice and all are in order, so there is one way to write the list.
    pub(crate) fn rise(named: &[Named], field: &'static str) -> Result<(), crate::bad::Bad> {
        if named.is_sorted_by(|one, next| one.name < next.name) {
            Ok(())
        } else {
            Err(crate::bad::Bad::NotAllowed { field })
        }
    }
}

words! {
    /// Whether a write happened with this question or before. Every write may be sent again: the second time nothing happens, and the answer has
    /// the same values.
    ///
    /// Example: Anna makes a link in the train and the answer gets lost. Her phone asks again and hears `Already`, and there is one link.
    Again {
        1 Now,
        2 Already,
    }
}

words! {
    /// By which way a person comes back into his account when all his devices are gone.
    Way {
        /// The code that he printed.
        1 Code,
        /// Two of the people whom he chose.
        2 Contacts,
    }
}

header! {
    /// A passkey says yes: what the browser or the phone signed, as `azlin_webauthn` checks it.
    PasskeyProof {
        /// Which one, by its id in the signed list of the person's passkeys.
        1 must passkey: PasskeyId,
        2 must client_data: PasskeyDocument,
        3 must authenticator_data: PasskeyDocument,
        4 must signature: PasskeySignature,
    }
}

choice! {
    /// Who signs beside the author.
    #[derive(Copy)]
    CosignedBy {
        1 Device { device: DeviceId },
        /// A way back of this person.
        2 Recovery { member: MemberId, way: Way },
    }
}

header! {
    /// The signature of somebody else under the same bytes, where an entry needs more than one.
    Cosigner {
        1 must by: CosignedBy,
        2 must signatures: Signatures,
    }
}

choice! {
    /// Which log of a space.
    #[derive(Copy, PartialOrd, Ord, Hash)]
    WhichLog {
        1 Named { log: LogName },
        /// The log of the orders: what was deleted, brought back, locked and held, each with a signature.
        2 Orders,
    }
}

words! {
    /// How many servers can be lost at this moment without losing the data.
    MayLose {
        1 NoServer,
        2 OneServer,
        3 TwoServers,
        4 ThreeServers,
    }
}

choice! {
    /// Where the pieces of an object are. The server tells it, and it is no proof: the receipts are. Of several parts the worst one counts.
    ///
    /// Example: three servers, one is away. A pack is written to the two others and confirmed, `NotHome { may_lose: NoServer }`. A program that
    /// wants to be careful keeps its own copy until a later question answers `Home`.
    #[derive(Copy)]
    Pieces {
        /// All of them lie where the map puts them.
        1 Home { may_lose: MayLose },
        /// The last ones are still being sent, or a server is away.
        2 NotHome { may_lose: MayLose },
    }
}
