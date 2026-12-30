//! What a request has received so far.

use azlin_seams::ByteCount;
use azlin_spaces::FileRequest;

/// The files and the bytes that a request has received since it was made. They only grow: whoever takes
/// a file out of the request makes no place for another one. Otherwise a stranger with the address could
/// fill the space again each time that a device has emptied it.
///
/// A mailbox receives mails for years. Its manager gives it a large number, and a new one when he wants.
///
/// Caller: the row of a request in the registry, [`crate::receive()`], [`crate::adopt()`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// The files. A file of 300 pieces is one.
    pub files: u32,
    /// The bytes of all pieces, sealed.
    pub bytes: ByteCount,
}

/// Which limit is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// The number of files.
    Files,
    /// The bytes of all files together.
    Bytes,
}

/// Which piece of its file a drop is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// The first one, or the only one.
    First,
    /// A later one.
    Later,
}

impl Counted {
    /// The numbers with one more piece.
    ///
    /// # Errors
    ///
    /// The request would hold more than it may. A manager can lower a limit under what is there: then
    /// it takes no more, and what is there stays.
    pub fn with(
        self,
        piece: Piece,
        length: ByteCount,
        request: &FileRequest,
    ) -> Result<Counted, Full> {
        let files = match piece {
            Piece::First => self.files.checked_add(1).ok_or(Full::Files)?,
            Piece::Later => self.files,
        };
        if files > request.most_files.get() {
            return Err(Full::Files);
        }
        let bytes = self.bytes.checked_add(length).ok_or(Full::Bytes)?;
        if bytes > request.most_bytes {
            return Err(Full::Bytes);
        }
        Ok(Counted { files, bytes })
    }
}
