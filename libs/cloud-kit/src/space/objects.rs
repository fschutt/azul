//! The objects of a drive in a space: long ones in pieces, each piece under its own name and seal.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_client::{Client, Found, Named, NotDone};
use azlin_content::pack::HARD_MAX;
use azlin_known::Read;
use azlin_space_log::Sealed as Sum;
use azlin_wire::ids::{ObjectName, RepositoryName};
use azul_storage::{runtime::block_on, ByteRange, DriveError};

use super::{
    fault::{not_done, not_opened},
    seal::{name_of, pieces_of, First, Seals, PIECE},
};

/// How many bytes of opened pieces stay in memory. A film that is played reads 64 KiB at a time, and each piece is fetched and opened whole.
const BYTES_KEPT: usize = 32 * 1024 * 1024;

/// The most pieces that stay there. Most packs of an index have a few KB.
const PIECES_KEPT: usize = 4096;

/// What went up of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stored {
    /// Its pieces, as a head names them.
    pub pieces: Vec<Named>,
    /// Its length.
    pub whole: u64,
    /// The sealed bytes of all pieces, one after the other, when somebody asked for them.
    pub sealed: Vec<u8>,
}

/// Whether the caller wants the sealed bytes of what he stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sealed {
    /// For the sum that an entry of the log holds of a pack.
    Kept,
    /// Nobody asks for them, and a film would fill the memory.
    Dropped,
}

struct Piece {
    name: String,
    /// The length of the whole object and what belongs to it. Only the first piece says that.
    head: Option<(u64, u64)>,
    bytes: Vec<u8>,
}

/// Reads and writes objects.
pub(super) struct Objects {
    client: Arc<Client>,
    seals: Seals,
    kept: Mutex<VecDeque<Arc<Piece>>>,
    /// The sums of the pieces of an object that was compared with a signed entry ([`Objects::prove`]).
    proven: Mutex<HashMap<String, Arc<Vec<Sum>>>>,
}

impl Objects {
    pub(super) fn new(client: Arc<Client>, seals: Seals) -> Objects {
        Objects {
            client,
            seals,
            kept: Mutex::new(VecDeque::new()),
            proven: Mutex::new(HashMap::new()),
        }
    }

    pub(super) const fn seals(&self) -> &Seals {
        &self.seals
    }

    // ---- reading ----

    /// The sealed bytes that the storage has under this name.
    pub(super) async fn sealed(&self, name: &RepositoryName) -> Result<Found<Vec<u8>>, NotDone> {
        let object = ObjectName::Repository { name: name.clone() };
        let most = u64::from(HARD_MAX.get());
        let part = self.client.part(self.seals.space(), object, 0, most).await?;
        Ok(match part {
            Found::Here(part) => Found::Here(part.bytes),
            Found::NotThere => Found::NotThere,
        })
    }

    /// The length of an object, and what its first piece says of the one that belongs to it.
    ///
    /// # Errors
    ///
    /// [`DriveError::NotFound`] when the storage has no such object, or it does not open.
    pub(super) fn head(&self, object: &str) -> Result<(u64, u64), DriveError> {
        let first = self.piece(object, 0)?;
        first.head.ok_or_else(|| cut(object))
    }

    /// The whole object.
    ///
    /// # Errors
    ///
    /// As [`Objects::head`], also when a piece of it is missing.
    pub(super) fn whole(&self, object: &str) -> Result<Vec<u8>, DriveError> {
        let (whole, _) = self.head(object)?;
        self.between(object, 0, whole)
    }

    /// A part of the object.
    ///
    /// # Errors
    ///
    /// As [`Objects::whole`]. [`DriveError::InvalidRange`] when it begins behind the end.
    pub(super) fn range(&self, object: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let (whole, _) = self.head(object)?;
        if range.start >= whole {
            return Err(DriveError::InvalidRange {
                key: object.to_string(),
            });
        }
        let end = range.end.map_or(whole, |last| last.saturating_add(1).min(whole));
        self.between(object, range.start, end)
    }

