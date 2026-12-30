//! A question of azlin/1, or a body, together with its bytes, for an order and for a row.
//!
//! A row and an order are written with [`Canon`], which cannot fail. A header of azlin/1 can: a time after the year 9999 has no spelling
//! there. So it is spelled once, where somebody can still be told "no", and carried with its bytes from then on.
//!
//! Example: a device makes a link. The server that it talks to has read the question, and the order for the metadata group carries it as it
//! came. Nobody writes the 22 options of a link a second time in another form.
//!
//! The fields of a header can contradict each other, for example when a list of people names somebody twice. The door refuses such a question,
//! and an order with one does not read either ([`Fits`]): a server that was broken into can write whatever it likes into an order.

use azlin_wire::bad::{Bad, NotWritten};
use azlin_wire::body::Body;
use azlin_wire::head::Header;
use azlin_wire::question::{Answer, Ask};
use azlin_wire::verbs::{
    LinkChanges, LinkCreate, LinkCreateAnswer, LinkGrants, LinkParts, LinkResolve,
    LinkResolveAnswer, LinkRevokeAnswer, LinkUpdate, LinkUpdateAnswer,
};

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

/// A header that stands in an order or in a row, with the rule about its own fields. There is no default, so nobody forgets the rule of a new one.
pub trait Fits: Header {
    /// # Errors
    ///
    /// Two fields that contradict each other.
    fn fits(&self) -> Result<(), Bad>;
}

macro_rules! fits {
    ($($rule:path: $($header:ty),+;)+) => {
        $($(impl Fits for $header {
            fn fits(&self) -> Result<(), Bad> {
                $rule(self)
            }
        })+)+
    };
}

/// For a header whose fields say nothing about each other. What libs/links says about them comes when the order applies.
const fn free<H>(_: &H) -> Result<(), Bad> {
    Ok(())
}

fits! {
    Ask::check: LinkCreate, LinkUpdate, LinkResolve;
    Answer::check: LinkCreateAnswer, LinkUpdateAnswer, LinkRevokeAnswer, LinkResolveAnswer;
    Body::check: LinkChanges;
    free: LinkParts, LinkGrants;
}

/// A header and its one spelling.
#[derive(Clone)]
pub struct Said<H> {
    header: H,
    bytes: Vec<u8>,
}

impl<H: Fits> Said<H> {
    /// # Errors
    ///
    /// The header has no spelling, or its fields contradict each other.
    pub fn new(header: H) -> Result<Said<H>, NotWritten> {
        header.fits()?;
        let bytes = header.encode()?;
        Ok(Said { header, bytes })
    }
}

impl<H> Said<H> {
    #[must_use]
    pub const fn header(&self) -> &H {
        &self.header
    }

    #[must_use]
    pub fn into_header(self) -> H {
        self.header
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Two are the same when their bytes are: a header has one spelling.
impl<H> PartialEq for Said<H> {
    fn eq(&self, other: &Said<H>) -> bool {
        self.bytes == other.bytes
    }
}

impl<H> Eq for Said<H> {}

impl<H: core::fmt::Debug> core::fmt::Debug for Said<H> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.header.fmt(f)
    }
}

impl<H: Fits> Canon for Said<H> {
    fn put(&self, w: &mut Writer) {
        w.blob(&self.bytes);
    }

    fn get(r: &mut Reader<'_>) -> Result<Said<H>, CanonError> {
        let most = usize::try_from(H::MOST).map_err(|_| CanonError::BadValue(H::NAME))?;
        let bytes = r.blob(most)?.to_vec();
        let header = H::decode(&bytes).map_err(|_| CanonError::BadValue(H::NAME))?;
        header
            .fits()
            .map_err(|_| CanonError::BadValue(H::NAME))?;
        Ok(Said { header, bytes })
    }
}
