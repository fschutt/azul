//! The image of a release, checked before a disk is opened.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::{self, Read},
};

use azlin_orders::{server::Attachment, Digest};
use azlin_proto::{
    image::{verify_image, Channel, ImageManifest},
    profile::Arch,
    relkey::is_test_id,
};
use azul_crypto::hash::{HashAlg, Hasher};

use super::{
    disks::Bytes,
    settings,
    table::{Table, SECTOR},
    Trust,
};
use crate::{ImageNo, SignedImage};

/// The first MiB of an image, with its partition table.
pub const FIRST: usize = 1 << 20;
/// The name of the image of a disk in the list of a release.
const DISK: &str = "disk";
/// How much of a packed image is kept at once.
const PIECE: u64 = 1 << 20;

/// An image that the release signed. It is written from the same open file that was checked.
pub struct Image<'a> {
    file: &'a Attachment,
    /// Unpacked: how long it is, its digest, and its first MiB.
    pub bytes: u64,
    pub sha384: Digest,
    pub first: Vec<u8>,
    pub table: Table,
}

/// Reads to the end, and hands on each piece.
fn each_piece(
    mut from: impl Read,
    mut take: impl FnMut(&[u8]) -> Result<(), ImageNo>,
    failed: ImageNo,
) -> Result<(), ImageNo> {
    let mut piece = vec![0; 1 << 20];
    loop {
        match from.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(read) => take(&piece[..read])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(failed),
        }
    }
}

/// The list of files of an image, when the image is for this kind of server and a key signed it that `trust` names.
///
/// # Errors
///
/// [`ImageNo`].
pub fn list(signed: &SignedImage, trust: &Trust) -> Result<ImageManifest, ImageNo> {
    let keys = trust.keys();
    if keys.is_empty() {
        return Err(ImageNo::NoKey);
    }
    let key = verify_image(keys, signed.manifest.as_bytes(), &signed.signature)
        .map_err(|_| ImageNo::NotSigned)?;
    let list =
        ImageManifest::parse(signed.manifest.as_bytes()).map_err(|_| ImageNo::ListUnreadable)?;
    // the list says what the image is for, and so does the key: both have to fit
    match (trust, list.channel, is_test_id(&key)) {
        (Trust::Release(_), Channel::Release, false) | (Trust::Trial(_), Channel::Dev, true) => {}
        (Trust::Release(_), Channel::Release, true)
        | (Trust::Release(_), Channel::Dev, _)
        | (Trust::Trial(_), Channel::Dev, false)
        | (Trust::Trial(_), Channel::Release, _) => return Err(ImageNo::ForTests),
    }
    match (Arch::parse(&list.arch), Arch::of_this_build()) {
        (Some(image), Some(here)) if image == here => {}
        _ => return Err(ImageNo::OtherProcessor),
    }
    match list.artifact(DISK) {
        Some(_) => Ok(list),
        None => Err(ImageNo::NoDiskImage),
    }
}

impl<'a> Image<'a> {
    /// Checks the file against the signed list, that all of it unpacks to no more than `most` bytes, and that it has a place for the settings of a
    /// server.
    ///
    /// # Errors
    ///
    /// [`ImageNo`]. Nothing was written.
    pub fn check(
        file: &'a Attachment,
        list: &ImageManifest,
        most: u64,
    ) -> Result<Image<'a>, ImageNo> {
        let listed = list.artifact(DISK).ok_or(ImageNo::NoDiskImage)?;
        if listed.size != file.bytes() {
            return Err(ImageNo::OtherFile);
        }
        let mut hasher = Hasher::new(HashAlg::Sha256);
        let packed = file.from_the_start().map_err(|_| ImageNo::FileUnreadable)?;
        each_piece(
            packed,
            |piece| {
                hasher.update(piece);
                Ok(())
            },
            ImageNo::FileUnreadable,
        )?;
        if azlin_proto::hex(&hasher.finalize().bytes) != listed.sha256 {
            return Err(ImageNo::OtherFile);
        }

        let (mut bytes, mut hasher, mut first) = (
            0_u64,
            Hasher::new(HashAlg::Sha384),
            Vec::with_capacity(FIRST),
        );
        let unpacked = unpack(file).map_err(|_| ImageNo::DoesNotUnpack)?;
        each_piece(
            unpacked,
            |piece| {
                bytes = bytes.saturating_add(piece.len() as u64);
                if bytes > most {
                    return Err(ImageNo::LongerThanDisk);
                }
                hasher.update(piece);
                first.extend_from_slice(&piece[..piece.len().min(FIRST - first.len())]);
                Ok(())
            },
            ImageNo::DoesNotUnpack,
        )?;
        let table = Table::of(&first)
            .filter(|_| first.len() == FIRST && bytes % SECTOR == 0)
            .ok_or(ImageNo::NoTable)?;
        let sha384 = <[u8; 48]>::try_from(hasher.finalize().bytes)
            .map(Digest)
            .map_err(|_| ImageNo::DoesNotUnpack)?;
        // found out now, a disk that has lost its content already would tell the person too late
        settings::place(&Packed::new(file)).ok_or(ImageNo::NoPlaceForSettings)?;
        Ok(Image {
            file,
            bytes,
            sha384,
            first,
            table,
        })
    }

    /// The image itself, from its start.
    ///
    /// # Errors
    ///
    /// The file cannot be read again.
    pub fn unpacked(&self) -> io::Result<impl Read + 'a> {
        unpack(self.file)
    }
}

/// The image while it is still packed, read at any place. It can only be unpacked from its start, so every MiB that was asked for stays in the memory.
struct Packed<'a> {
    file: &'a Attachment,
    seen: RefCell<BTreeMap<u64, Vec<u8>>>,
}

impl<'a> Packed<'a> {
    fn new(file: &'a Attachment) -> Packed<'a> {
        Packed {
            file,
            seen: RefCell::default(),
        }
    }

    /// The MiB with this number.
    fn piece(&self, number: u64) -> io::Result<Vec<u8>> {
        if let Some(piece) = self.seen.borrow().get(&number) {
            return Ok(piece.clone());
        }
        let mut from = unpack(self.file)?;
        let before = number.saturating_mul(PIECE);
        io::copy(&mut from.by_ref().take(before), &mut io::sink())?;
        let mut piece = Vec::new();
        from.take(PIECE).read_to_end(&mut piece)?;
        self.seen.borrow_mut().insert(number, piece.clone());
        Ok(piece)
    }
}

impl Bytes for Packed<'_> {
    fn bytes_at(&self, at: u64, length: u64) -> io::Result<Vec<u8>> {
        let (mut bytes, mut at, mut left) = (Vec::new(), at, length);
        while left > 0 {
            let piece = self.piece(at / PIECE)?;
            let from = usize::try_from(at % PIECE).unwrap_or(usize::MAX);
            let most = usize::try_from(left).unwrap_or(usize::MAX);
            let part = piece.get(from..).unwrap_or(&[]);
            let part = &part[..part.len().min(most)];
            if part.is_empty() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            bytes.extend_from_slice(part);
            at += part.len() as u64;
            left -= part.len() as u64;
        }
        Ok(bytes)
    }
}

/// The window of the release is 128 MiB, which is the most that the library takes without being asked.
fn unpack(file: &Attachment) -> io::Result<impl Read + '_> {
    zstd::stream::read::Decoder::new(file.from_the_start()?)
}

#[cfg(test)]
#[path = "image_test.rs"]
mod image_test;
