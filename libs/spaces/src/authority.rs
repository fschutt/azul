//! Which orders of a member list ask for a person, and when an order counts (planning/architecture.md section
//! 7.5 "Notice and hold").
//!
//! A program that runs on Anna's computer while she makes coffee can sign with the key of the computer. It
//! cannot give a finger, a face or a PIN. So a person is a passkey of her signed list, over the hash of this
//! one entry.
//!
//! | order | asks for |
//! |---|---|
//! | `space_grant` as manager, to somebody of another account, to whoever has a secret, or to an app that deletes without a limit | [`Person::PersonOrDay`], when it gives something that the grantee did not have |
//! | `keep_set` with a shorter history, a lock that gets weaker, and every compliance lock | [`Person::PersonAndWait`], 48 hours |
//! | everything else: each order that takes something away, a normal grant, a new key, a file request, `stop` | [`Person::Never`] |
//!
//! **An order that two administrators have to sign asks for both of them.** Example: nobody manages "Plans" any
//! more, and Anna and Eve name Bob. With the passkeys of both he is the manager at once. With that of Anna alone
//! he is not: a program on Eve's laptop can have signed beside her. Then the order comes without a passkey and
//! waits.
//!
//! **Who may stop an order that waits.** Every manager, each device of whoever signed it, and the owners and
//! administrators of the account.
//!
//! **A list without a server of ours** ([`StampsBy::Signer`]) knows no true time, because the device that
//! signs an entry writes the time into it. There nobody waits, and nobody has to have managed for seven days.

use azlin_known::Read;
use azlin_seams::{mutant, Span, Stamp, UnixTime};

use crate::admit::{AccountView, PersonSays, SpaceRefusal, StampsBy};
use crate::keep::{Keep, LockRule};
use crate::ops::{GrantTo, SpaceOp, SpaceOpName};
use crate::places::gives_more;
use crate::proposal::SpaceEntry;
use crate::role::SpaceRole;
use crate::state::SpaceState;

/// How long an order waits that gives a lot, when no passkey signed it.
const WITHOUT_A_PERSON: Span = Span::hours(24);

/// How long an order waits that cannot be taken back.
const BEFORE_SOMETHING_FINAL: Span = Span::hours(48);

/// For so long a new manager takes the role from nobody who had it before him.
pub(crate) const NEW_MANAGER: Span = Span::days(7);

/// Whether an order asks for a person. The log of a team has more cases (`azlin-teamlog`); a member list needs
/// these three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Person {
    /// Nobody is asked, and the order counts at once.
    Never,
    /// At once with a passkey. Without one after 24 hours, and until then it can be stopped. With one that is not
    /// hers, or that signed another entry, the order is refused. So is one that two people had to sign, with the
    /// passkey of one.
    PersonOrDay,
    /// A passkey, and then this wait. Without a passkey the order is refused.
    PersonAndWait(Span),
}

/// What an order needs, and from when it counts then.
///
/// Implements planning/architecture.md section 7.5 ("Notice and hold").
///
/// Caller: `takes`; the screens of the apps that give an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// It counts at once.
    AtOnce,
    /// With a passkey of whoever signs it counts at once, or with the passkeys of all when several have to sign.
    /// Without them it waits until this time, and until then it can be stopped.
    PasskeyOrWait {
        /// The end of the wait.
        until: Stamp,
    },
    /// Without a passkey the servers refuse it. With one it waits until this time.
    PasskeyAndWait {
        /// The end of the wait.
        until: Stamp,
    },
}

/// What an order needs that the servers take at `now`. A program asks this before anybody signs, and shows it.
///
/// Example: Anna wants to keep old versions for 30 days and no longer for a year. Before she touches the key her
/// screen says: "This needs your passkey, and it counts from Thursday, 14:00."
///
/// Whether whoever signs may give the order at all says [`crate::admit`].
///
/// # Errors
///
/// [`SpaceRefusal::TeamLogUnreadable`]: how long the account keeps old versions is not known.
///
/// Implements planning/architecture.md section 7.5 ("Notice and hold").
///
/// Caller: the client, for every order of a member list.
pub fn takes(
    state: &SpaceState,
    account: &dyn AccountView,
    op: &SpaceOp,
    now: Stamp,
) -> Result<Takes, SpaceRefusal> {
    let until = |wait: Span| end_of(wait, account, now);
    Ok(match person_for(state, account, op)? {
        Person::Never => Takes::AtOnce,
        Person::PersonOrDay => Takes::PasskeyOrWait {
            until: until(WITHOUT_A_PERSON),
        },
        Person::PersonAndWait(wait) => Takes::PasskeyAndWait { until: until(wait) },
    })
}

