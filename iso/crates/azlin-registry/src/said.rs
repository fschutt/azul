//! A question of azlin/1, or a body, together with its bytes, for an order and for a row.
//!
//! A row and an order are written with [`Canon`], which cannot fail. A header of azlin/1 can: a time after the year 9999 has no spelling
//! there. So it is spelled once, where somebody can still be told "no", and carried with its bytes from then on.
//!
//! Example: a device makes a link. The server that it talks to has read the question, and the order for the metadata group carries it as it
//! came. Nobody writes the 22 options of a link a second time in another form.

use azlin_wire::bad::NotWritten;
use azlin_wire::head::Header;

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

/// A header and its one spelling.
#[derive(Clone)]
pub struct Said<H> {
    header: H,
    bytes: Vec<u8>,
}

impl<H: Header> Said<H> {
    /// # Errors
    ///
    /// The header has no spelling.
    pub fn new(header: H) -> Result<Said<H>, NotWritten> {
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

impl<H: Header> Canon for Said<H> {
    fn put(&self, w: &mut Writer) {
        w.blob(&self.bytes);
    }

    fn get(r: &mut Reader<'_>) -> Result<Said<H>, CanonError> {
        let most = usize::try_from(H::MOST).map_err(|_| CanonError::BadValue(H::NAME))?;
        let bytes = r.blob(most)?.to_vec();
        let header = H::decode(&bytes).map_err(|_| CanonError::BadValue(H::NAME))?;
        Ok(Said { header, bytes })
    }
}
