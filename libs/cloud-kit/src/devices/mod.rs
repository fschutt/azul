//! This computer as one of the devices of an account on Azlin servers: opening an account, letting a new computer in, signing in, and
//! taking a computer out. `azdrive` and the windows of the apps call the same functions.
//!
//! Example: Anna opens an account on her laptop ([`SignUp`]) and gets a paper with a code. On her second computer the app shows a code and
//! six words ([`Joining`]). The laptop reads the code, Anna sees the same six words on both screens, and the laptop lets the computer in
//! ([`ThisDevice::let_in`]). From then on both open the same drive ([`ThisDevice::drive`]). When the second one is stolen, the laptop takes
//! it out ([`ThisDevice::take_out`]), and the servers answer it with a refusal.
//!
//! What a device signs and what it believes is decided in `azlin_client::enroll` and `azlin_client::signed_in`, and when a credential is
//! renewed in `azlin_session`. This module puts them together with the disk and the network of one computer.
//!
//! | file | what |
//! |---|---|
//! | `folder.rs` | the folder of the account on this computer: whose it is, and where the keys are |
//! | `voice.rs` | how this computer proves on a connection who it is, and gets its next credential |
//! | `sign_up.rs` | a new account, and its first space |
//! | `after_restore.rs` | which restore of the storage a new account names |
//! | `join.rs` | this computer comes into an account |
//! | `way_back.rs` | somebody comes back with the paper or two cards, because no device of hers is left |
//! | `anew.rs` | the key of a person whom a colleague has let in again |
//! | `names.rs` | the names of people, devices and groups |
//! | `new_ways.rs` | a new paper, and cards for three people |
//! | `notice.rs` | what the servers say about the account itself, for example that its paid time ends |
//! | `own_spaces.rs` | which spaces the person has, for a computer that has not heard of all |
//! | `change.rs` | another computer comes in, or goes |
//! | `people.rs` | inviting another person, and sharing a space with her |
//! | `coming.rs` | somebody comes in who was invited |
//! | `keep.rs` | new keys after somebody has gone, and the keys for whoever has come |
//! | `key_round.rs` | all of that for the account and each of its spaces, again and again |
//! | `paying.rs` | paying for a new account, for the next months and for more storage |
//! | `months.rs` | where the orders and the months of an account are kept |
//! | `sign_out.rs` | this computer goes, and deletes its keys |
//! | `taken_out.rs` | somebody else has taken this computer out: it closes, or it erases itself |
//! | `sweep.rs` | going through a folder of a computer that erases itself |
//! | `closed_file.rs` | what existed only on that computer, sealed to its person |
//! | `closed_back.rs` | the person brings it back |
//! | `reads.rs` | the signed lists and the keys of a space, for its drive |
//! | `requests.rs` | what came into the file requests of a space |
//! | `links.rs` | the links of a space, for whoever makes them |
//! | `links_memory.rs` | the same with a storage in memory, for tests |
//! | `link_visit.rs` | opening a link that somebody has sent |
//! | `ask_files.rs` | asking somebody for files: the request, and the link that shows it |
//! | `incoming.rs` | what came in there: keep it or delete it |
//! | `send_back.rs` | sending a file to whoever made a link |
//! | `space_change.rs` | another entry in the list of a space |
//! | `account_order.rs` | an order that can need a passkey or a second person, and what a signed order says |
//! | `with_passkey.rs` | an order that the person confirms with a passkey |
//! | `mail_server.rs` | a mail server that stores a copy of each mail |
//! | `list_place.rs` | in which space AzWorkspace keeps the list of the people and the servers of a company |
//! | `mail_address.rs` | where the mail servers of a team are, for the mail programs of everybody |
//! | `team_note.rs` | what a program leaves for the same program of everybody in the team |
//! | `words.rs` | the six words that both screens show |
//!
//! Every function here waits for the network or the disk, so none is called from the thread of a window.
//!
//! # What does not work yet
//!
//! Without a server a drive does not open, for the lists and the keys of its space are read anew at each start. A space of another account
//! that somebody shares with this person has no drive here. The records of a restored storage are not read here.