/// When a wait is over that begins at `now`.
fn end_of(wait: Span, account: &dyn AccountView, now: Stamp) -> Stamp {
    match account.stamps_by() {
        StampsBy::Leader => UnixTime::from_secs(now.as_secs().saturating_add(wait.as_secs())),
        StampsBy::Signer => now,
    }
}

/// What this order asks for in this state.
pub(crate) fn person_for(
    state: &SpaceState,
    account: &dyn AccountView,
    op: &SpaceOp,
) -> Result<Person, SpaceRefusal> {
    if mutant!("spaces_person_never_asked") {
        return Ok(Person::Never);
    }
    match op {
        SpaceOp::Grant {
            to,
            role,
            cap_bytes,
            payer: _,
        } => {
            let is_far_reaching = match to {
                GrantTo::Guest { .. } | GrantTo::ClearingApp(_) => true,
                // Anybody can pass a secret on, so it reaches at least as far as a guest. Example: a program on Anna's
                // computer gives a stranger the folder for good, and no name of his stands in the list.
                GrantTo::Capability(_) if !mutant!("spaces_capability_counts_at_once") => true,
                GrantTo::Member(_) | GrantTo::Group(_) | GrantTo::Capability(_) => {
                    role.word() == SpaceRole::Manager
                }
            };
            let before = state.grant(&to.grantee());
            if is_far_reaching && gives_more(before, to, *role, *cap_bytes) {
                Ok(Person::PersonOrDay)
            } else {
                Ok(Person::Never)
            }
        }
        SpaceOp::Keep(keep) => {
            if loses_something(state, account, *keep)? {
                Ok(Person::PersonAndWait(BEFORE_SOMETHING_FINAL))
            } else {
                Ok(Person::Never)
            }
        }
        SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => Ok(Person::Never),
    }
}

/// Whether something goes for good by this order: old versions that would still be there, a lock that protects
/// what is there, or the freedom to delete under a compliance lock.
fn loses_something(
    state: &SpaceState,
    account: &dyn AccountView,
    keep: Keep,
) -> Result<bool, SpaceRefusal> {
    let Some(core) = state.core.as_ref() else {
        return Ok(true);
    };
    match keep {
        Keep::History { days } => {
            let now = match core.history_days {
                Some(days) => days,
                None => match account.history_days() {
                    Read::Known(days) => days,
                    // Without a rule nobody can say that the new number is longer.
                    Read::NotThere => return Ok(true),
                    Read::NotKnown(_) => return Err(SpaceRefusal::TeamLogUnreadable),
                },
            };
            Ok(days < now)
        }
        Keep::NewObjects { rule } => Ok(match rule {
            LockRule::Compliance { .. } => true,
            LockRule::None | LockRule::Governance { .. } => rule < core.new_objects,
        }),
    }
}

/// From which time on an entry counts that the leader stamps with `now`: this time, or a later one when it
/// has to wait. `says` is whether those who signed it said yes with a passkey. Only an order for which that
/// matters asks it.
pub(crate) fn counts_from(
    person: Person,
    account: &dyn AccountView,
    (entry, says): (
        &SpaceEntry,
        impl FnOnce() -> Result<PersonSays, SpaceRefusal>,
    ),
    now: Stamp,
) -> Result<Stamp, SpaceRefusal> {
    let after = |wait: Span| end_of(wait, account, now);
    let op: SpaceOpName = entry.text.op.name();
    match person {
        Person::Never => Ok(now),
        Person::PersonOrDay => match says()? {
            PersonSays::Yes => Ok(now),
            // A guest may not see the list of her passkeys. He sees that one lies beside the entry, and for him that
            // is a yes. So no entry with a wrong one, or with too few, comes into the list: he would count it at once,
            // and everybody else a day later or never.
            PersonSays::No | PersonSays::HasNone
                if !entry.passkeys.is_empty() && !mutant!("spaces_wrong_passkey_waits") =>
            {
                Err(SpaceRefusal::NeedsAPasskey { op })
            }
            PersonSays::No | PersonSays::HasNone => Ok(after(WITHOUT_A_PERSON)),
            PersonSays::NotKnown => Err(SpaceRefusal::PasskeysNotKnown),
        },
        Person::PersonAndWait(wait) => match says()? {
            PersonSays::Yes => Ok(after(wait)),
            PersonSays::No | PersonSays::HasNone => Err(SpaceRefusal::NeedsAPasskey { op }),
            PersonSays::NotKnown => Err(SpaceRefusal::PasskeysNotKnown),
        },
    }
}
