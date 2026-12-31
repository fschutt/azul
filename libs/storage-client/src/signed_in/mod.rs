//! What a device that is signed in knows of its account: who is in the team, who may do what in a space, and the keys
//! that open it.
//!
//! Everything here is worked out on this device. A server hands out signed entries and sealed keys, and each entry is
//! checked again as the servers checked it when it came in ([`TeamLog::take`], [`MemberList::take`]).
//!
//! Example: somebody has broken into a server. He cannot write "Eve is a manager" into the member list of a space, for
//! no device of a manager signs that. What he can do is to show an old list, in which the stolen phone still counts. So
//! this device keeps the last signed head that it has ever seen of each list ([`Remembered`]), and a list that ends before
//! that place is an alarm ([`BadList::EndsBefore`]). So is a new entry with a time from before that head.
//!
//! | part | what it does |
//! |---|---|
//! | `team` | the team log, entry by entry, and the team as it was at an earlier time |
//! | `space` | the member list of a space, each entry judged by the team of its own time |
//! | `view` | what the rules of a space ask about the team |
//! | `others` | the people of other accounts in a space, each shown by the servers with a proof |
//! | `keys` | the keys of a space, opened, each compared with the signed list |
//! | `new_space` | the first entry and the first key of a space |
//! | [`orders`] | stops an order that waits, and says how long old versions stay, who reads them, and which file request ends |
//! | `new_manager` | gives a space a manager that has lost its last one, with the signatures of several administrators |
//! | `share` | who gets into a space, and who goes out of it |
//! | `with_passkey` | a person confirms such an order with a passkey |
//! | `after_restore` | what a restore of the storage has left of the two lists |
//! | `read` | the way to the servers |

mod after_restore;
mod bad;
mod keys;
mod new_manager;
mod new_space;
pub mod orders;
mod others;
mod read;
mod share;
mod space;
mod team;
mod view;
mod with_passkey;

pub use bad::{BadList, List, WhyNot};
pub(crate) use keys::keys_of_person;
pub use keys::{NoSpaceKey, OpensWith, SpaceKeys};
pub use new_manager::{names_manager, NewManager, NotNamed, SentManager};
pub use new_space::{NewSpace, NoSpace};
pub use read::{
    read_guest_keys, read_guests, read_how_far, read_keys, read_person, read_space, read_team,
    NotRead, Remembered,
};
pub use share::{shared, RightChange, RightStands, SharedAs, SharedWith};
pub use space::{MemberList, Who};
pub use team::TeamLog;
pub use with_passkey::{Confirmed, RightToConfirm};
