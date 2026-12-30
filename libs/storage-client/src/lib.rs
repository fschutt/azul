//! The client of an Azlin storage.
//!
//! An app gives it sealed packs and hears when they are safe; it asks for the newest state of a
//! space and hears what that means for the work on this device. Everything between the two is done
//! here: which server is asked, whether it is the right one, what is asked again after a fault, and
//! where an upload goes on after a crash.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use azlin_client::{Account, Client, ClientSettings, HeadStep, History, NotDone, Uploads};
//! # async fn example<H: History>(
//! #     settings: ClientSettings,
//! #     account: Arc<dyn Account>,
//! #     space: azlin_seams::SpaceId,
//! #     pack: azlin_content::pack::SealedPack,
//! #     history: H,
//! # ) -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::start(settings).await?;
//! client.sign_in(account);
//! client.store(space, pack).await?;
//! match client.look(space, None, &history).await? {
//!     HeadStep::Forward { theirs } => println!("take entry {}", theirs.entry().entry().number()),
//!     HeadStep::Merge { .. } => println!("both have gone on"),
//!     step => println!("{step:?}"),
//! }
//! client.stop().await;
//! # Ok(())
//! # }
//! ```
//!
//! # What holds for every caller
//!
//! - **Nothing leaves the device before the server has proved its key**: no name, no credential, no
//!   question. Somebody else at the same address learns that a device has called.
//! - **Only sealed things go out.** [`Client::store`] takes a sealed pack, and no call takes bytes.
//! - **A lost answer is not a second commit.** After a fault the client first finds out what the
//!   storage has.
//! - **What one server says is no proof.** It comes as [`Claimed`], which can be shown and which can
//!   decide what is asked next. What deletes something takes a type that was checked: [`Stored`] and
//!   [`Unneeded`].
//! - **A head is a hint where to look, never a fact.** The entry behind it is signed, and it is
//!   checked here with [`azlin_space_log`]. A head without the work of this device in its history is merged and never taken.
//! - **What this device has accepted, it does not forget.** An older state is refused, also after a
//!   restart, until a signed notice says that the storage was restored from a copy.
//! - **All settings come from the caller**, in one value at the start. The crate reads no
//!   environment and no settings file, and it has no global state.
//!
//! # The parts
//!
//! | part | what it does |
//! |---|---|
//! | `client` | start, stop, and the way of one question |
//! | `link`, `pool`, `tls` | one connection with its proof, all connections, the encryption |
//! | `nodes`, `chart` | which servers there are, from the signed map |
//! | [`first`] | the way from an `azlin://` text to a client, and the question to the person before it |
//! | `repeat` | what is asked again, where and when |
//! | `uploads`, `journal` | a pack on its way, and the note that survives a crash |
//! | `objects`, `unneeded` | reading, listing, deleting, and what may be deleted |
//! | `stored` | when a pack is safe, and the proof of it for somebody else |
//! | `calls` | the two signed logs, the keys, the logs in a space, the devices, file requests, links: one question each |
//! | `changes` | what changes in the spaces of this device, told by a server |
//! | `watch` | follows the changes for a program: the place on the disk, the next try, and the end when somebody was taken out |
//! | `visit` | the connection of somebody who opens a link |
//! | `signs` | asks all day whether the servers are there; what a program shows about it |
//! | `ends`, [`proof`] | the signed entries behind "you have no right any more": what a server has sent, and the check of it |
//! | `clock`, `group`, `never` | the time and other words that the metadata group has signed, and whether a space is really empty |
//! | `question`, `rows` | when a person is asked before files go, and what a changed file does on this disk |
//! | `heads`, `head`, `memory` | the newest state of a space, and what this device knows of it |
//! | `teller` | which server tells a caller something, and the ones that he doubts |
//! | `restored` | the signed notice that the storage was set back to a copy |
//! | [`enroll`] | opening an account, letting a device in and taking one out |
//! | [`signed_in`] | who is in the team, who may do what in a space, and the keys that open it |
//! | [`new_keys`] | the next key of a space when one is due, and the newest one for people who do not have it yet |
//! | `testkit` | with the feature `testkit`: a storage made up for the tests of a program |
//! | `disk`, `tasks`, `turns` | small files, the tasks of this client, one after the other |

#![forbid(unsafe_code)]

mod account;
mod calls;
mod changes;
mod chart;
mod client;
mod clock;
mod disk;
mod ends;
pub mod enroll;
mod fault;
pub mod first;
mod group;
mod head;
mod heads;
mod journal;
mod link;
mod memory;
mod never;
pub mod new_keys;
mod node;
mod nodes;
mod objects;
mod pool;
pub mod proof;
mod question;
mod repeat;
mod restored;
mod rows;
mod settings;
pub mod signed_in;
mod signs;
mod stored;
mod tasks;
mod teller;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
mod tls;
mod turns;
mod unneeded;
mod uploads;
mod visit;
mod watch;

pub use account::{Account, HelloNeeds, Holder, Introduction, NoCredential};
pub use azlin_cluster_map::open::{Anchors, Refused as NoMap, Seen};
pub use azlin_regbase::ClientVersion;
pub use azlin_sync_node::Served;
pub use azlin_wire::{
    claimed::Claimed,
    ids::{DeskSalt, Named},
    limits::NODE_ORDER_FILE_MOST,
    verbs::{
        EntitlementTaken, Health, MayLose, OrderDesk, Others, OwnSpace, Pieces, Platform, SpaceIs,
        UnmanagedSpace, WhyNever,
    },
};
pub use calls::{
    AddsToSpace, Assertion, Beside, Handed, LeftNote, LinkPage, LogPart, OlderHeads, Prices,
    Renewal, Renewed, SpaceEnds, SpacePart, Spaces, TeamPart, WhoIsThere, WrapsLeft,
};
pub use changes::{Changes, Differing, Places, Reads, Told};
pub use chart::Seller;
pub use client::{Client, NoStart};
pub use clock::{ComputerClock, NoTime, Now};
pub use disk::Trouble;
pub use ends::EndOf;
pub use fault::{Lost, NoLink, NotDone};
pub use group::NoGroupKey;
pub use head::{
    Base, Common, HeadStep, History, Moved, NewHead, NotReady, Ours, Refusal, Survivor, Theirs,
    Unsure,
};
pub use memory::BadHead;
pub use never::NoWord;
pub use node::{NodeAt, NodeId};
pub use objects::{Found, Page, Part};
pub use question::{
    losses, question, Change, Files, Question, Recently, Since, Unreadable, ALL_FROM, AT_ONCE,
    A_DAY, FEW, MANY_AT_ONCE, UNREADABLE_FROM,
};
pub use restored::NoNotice;
pub use rows::{on_this_disk, Compared, Done, First, Todo, Where};
pub use settings::{BadLimit, ClientSettings, Limits};
pub use signs::{Board, Boards, Listener, Looked, Share, Sign, Standing};
pub use stored::{NotProved, Stored, TooFewReceipts, PAPER_MOST};
pub use teller::Teller;
pub use tls::NoTls;
pub use unneeded::{DeleteOrder, Instead, OtherOrder, StillNeeded, Unneeded};
pub use uploads::{Committed, Resumed, Step, Uploads};
pub use visit::{AsksOnAVisit, Visitor, VisitsAs};
pub use watch::{Following, Heard, Out};
