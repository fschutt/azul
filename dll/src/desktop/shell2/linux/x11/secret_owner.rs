//! The owner of CLIPBOARD for a copied secret.
//!
//! The crate `x11-clipboard` keeps one value per selection and answers every question with it, so it cannot say beside a
//! password that it is one. A secret gets an owner of its own: a window that nobody sees, on a connection and a thread of its
//! own. It tells whoever asks which flavours there are (`TARGETS`), the hint for clipboard histories among them (`secret_marks`
//! in `common/clipboard.rs`), and hands out each of them. It ends when somebody else copies something.
//!
//! PRIMARY, the selection of the middle mouse button, is not claimed for a secret.

use x11rb::{
    connection::{Connection, RequestConnection},
    errors::{ConnectError, ConnectionError, ReplyError, ReplyOrIdError},
    protocol::{
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
            SelectionNotifyEvent, SelectionRequestEvent, WindowClass, SELECTION_NOTIFY_EVENT,
        },
        Event,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE,
};

use super::super::super::common::clipboard::{bytes_offered_as, offered_names, ClipboardCopy};

/// The bytes of a request that puts a flavour into a property of the program that asked, without the flavour itself.
const PROPERTY_REQUEST_HEADER: usize = 32;

/// Why a secret is not on the clipboard.
#[derive(Debug)]
pub(super) enum SecretError {
    Connect(ConnectError),
    /// The X server refused a request or went away.
    Server(ReplyOrIdError),
    /// Another program took the clipboard in the same moment.
    Taken,
    /// A flavour is larger than one request to this X server: `bytes` of at most `limit`.
    TooLarge {
        bytes: usize,
        limit: usize,
    },
    Thread(std::io::Error),
}

impl core::fmt::Display for SecretError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Connect(why) => write!(f, "no connection to the X server: {why}"),
            Self::Server(why) => write!(f, "the X server refused: {why}"),
            Self::Taken => write!(f, "another program took the clipboard in the same moment"),
            Self::TooLarge { bytes, limit } => {
                write!(f, "{bytes} bytes, this X server takes {limit} at once")
            }
            Self::Thread(why) => write!(f, "no thread for it: {why}"),
        }
    }
}

impl From<ConnectError> for SecretError {
    fn from(why: ConnectError) -> Self {
        Self::Connect(why)
    }
}

impl From<ReplyOrIdError> for SecretError {
    fn from(why: ReplyOrIdError) -> Self {
        Self::Server(why)
    }
}

impl From<ConnectionError> for SecretError {
    fn from(why: ConnectionError) -> Self {
        Self::Server(why.into())
    }
}

impl From<ReplyError> for SecretError {
    fn from(why: ReplyError) -> Self {
        Self::Server(why.into())
    }
}

/// What a secret offers: the name of each flavour as the X server knows it, and its bytes.
pub(super) struct Offers {
    /// The name of the question "what do you have?".
    targets: Atom,
    flavours: Vec<(Atom, Vec<u8>)>,
}

/// The answer to one question of another program.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer<'a> {
    /// What there is.
    Names(Vec<Atom>),
    Bytes(&'a [u8]),
    NotOffered,
}

impl Offers {
    /// The flavours of `copy`, each name turned into the X server's number for it by `atom_of`.
    pub(super) fn new<E>(
        copy: &ClipboardCopy,
        mut atom_of: impl FnMut(&str) -> Result<Atom, E>,
    ) -> Result<Self, E> {
        let targets = atom_of("TARGETS")?;
        let mut flavours = Vec::new();
        for name in offered_names(copy.payload()) {
            if let Some(bytes) = bytes_offered_as(copy.payload(), &name) {
                flavours.push((atom_of(&name)?, bytes.to_vec()));
            }
        }
        Ok(Self { targets, flavours })
    }

    pub(super) fn answer(&self, asked: Atom) -> Answer<'_> {
        if asked == self.targets {
            let names =
                std::iter::once(self.targets).chain(self.flavours.iter().map(|(name, _)| *name));
            return Answer::Names(names.collect());
        }
        self.flavours
            .iter()
            .find(|(name, _)| *name == asked)
            .map_or(Answer::NotOffered, |(_, bytes)| Answer::Bytes(bytes))
    }

    /// The size of the largest flavour.
    fn largest(&self) -> usize {
        self.flavours
            .iter()
            .map(|(_, bytes)| bytes.len())
            .max()
            .unwrap_or(0)
    }
}

/// Takes CLIPBOARD for `copy` and answers for it on a thread of its own. Blocks for some round trips to the X server: only for
/// the clipboard's worker thread.
pub(super) fn claim(copy: &ClipboardCopy) -> Result<(), SecretError> {
    let (connection, screen) = RustConnection::connect(None)?;
    let screen = connection
        .setup()
        .roots
        .get(screen)
        .ok_or(ConnectError::InvalidScreen)?;
    let (root, visual) = (screen.root, screen.root_visual);
    let atom_of = |name: &str| -> Result<Atom, ReplyOrIdError> {
        Ok(connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom)
    };
    let clipboard = atom_of("CLIPBOARD")?;
    let offers = Offers::new(copy, atom_of)?;

    let limit = connection
        .maximum_request_bytes()
        .saturating_sub(PROPERTY_REQUEST_HEADER);
    let bytes = offers.largest();
    if bytes > limit {
        return Err(SecretError::TooLarge { bytes, limit });
    }

    let owner = connection.generate_id()?;
    connection
        .create_window(
            COPY_DEPTH_FROM_PARENT,
            owner,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new(),
        )?
        .check()?;
    connection
        .set_selection_owner(owner, clipboard, CURRENT_TIME)?
        .check()?;
    if connection.get_selection_owner(clipboard)?.reply()?.owner != owner {
        return Err(SecretError::Taken);
    }

    std::thread::Builder::new()
        .name("azul-x11-secret".to_owned())
        .spawn(move || serve(&connection, clipboard, &offers))
        .map(drop)
        .map_err(SecretError::Thread)
}

/// Answers until another program owns the clipboard, or the X server is gone.
fn serve(connection: &RustConnection, clipboard: Atom, offers: &Offers) {
    loop {
        match connection.wait_for_event() {
            Ok(Event::SelectionRequest(request)) if request.selection == clipboard => {
                if hand_over(connection, offers, &request).is_err() {
                    return;
                }
            }
            Ok(Event::SelectionClear(lost)) if lost.selection == clipboard => return,
            // Among them the error for a program that asked and was gone before the answer.
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

/// Puts the answer into the property that the program named, and tells the program that it is there or that there is none.
fn hand_over(
    connection: &RustConnection,
    offers: &Offers,
    request: &SelectionRequestEvent,
) -> Result<(), ConnectionError> {
    // Old programs name no property: the name of the flavour stands for it then (ICCCM 2.2).
    let named = if request.property == NONE {
        request.target
    } else {
        request.property
    };
    let property = match offers.answer(request.target) {
        Answer::Names(names) => {
            connection.change_property32(
                PropMode::REPLACE,
                request.requestor,
                named,
                AtomEnum::ATOM,
                &names,
            )?;
            named
        }
        Answer::Bytes(bytes) => {
            connection.change_property8(
                PropMode::REPLACE,
                request.requestor,
                named,
                request.target,
                bytes,
            )?;
            named
        }
        Answer::NotOffered => NONE,
    };
    connection.send_event(
        false,
        request.requestor,
        EventMask::NO_EVENT,
        SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property,
        },
    )?;
    connection.flush()
}

#[cfg(test)]
#[path = "secret_owner_test.rs"]
mod secret_owner_test;
