//! What an account has paid for, and who belongs to it: `entitlement_put`, `member_get`. The team log itself is in [`crate::verbs::chain`].

use azlin_chain::{Signed, TeamHead};
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{DeviceId, MemberId, SpaceId, UserGroupId};
use azlin_seams::Hash48;

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    ids::EntitlementNumber,
    limits::{DOCUMENT_MOST, PROOF_ENTRIES_MOST, PROOF_MOST, PROOF_ROWS_MOST, TREE_PATH_MOST},
    question::{Answer, Ask},
    values::{List, Setting, TeamStateRow, TreePlace, TreeRows},
    verbs::chain::TeamEntry,
};

// ---- entitlement_put ----

header! {
    /// Brings what the payment service signed: the seats, the bytes and the time that an account has paid for. The body is an entitlement of
    /// `azlin_creds`. It names the account, and its signature decides, so it does not matter who brings it.
    EntitlementPut {}
}

choice! {
    #[derive(Copy)]
    EntitlementTaken {
        1 Now { number: EntitlementNumber },
        /// The account has this one already.
        2 Already,
        /// The account has a newer one, and that stays.
        3 Older { newest: EntitlementNumber },
        /// There is another one with the same number. Nobody can say which is right, so the first one stays. It is a fault of the payment service.
        4 AnotherWithThisNumber,
        /// The paper is good, and the account will never get what it says. Whoever brings it again hears the same, so the payment service puts it aside
        /// and tells its operator, who may have to give money back.
        ///
        /// A paper whose first day has not begun by the clock of the server is refused with `bad_request`, and it is brought again.
        5 Never { why: WhyNever },
    }
}

words! {
    /// Why a good paper never counts for an account.
    WhyNever {
        /// The account was erased, and no paper brings it back.
        1 Erased,
        /// The account is of a larger kind already. A business does not become a team by a payment.
        2 SmallerKind,
        /// It is an invitation, and its last day is over.
        3 Over,
    }
}

header! {
    EntitlementPutAnswer {
        1 must outcome: EntitlementTaken,
    }
}

impl Ask for EntitlementPut {
    const VERB: Verb = Verb::EntitlementPut;
    type Answer = EntitlementPutAnswer;

    fn right(&self) -> Right {
        Right::Service
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(DOCUMENT_MOST as u64)
    }
}

impl Answer for EntitlementPutAnswer {}

// ---- member_get ----

choice! {
    /// About whom.
    #[derive(Copy)]
    WhoIs {
        1 Device { device: DeviceId },
        2 Member { member: MemberId },
        /// Is he in this group now, or in a group below it?
        3 InGroup { member: MemberId, group: UserGroupId },
    }
}

header! {
    /// Asks whether somebody belongs to the account now, with a proof. Example: a guest of a space has to know whether the device that signed a file still
    /// belongs to its owner. He may not read the team log of the other account.
    MemberGet {
        /// The space over which a guest asks. He may ask only about people who have a right there. `Unset` for a member of the account.
        1 must space: Setting<SpaceId>,
        2 must who: WhoIs,
    }
}

header! {
    /// The body is a [`MemberProof`]. A server that cannot read the team log says `lagging` or `retry_after`, and never "no".
    MemberGetAnswer {
        1 must head: Signed<TeamHead>,
    }
}

header! {
    /// One row of the tree over the account, and its way to the root in `TeamHead`.
    ProvenRow {
        1 must row: TeamStateRow,
        2 must place: TreePlace,
        /// The hashes beside the way from the row to the root, beginning at the row.
        3 must path: List<Hash48, 0, TREE_PATH_MOST>,
    }
}

header! {
    /// The two rows between which the one that was asked for would stand. They are neighbours, so there is none.
    Neighbours {
        /// `Unset` when it would be the first one.
        1 must before: Setting<ProvenRow>,
        /// `Unset` when it would be the last one.
        2 must after: Setting<ProvenRow>,
    }
}

header! {
    /// The body of the answer to `member_get`. Whoever reads it computes the root and compares it with the signed one. Only then it says something.
    MemberProof {
        /// The entries that made the rows what they are, for whoever may not read the team log.
        1 must entries: List<TeamEntry, 0, PROOF_ENTRIES_MOST>,
        /// How many rows the tree has. It is not signed and proves nothing. The sides of the ways come from it, so two rows that are neighbours under
        /// one number are neighbours in the signed tree, and the same holds for the first and the last row. Nobody shows or remembers this number.
        2 must size: TreeRows,
        /// The rows that are there: the device, its member, the groups on the way.
        3 must rows: List<ProvenRow, 0, PROOF_ROWS_MOST>,
        /// For somebody who is not there.
        4 must neighbours: Setting<Neighbours>,
    }
}

impl Body for MemberProof {
    fn check(&self) -> Result<(), Bad> {
        let (size, rows) = (self.size.get(), self.rows.as_slice());
        let inside = |row: &ProvenRow| row.place.get() < size;
        if !rows.is_sorted_by(|one, next| one.place < next.place) || !rows.iter().all(inside) {
            return Err(Bad::NotAllowed { field: "rows" });
        }
        let beside = match &self.neighbours {
            Setting::Unset => {
                return if rows.is_empty() {
                    Err(Bad::Missing { field: "rows" })
                } else {
                    Ok(())
                }
            }
            Setting::Is(Neighbours { before, after }) => match (before, after) {
                // Every account has a row, the one of whoever made it.
                (Setting::Unset, Setting::Unset) => false,
                (Setting::Unset, Setting::Is(first)) => first.place.get() == 0 && inside(first),
                (Setting::Is(last), Setting::Unset) => {
                    last.place.get().checked_add(1) == Some(size)
                }
                (Setting::Is(one), Setting::Is(next)) => {
                    one.place.get().checked_add(1) == Some(next.place.get()) && inside(next)
                }
            },
        };
        if beside {
            Ok(())
        } else {
            Err(Bad::NotAllowed {
                field: "neighbours",
            })
        }
    }
}

impl Ask for MemberGet {
    const VERB: Verb = Verb::MemberGet;
    type Answer = MemberGetAnswer;

    fn right(&self) -> Right {
        match self.space {
            Setting::Unset => Right::Member,
            Setting::Is(_) => Right::Read,
        }
    }
}

impl Answer for MemberGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(PROOF_MOST)
    }
}
