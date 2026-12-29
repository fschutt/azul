//! The image of a release, checked before a disk is opened.

use std::io::{self, Read};

use azlin_orders::{server::Attachment, Digest};
use azlin_proto::{
    image::{verify_image, Channel, ImageManifest},
    profile::Arch,
    relkey::is_test_id,
};
use azul_crypto::hash::{HashAlg, Hasher};

use super::table::{Table, SECTOR};
use crate::{ImageNo, SignedImage};

/// The first MiB of an image, with its partition table.
pub const FIRST: usize = 1 << 20;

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

impl<'a> Image<'a> {
    /// Checks the signature of the list, the file against the list, and that all of it unpacks to no more than `most` bytes.
    ///
    /// # Errors
    ///
    /// [`ImageNo`]. Nothing was written.
    pub fn check(
        file: &'a Attachment,
        signed: &SignedImage,
        keys: &[String],
        most: u64,
    ) -> Result<Image<'a>, ImageNo> {
        if keys.is_empty() {
            return Err(ImageNo::NoKey);
        }
        let key = verify_image(keys, signed.manifest.as_bytes(), &signed.signature)
            .map_err(|_| ImageNo::NotSigned)?;
        let list = ImageManifest::parse(signed.manifest.as_bytes())
            .map_err(|_| ImageNo::ListUnreadable)?;
        match (
            list.channel,
            is_test_id(&key),
            cfg!(any(test, feature = "trial")),
        ) {
            (Channel::Release, false, _) | (Channel::Dev, true, true) => {}
            (Channel::Release, true, _) | (Channel::Dev, _, _) => return Err(ImageNo::ForTests),
        }
        match (Arch::parse(&list.arch), Arch::of_this_build()) {
            (Some(image), Some(here)) if image == here => {}
            _ => return Err(ImageNo::OtherProcessor),
        }
        let listed = list.artifact("disk").ok_or(ImageNo::NoDiskImage)?;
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

/// The window of the release is 128 MiB, which is the most that the library takes without being asked.
fn unpack(file: &Attachment) -> io::Result<impl Read + '_> {
    zstd::stream::read::Decoder::new(file.from_the_start()?)
}

#[cfg(test)]
#[path = "image_test.rs"]
mod image_test;