    fn between(&self, object: &str, from: u64, to: u64) -> Result<Vec<u8>, DriveError> {
        let piece = PIECE as u64;
        let mut out = Vec::with_capacity(usize::try_from(to.saturating_sub(from)).map_err(|_| cut(object))?);
        let mut at = from;
        while at < to {
            let opened = self.piece(object, at / piece)?;
            let start = (at % piece) as usize;
            let length = (to - at).min(piece - at % piece) as usize;
            let bytes = opened.bytes.get(start..start + length).ok_or_else(|| cut(object))?;
            out.extend_from_slice(bytes);
            at += length as u64;
        }
        Ok(out)
    }

    fn piece(&self, object: &str, number: u64) -> Result<Arc<Piece>, DriveError> {
        let name = name_of(object, number)?;
        if let Some(piece) = self.kept_piece(name.as_str()) {
            return Ok(piece);
        }
        let sealed = self.fetched(object, &name, number)?;
        let sums = self.proven().get(object).cloned();
        if let Some(sums) = sums {
            if at(&sums, number) != Some(&Sum::of(&sealed)) {
                return Err(changed(object));
            }
        }
        self.opened(object, &name, number, &sealed)
    }

    fn fetched(&self, object: &str, name: &RepositoryName, number: u64) -> Result<Vec<u8>, DriveError> {
        match block_on(self.sealed(name))?.map_err(|why| not_done(object, why))? {
            Found::Here(sealed) => Ok(sealed),
            // The first piece goes up last. So the later ones are there whenever it is, and one that is not was lost or is held back.
            Found::NotThere if number > 0 => Err(cut(object)),
            Found::NotThere => Err(DriveError::NotFound {
                key: object.to_string(),
            }),
        }
    }

    /// Opens a piece and keeps it in memory.
    fn opened(&self, object: &str, name: &RepositoryName, number: u64, sealed: &[u8]) -> Result<Arc<Piece>, DriveError> {
        let opened = if number == 0 {
            self.seals.open_first(name, sealed).map(|first| Piece {
                name: name.as_str().to_string(),
                head: Some((first.whole, first.beside)),
                bytes: first.bytes,
            })
        } else {
            self.seals.open(name, sealed).map(|bytes| Piece {
                name: name.as_str().to_string(),
                head: None,
                bytes,
            })
        };
        match opened {
            Read::Known(piece) => Ok(self.keep(piece)),
            Read::NotThere => Err(cut(object)),
            Read::NotKnown(why) => Err(not_opened(object, why)),
        }
    }

    fn kept_piece(&self, name: &str) -> Option<Arc<Piece>> {
        let mut kept = self.kept();
        let at = kept.iter().position(|piece| piece.name == name)?;
        let piece = kept.remove(at)?;
        kept.push_front(Arc::clone(&piece));
        Some(piece)
    }

    fn keep(&self, piece: Piece) -> Arc<Piece> {
        let piece = Arc::new(piece);
        let mut kept = self.kept();
        kept.retain(|other| other.name != piece.name);
        kept.push_front(Arc::clone(&piece));
        kept.truncate(PIECES_KEPT);
        let mut bytes: usize = kept.iter().map(|piece| piece.bytes.len()).sum();
        while bytes > BYTES_KEPT && kept.len() > 1 {
            let oldest = kept.pop_back();
            bytes -= oldest.map_or(0, |piece| piece.bytes.len());
        }
        piece
    }

