//! Opening a document with others: the keys of this device come from the keyring, which may ask the person and is
//! never read on the window's thread.

use std::{
    path::PathBuf,
    sync::{
        mpsc::{channel, Receiver},
        Arc,
    },
};

use azlin_together::{invite::Invite, Document, Folder, Setup};
use azul::widgets::RichTextDoc;
use azul_storage::keyring::KeyringStore;

use crate::{
    doc::LiveDoc,
    home::{device, Home},
    live::{Live, Relay},
};

/// How the document is opened.
#[derive(Clone)]
pub enum How {
    /// It lies on this device.
    Home(Home),
    /// Somebody sent a link.
    Link(Invite),
}

/// What a program says to open one.
pub struct Wish {
    pub how: How,
    /// The folder of this device for this document: its own copy, which no other device reads.
    pub own: PathBuf,
    /// What tells this document from others in the keyring.
    pub id: String,
    pub name: String,
    pub relay: Relay,
    /// The document as the program has it already.
    pub doc: Option<RichTextDoc>,
}

/// A document that is being opened.
pub struct Starting {
    wish: Option<Wish>,
    keys: Receiver<Result<([u8; 32], [u8; 16]), String>>,
}

impl std::fmt::Debug for Starting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Starting")
    }
}

/// The number of the document a link leads to, as text: the same link opens the same document again.
#[must_use]
pub fn id_of(invite: &Invite) -> Option<String> {
    Document::id_of_link(&invite.secret).ok().map(|id| id.iter().map(|b| format!("{b:02x}")).collect())
}

impl Starting {
    /// Begins.
    #[must_use]
    pub fn new(wish: Wish, keyring: Arc<dyn KeyringStore>) -> Starting {
        let (tell, keys) = channel();
        let id = wish.id.clone();
        let failed = tell.clone();
        let thread = std::thread::Builder::new().name(String::from("together-keys")).spawn(move || {
            let _ = tell.send(device(keyring.as_ref(), &id));
        });
        if let Err(e) = thread {
            let _ = failed.send(Err(e.to_string()));
        }
        Starting { wish: Some(wish), keys }
    }

    /// The document, when the keys are there; `None`: not yet.
    pub fn look(&mut self) -> Option<Result<LiveDoc, String>> {
        let keys = self.keys.try_recv().ok()?;
        let wish = self.wish.take()?;
        Some(keys.and_then(|(key, guest)| {
            let files = Folder::new(&wish.own.join("own")).map_err(|e| e.to_string())?;
            let setup = match wish.how {
                How::Home(home) => home.setup(),
                How::Link(invite) => Setup::Invited { secret: invite.secret, places: invite.places, guest },
            };
            let live = Live::open(setup, &wish.name, Box::new(files), key, wish.relay)?;
            Ok(LiveDoc::new(live, wish.doc))
        }))
    }
}