mod account_order;
mod after_restore;
mod anew;
mod ask_files;
mod change;
mod closed_back;
mod closed_file;
mod coming;
mod fault;
mod folder;
mod incoming;
mod is_out;
mod join;
mod keep;
mod key_round;
mod link_drive;
mod link_visit;
mod links;
#[cfg(any(test, feature = "testing"))]
pub mod links_memory;
mod list_place;
mod mail_address;
mod mail_server;
mod months;
mod names;
mod new_space;
mod new_ways;
mod notice;
mod own_spaces;
mod paying;
mod people;
mod reads;
mod requests;
mod send_back;
mod sign_out;
mod sign_up;
mod space_change;
mod sweep;
mod taken_out;
mod team_note;
mod this_device;
mod voice;
mod way_back;
mod with_passkey;
mod words;

pub use account_order::{About, AccountOrder, CompanyOpens, ProgramMay};
pub use anew::{FoundKey, HerPaper, MadeKey, StillComes, WhoHasHerKey};
pub use azlin_client::enroll::{
    AskAgain, Cards, Compared, GivenRole, Invitation, InvitationStands, InvitedAs, Needs,
    NewPasskey, NewPasskeyAnswer, NewPasskeyQuestion, NoCards, NoGroupOrder, NoHelp, NoPaper,
    NoPasskey, NotConfirmed, NotOrdered, OldDevices, Paper, Passkey, PasskeyAnswer,
    PasskeyQuestion, Passkeys, PasskeysWait, PersonStands, SeenAnswer, SeenCode, Sooner, Theirs,
    Until, Vouched, Whom,
};
pub use azlin_client::first::{AccountAddress, AzlinText, PersonAddress, StorageAddress, Way};
pub use azlin_client::new_keys::names::{BadName, EntryNames, Name, Names};
pub use azlin_client::proof::{Disk, OrderedBy, Out, What};
pub use azlin_client::signed_in::{RightStands, SharedAs, SharedWith};
pub use azlin_policy::{AdminQuorum, PolicyPatch};
pub use azlin_regbase::PasskeyId;
pub use azlin_requests::{Full, WhyByHand};
pub use azlin_seams::AccountKind;
pub use azlin_session::{AccountNotice, Closed, Ended, Refused, Said};
pub use azlin_teamlog::{EscrowReason, OpName, PolicyScope, Role, Which, Wipe};
pub use azlin_wire::ids::Voucher;
pub use ask_files::{Asked, AskedFor, ItsLink, Most, NotAsked};
pub use change::{FilesThere, Listed, NewKey, TakenOut};
pub use closed_back::BroughtBack;
pub use coming::{CameIn, PersonComing};
pub use fault::{Fault, NotByInvitation, NotByPaper};
pub use folder::{client_folder, connect, here, Account, AccountFolder, Here, Starts};
pub use incoming::{Cleared, Incoming, Kept, NotKept, SentAs, SentFile, Unopened};
pub use is_out::{leaves_if_out, IfOut};
pub use join::{Joining, Shown};
pub use keep::{KeysNow, SpaceKeyNow};
pub use key_round::{KeyClock, KeyRound, KeysLeft, WhyNow};
pub use link_drive::LinkDrive;
pub use link_visit::{Does, LinkVisit, NoFile};
pub use links::{LinkFault, MadeLink, MyLinks, Renewed, Share, SpaceLinks};
pub use list_place::ListPlace;
pub use mail_address::{AddressIs, BadAddress, MailAddress, MailChange, MailDoor, MailSecurity};
pub use mail_server::{MailServer, MailServerStands, RequestIs};
pub use names::Called;
pub use new_ways::{Counts, MadeWays, NewWay, OthersThatWait, WayTexts};
pub use paying::{
    kind_of, EndedOrder, GivenUp, MonthsFor, NeverCounts, NotPaid, OnSale, OrderIs, OrderStands,
    PaidUntil, Paying, PayingParts, SoldBy, Stand, StorageHas, TakesPaper, ToPay, WhyEnded, With,
};
pub use people::{
    AnswerSeen, Colleague, ColleagueStands, Decided, Invited, Invitee, Later, LaterIs, NameIs,
};
pub use requests::{Came, SpaceRequests};
pub use send_back::NotSent;
pub use sign_out::{sign_out, IfClosed, SignedOut, StillOnTheWay};
pub use sign_up::SignUp;
pub use space_change::NotChanged;
pub use taken_out::{closed_files, erasing, taken_out, ClosedHere, Files, FolderHere, TakenOutNow};
pub use this_device::{HowNew, SpaceSeen, ThisDevice};
pub use way_back::{CameBack, ComingBack, PaperNow, Returned, StillHas};
pub use with_passkey::{Answered, Confirming, Step};
pub use words::words;
