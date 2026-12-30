//! The first contact with a storage: from one line of text to a client that knows whom it asks.
//!
//! ```text
//! azlin://203.0.113.7:12611/<key of the server>?map=<name of the root key>
//! ```
//!
//! | step | what the app has | what has left this device |
//! |---|---|---|
//! | [`AzlinText::read`] | the address and the root key, or why the text is refused | not a byte |
//! | [`begin`] | a [`Stranger`], or the client when this device was here before | not a byte |
//! | [`Stranger::meet`] | [`Met`]: who runs the storage, by a list that the root key vouches for | that somebody asks, without a name |
//! | the person says yes | | |
//! | [`Stranger::accept`] | the [`Client`]; only this one can sign in | |
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use azlin_client::{first::{begin, AzlinText, Begun, Way}, Account, Client, ClientSettings};
//! # async fn example(
//! #     pasted: &str,
//! #     settings: ClientSettings,
//! #     account: Arc<dyn Account>,
//! #     is_right: fn(&str, &str) -> bool,
//! # ) -> Result<Option<Client>, Box<dyn std::error::Error>> {
//! let AzlinText::Storage(address) = AzlinText::read(pasted)? else {
//!     return Ok(None); // for another part of the app: a meeting, an invitation
//! };
//! let Way { anchors, nodes } = Way::by_text(&address);
//! let client = match begin(ClientSettings { anchors, nodes, ..settings }).await? {
//!     Begun::Known(client) => client,
//!     Begun::Stranger(stranger) => {
//!         let met = stranger.meet().await?;
//!         if !is_right(met.operator(), &met.fingerprint()) {
//!             stranger.stop().await;
//!             return Ok(None);
//!         }
//!         stranger.accept(met).await?
//!     }
//! };
//! client.sign_in(account);
//! # Ok(Some(client))
//! # }
//! ```
//!
//! # What holds
//!
//! - **A server under another root key gets nothing.** The list of the servers is checked before a [`Client`] exists that could sign in.
//!   Example: an answer from the DNS was changed, or somebody sent a text that leads to his own server under our root key. That
//!   server has a good key of its own and answers well, and all it learns is that somebody asked.
//! - **The root key never comes from the DNS** ([`Way::by_records`]). It stands in the text, in an invitation, or in the program.
//! - **The text is only the beginning.** The list names other servers, and it stays on this device. The server of the text can be
//!   gone at the next start.
//! - **The list on this device is not believed either.** It is checked at every start like one that a server sent.

mod contact;
mod pick;
mod way;

pub use azlin_cluster_map::address::{
    fingerprint, AccountAddress, AccountNumber, App, AppText, AzlinText, InvitationSecret,
    InvitedAddress, NotRead, PersonAddress, PersonInvitation, SeedRecord, StorageAddress,
};
pub use contact::{begin, Begun, Met, NotAccepted, Stranger};
pub use pick::{Contact, Done, Event, Fault, Picker, Question, Step, Work};
pub use way::{look_up, NoRecords, Way};
