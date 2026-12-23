//! Opening a document with others: the keys of this device come from the keyring, which may ask the person and is
//! never read on the window's thread.

use std::{
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, TryRecvError},
        Arc,
    },
};

use azlin_together::{invite::Invite, Document, Folder, LeftCopy, Setup};
use azul::widgets::RichTextDoc;
use azul_storage::keyring::KeyringStore;

use crate::{
    doc::{Left, LiveDoc, Own},
    home::{device, Home},
    kept::TextMark,
    live::{Live, Relay},
    program::Found,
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
    /// The document as the program has it already; the text of its file, when that is an older one; and what the file says it was written from.
    pub doc: Option<RichTextDoc>,
    pub file: Option<RichTextDoc>,
    pub mark: Option<TextMark>,
}

/// A document that is being opened.
pub struct Starting {
    wish: Option<Wish>,
    /// The document of the wish: the person may go on writing while the keyring is asked.
    own: Option<Own>,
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
            // drop: the document was closed before the keys came
            let _ = tell.send(device(keyring.as_ref(), &id));
        });
        if let Err(e) = thread {
            // drop: the other end is in the value that is made here
            let _ = failed.send(Err(e.to_string()));
        }
        let mut wish = wish;
        let own = wish.doc.take().map(|doc| Own::new(doc, wish.file.take(), wish.mark));
        Starting { wish: Some(wish), own, keys }
    }

    /// The person went on writing: `doc` is their text now.
    pub(crate) fn typed(&mut self, doc: &RichTextDoc) {
        Own::typed(&mut self.own, doc);
    }

    /// The program found another file in the place of its own ([`LiveDoc::with_file`]).
    pub(crate) fn with_file(&mut self, file: &RichTextDoc, mark: Option<TextMark>, mine: Option<&RichTextDoc>) -> Found {
        Own::with_file(&mut self.own, file, mark, mine)
    }

    /// The document, when the keys are there; `None`: not yet.
    pub fn look(&mut self) -> Option<Result<LiveDoc, String>> {
        let keys = match self.keys.try_recv() {
            Ok(keys) => keys,
            Err(TryRecvError::Empty) => return None,
            // (The thread broke: with its word nobody comes any more.)
            Err(TryRecvError::Disconnected) => Err(String::from("the part of the program that reads the keys has stopped")),
        };
        let wish = self.wish.take()?;
        let own = self.own.take();
        Some(keys.and_then(|(key, guest)| {
            // Each link is another person to the others, with steps of their own.
            let name = match &wish.how {
                How::Home(_) => String::from("own"),
                How::Link(invite) => format!("own-{}", hex(&Document::number_of_link(&invite.secret).map_err(|e| e.to_string())?)),
            };
            let files = Folder::new(&wish.own.join(&name)).map_err(|e| e.to_string())?;
            let setup = match wish.how {
                How::Home(home) => home.setup(),
                How::Link(invite) => Setup::Invited { secret: invite.secret, places: invite.places, guest },
            };
            let live = Live::open(setup, &wish.name, Box::new(files), key, wish.relay)?;
            // (Now: a damaged copy was put aside when it was opened.)
            let left = left_by_others(&wish.own, &name).map_err(|e| format!("{}: {e}", wish.own.display()))?;
            LiveDoc::new(live, own, &wish.own, left).map_err(|e| e.to_string())
        }))
    }
}

/// What this person wrote under earlier links to the document, or into a copy that is damaged now, and nobody else has: the oldest first.
fn left_by_others(folder: &Path, name: &str) -> std::io::Result<Vec<Left>> {
    let all = match std::fs::read_dir(folder) {
        Ok(all) => all.collect::<std::io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut folders: Vec<PathBuf> =
        all.iter().filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("own-") && n != name)).map(|e| e.path()).collect();
    folders.sort_by_key(|at| std::fs::metadata(at.join("steps")).and_then(|m| m.modified()).ok());
    let left = folders.into_iter().map(|folder| {
        Ok(match azlin_together::left_copy(&mut Folder::new(&folder)?) {
            LeftCopy::Nothing => Left::Nothing { folder },
            LeftCopy::Steps(copy) => Left::Steps { copy, folder },
            LeftCopy::Unreadable(_) => Left::Unreadable { folder },
        })
    });
    left.collect()
}
