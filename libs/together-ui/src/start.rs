//! Opening a document with others: the keys of this device come from the keyring, which may ask the person and is
//! never read on the window's thread.

use std::{
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver},
        Arc,
    },
};

use azlin_together::{invite::Invite, Document, Folder, Setup};
use azul::widgets::RichTextDoc;
use azul_storage::keyring::KeyringStore;

use crate::{
    doc::{Left, LiveDoc},
    home::{device, Home},
    live::{Live, Relay},
    rich::from_node,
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The number of the document a link leads to, as text: the same link opens the same document again.
#[must_use]
pub fn id_of(invite: &Invite) -> Option<String> {
    Document::id_of_link(&invite.secret).ok().map(|id| hex(&id))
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
            // Each link is another person to the others, with steps of their own.
            let name = match &wish.how {
                How::Home(_) => String::from("own"),
                How::Link(invite) => format!("own-{}", hex(&Document::number_of_link(&invite.secret).map_err(|e| e.to_string())?)),
            };
            let left = left_by_others(&wish.own, &name);
            let files = Folder::new(&wish.own.join(&name)).map_err(|e| e.to_string())?;
            let setup = match wish.how {
                How::Home(home) => home.setup(),
                How::Link(invite) => Setup::Invited { secret: invite.secret, places: invite.places, guest },
            };
            let live = Live::open(setup, &wish.name, Box::new(files), key, wish.relay)?;
            LiveDoc::new(live, wish.doc, &wish.own.join("file"), left).map_err(|e| e.to_string())
        }))
    }
}

/// What this person wrote under earlier links to the document and nobody else has.
fn left_by_others(folder: &Path, name: &str) -> Option<Left> {
    let all = std::fs::read_dir(folder).ok()?.filter_map(Result::ok);
    let mut folders: Vec<PathBuf> =
        all.filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("own-") && n != name)).map(|e| e.path()).collect();
    // The newest: a page of today came out of it.
    folders.sort_by_key(|at| std::fs::metadata(at.join("steps")).and_then(|m| m.modified()).ok());
    let mut of = |at: &PathBuf| azlin_together::unsent(&mut Folder::new(at).ok()?);
    let (others, mine) = folders.last().and_then(&mut of)?;
    Some(Left { others: from_node(&others).doc, mine: from_node(&mine).doc, folders })
}
