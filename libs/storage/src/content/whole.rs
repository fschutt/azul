//! A file that is changed as a whole before it is cut into chunks.
//!
//! A photo takes about a fifth less room when all of it is written in another way, and the same bytes come back from that. Documents with photos or packed
//! parts inside, such as a PDF, are the other kind. `azlin-compress` decides, and it has already read its own result back and compared it when it says yes.
//!
//! Example: a photo of 4,000,000 bytes becomes a stream of 3,100,000 bytes. The stream is cut into chunks, and the pointer says how to undo it. A reader who
//! wants the first page of such a file needs all of its chunks.

use std::io::Read;

use azlin_compress::{
    transform::{self, Forward, TransformId},
    Error, Kind, Limits,
};
use azlin_content::{pointer::TransformRef, FileSize};
use azul_crypto::hash::blake3_256;
use zeroize::Zeroizing;

use super::squeeze::PART;
use crate::{
    crypto::{
        azl1::{decode_threads, TransformSlot},
        codec::{self, Compression},
        read_wiped, read_wiped_from,
    },
    DriveError,
};

/// How the bytes of a file go into its chunks.
pub(super) enum Start {
    /// As they are: first these, and then what the source still gives.
    AsItIs(Zeroizing<Vec<u8>>),
    Changed(Changed),
}

/// A file that was changed as a whole.
pub(super) struct Changed {
    /// What is cut into chunks.
    pub(super) stream: Zeroizing<Vec<u8>>,
    pub(super) how: TransformRef,
    /// What kind of bytes the stream has, for the compression of its chunks.
    pub(super) kind: Kind,
    /// The length of the file itself.
    pub(super) size: u64,
    /// The BLAKE3 of the file itself.
    pub(super) blake3: [u8; 32],
}

/// Reads the start of a file, and all of it when it may be changed as a whole. `len` is how long the file is, when that is known.
pub(super) fn begin(source: &mut dyn Read, how: Compression, extension: Option<&str>, len: Option<u64>) -> Result<Start, DriveError> {
    let Some(options) = how.options(PART, extension) else {
        return Ok(Start::AsItIs(Zeroizing::new(Vec::new())));
    };
    let head = read_wiped(&mut *source, codec::SNIFF_LEN as u64)?;
    let most = options.limits.max_transform_input;
    // A file of an unknown length is tried: it is read until it ends or gets too long.
    if azlin_compress::plan(&head, len.unwrap_or(most), &options).transform.is_none() {
        return Ok(Start::AsItIs(head));
    }
    let so_far = head.len() as u64;
    let rest = most.saturating_add(1).saturating_sub(so_far);
    let file = read_wiped_from(&head, &mut *source, rest, len.map(|len| len.saturating_sub(so_far)))?;
    let size = file.len() as u64;
    if size > most {
        return Ok(Start::AsItIs(file));
    }
    // Its real length is known now.
    let plan = azlin_compress::plan(&head, size, &options);
    if plan.transform.is_none() {
        return Ok(Start::AsItIs(file));
    }
    let forward = {
        let _slot = TransformSlot::take();
        transform::forward(&file, plan.kind, &options)
    };
    let changed = match forward {
        Forward::Applied(changed) if changed.id != TransformId::None => changed,
        Forward::Applied(_) | Forward::NotApplied(_) => return Ok(Start::AsItIs(file)),
    };
    let (id, version) = changed.id.bytes();
    Ok(Start::Changed(Changed {
        kind: transform::codec_kind(plan.kind, changed.id),
        how: TransformRef {
            id: u16::from_be_bytes([id, version]),
            out_len: FileSize::new(changed.bytes.len() as u64),
            params: azlin_cbor::Value::Null,
        },
        size,
        blake3: blake3_256(&file),
        stream: changed.bytes,
    }))
}

/// The file from its stream. Whoever calls compares the BLAKE3.
pub(super) fn undo(how: &TransformRef, stream: &[u8], size: u64, path: &str) -> Result<Zeroizing<Vec<u8>>, DriveError> {
    let [id, version] = how.id.to_be_bytes();
    let unreadable = |why: Error| match why {
        Error::Unsupported(what) => DriveError::Unsupported(format!("\"{path}\": {what}")),
        Error::Damaged(_) | Error::Limit(_) | Error::Io(_) | Error::Codec(_) => DriveError::Corrupt {
            key: path.to_string(),
            reason: why.to_string(),
        },
    };
    let id = TransformId::from_bytes(id, version).map_err(unreadable)?;
    let limits = Limits {
        max_decoded_len: size,
        ..Limits::default()
    };
    // The room grows with the bytes that come, not with what the pointer says.
    let mut file = Zeroizing::new(Vec::new());
    {
        let _slot = TransformSlot::take();
        // The bytes come from another member of the drive. A decoder that stops the program is noted, and the file is refused after some tries.
        transform::inverse_guarded(id, stream, &mut *file, &limits, decode_threads(), codec::marker_dir().as_deref()).map_err(unreadable)?;
    }
    if file.len() as u64 == size {
        Ok(file)
    } else {
        Err(DriveError::Corrupt {
            key: path.to_string(),
            reason: String::from("the file has another length than its pointer says"),
        })
    }
}

#[cfg(test)]
#[path = "whole_test.rs"]
mod tests;