    fn kept(&self) -> MutexGuard<'_, VecDeque<Arc<Piece>>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn proven(&self) -> MutexGuard<'_, HashMap<String, Arc<Vec<Sum>>>> {
        self.proven.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the sealed bytes of an object once and compares them with what a signed entry says of it. From then on every piece of it has to
    /// be the one that was seen here.
    ///
    /// The seal alone does not say enough. Bob was taken out of the space and still has the older key, so he can seal a pack of his own. With
    /// the help of a server it would open under the name of another one.
    ///
    /// # Errors
    ///
    /// As [`Objects::whole`]. [`DriveError::Corrupt`] when the storage has other bytes.
    pub(super) fn prove(&self, object: &str, is: &Sum) -> Result<(), DriveError> {
        if self.proven().contains_key(object) {
            return Ok(());
        }
        let first = name_of(object, 0)?;
        let mut all = self.fetched(object, &first, 0)?;
        let whole = match self.seals.open_first(&first, &all) {
            Read::Known(first) => first.whole,
            Read::NotThere => return Err(cut(object)),
            Read::NotKnown(why) => return Err(not_opened(object, why)),
        };
        // What is longer than the entry says cannot be right, and nobody reads on to the end of it.
        let mut ends = vec![all.len()];
        for number in 1..pieces_of(whole) {
            if all.len() as u64 > is.len {
                return Err(changed(object));
            }
            all.extend_from_slice(&self.fetched(object, &name_of(object, number)?, number)?);
            ends.push(all.len());
        }
        if Sum::of(&all) != *is {
            return Err(changed(object));
        }
        let mut sums = Vec::with_capacity(ends.len());
        let mut from = 0;
        for (number, end) in (0..).zip(ends) {
            let sealed = all.get(from..end).ok_or_else(|| cut(object))?;
            sums.push(Sum::of(sealed));
            self.opened(object, &name_of(object, number)?, number, sealed)?;
            from = end;
        }
        self.proven().insert(object.to_string(), Arc::new(sums));
        Ok(())
    }

    // ---- writing ----

    /// Stores what `body` reads as `object`. `beside` goes into the first piece ([`First::beside`]).
    ///
    /// The object is there when this returns, and not before: its first piece goes up last.
    ///
    /// # Errors
    ///
    /// The storage did not take it, or fewer servers hold it than the storage promises. What went up is named by nobody then, and the
    /// storage clears it away by itself.
    pub(super) fn store(
        &self,
        object: &str,
        body: &mut dyn std::io::Read,
        beside: u64,
        sealed: Sealed,
    ) -> Result<Stored, DriveError> {
        let first = next_piece(body)?;
        let mut whole = first.len() as u64;
        let mut later = Vec::new();
        let mut later_sealed = Vec::new();
        if first.len() == PIECE {
            for number in 1.. {
                let bytes = next_piece(body)?;
                if bytes.is_empty() {
                    break;
                }
                let name = name_of(object, number)?;
                let pack = self.seals.seal(&name, &bytes)?;
                if sealed == Sealed::Kept {
                    later_sealed.extend_from_slice(pack.bytes());
                }
                later.push(self.store_piece(object, name, pack)?);
                whole += bytes.len() as u64;
                if bytes.len() < PIECE {
                    break;
                }
            }
        }
        let name = name_of(object, 0)?;
        let first = First {
            whole,
            beside,
            bytes: first,
        };
        let pack = self.seals.first(&name, &first)?;
        let mut all = Vec::new();
        if sealed == Sealed::Kept {
            all.extend_from_slice(pack.bytes());
            all.append(&mut later_sealed);
        }
        let mut pieces = vec![self.store_piece(object, name, pack)?];
        pieces.append(&mut later);
        Ok(Stored {
            pieces,
            whole,
            sealed: all,
        })
    }

    /// Stores one sealed piece.
    ///
    /// # Errors
    ///
    /// As [`Objects::store`].
    pub(super) fn store_piece(
        &self,
        object: &str,
        name: RepositoryName,
        pack: azlin_content::pack::SealedPack,
    ) -> Result<Named, DriveError> {
        let storing = self.client.store_object(self.seals.space(), name, pack);
        let committed = block_on(storing)?.map_err(|why| not_done(object, why))?;
        match committed.stored {
            Ok(_) => Ok(committed.object),
            Err(too_few) => Err(DriveError::Transport(too_few.to_string())),
        }
    }
}

/// The next bytes for one piece. Fewer than a whole piece only at the end.
fn next_piece(body: &mut dyn std::io::Read) -> Result<Vec<u8>, DriveError> {
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(body, PIECE as u64), &mut bytes)?;
    Ok(bytes)
}

fn at(sums: &[Sum], number: u64) -> Option<&Sum> {
    usize::try_from(number).ok().and_then(|number| sums.get(number))
}

fn changed(object: &str) -> DriveError {
    DriveError::Corrupt {
        key: object.to_string(),
        reason: String::from("the storage has other bytes than the signed entry names"),
    }
}

fn cut(object: &str) -> DriveError {
    DriveError::Corrupt {
        key: object.to_string(),
        reason: String::from("a piece of it is missing"),
    }
}
