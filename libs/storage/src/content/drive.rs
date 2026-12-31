//! The files of an [`EncryptedDrive`] that lie in chunks.
//!
//! The drive decides by the entry of the index how a file is read, and by [`NewFiles`] how a new one is written. So a drive can have both kinds beside each
//! other, and a file changes from one to the other when it is saved again.

use std::{io::Read, ops::Range, sync::Arc};

use super::{
    up::{NewFile, Written},
    ChunkedFile, ContentStore, NewFiles,
};
use crate::{
    crypto::read_wiped,
    encrypted::{expect_of, info_of, EncryptedDrive, Expect, IndexEntry},
    key::check_key,
    BatchPut, BatchStream, Ctl, Drive, DriveError, ObjectInfo,
};

/// A batch with more files than this is divided, so that an entry of the index does not get too long.
const FILES_IN_ONE_ENTRY: usize = 2_000;

type Answer = Result<Option<String>, DriveError>;

impl<D: Drive> EncryptedDrive<D> {
    /// The chunks of a drive that writes its new files as such.
    pub(crate) fn writes_chunks(&self) -> Option<&ContentStore> {
        self.content.as_deref().filter(|store| match store.new_files() {
            NewFiles::Chunks => true,
            NewFiles::Objects => false,
        })
    }

    /// The chunks, to read them.
    pub(crate) fn chunk_store(&self, path: &str) -> Result<&ContentStore, DriveError> {
        let store = self.content.as_deref();
        store.ok_or_else(|| DriveError::Unsupported(format!("\"{path}\": its bytes are cut into chunks, and this drive was opened without them")))
    }

    /// Writes one file as chunks. `len` is how long it is, when that is known.
    pub(crate) fn write_chunks(
        &self,
        store: &ContentStore,
        path: &str,
        body: &mut dyn Read,
        len: Option<u64>,
        expect: Expect,
        ctl: &dyn Ctl,
    ) -> Result<ObjectInfo, DriveError> {
        self.refuse_changes()?;
        let mut file = [NewFile { path, body, len, expect }];
        let Written { mut files, released } = store.write(&mut file, self.options.compression, ctl);
        self.release(released);
        let entry = files.pop().unwrap_or_else(|| Err(DriveError::Protocol(String::from("not written"))))?;
        Ok(info_of(path.to_string(), &entry))
    }

    /// Writes small files from memory as chunks, all in one entry.
    pub(crate) fn write_many_as_chunks(&self, store: &ContentStore, items: &[BatchPut<'_>]) -> Vec<Answer> {
        let mut answers: Vec<Option<Answer>> = items.iter().map(|_| None).collect();
        for (nth, part) in items.chunks(FILES_IN_ONE_ENTRY).enumerate() {
            let from = nth * FILES_IN_ONE_ENTRY;
            let mut bodies: Vec<(usize, &str, Expect, &[u8])> = Vec::with_capacity(part.len());
            for (nth, item) in part.iter().enumerate() {
                if item.key.ends_with('/') && item.bytes.is_empty() {
                    put_answer(&mut answers, from + nth, self.create_folder(item.key).map(|()| None));
                    continue;
                }
                match expectation(item.key, item.condition) {
                    Ok(expect) => bodies.push((from + nth, item.key, expect, item.bytes)),
                    Err(why) => put_answer(&mut answers, from + nth, Err(why)),
                }
            }
            let places: Vec<usize> = bodies.iter().map(|(place, ..)| *place).collect();
            let mut files: Vec<NewFile<'_>> = Vec::with_capacity(bodies.len());
            for (_, path, expect, bytes) in &mut bodies {
                files.push(NewFile {
                    path,
                    len: Some(bytes.len() as u64),
                    body: bytes,
                    expect: expect.clone(),
                });
            }
            self.write_batch(store, &mut files, &places, &mut answers);
        }
        all_answered(answers)
    }

    /// Writes files from their readers as chunks, all in one entry.
    pub(crate) fn write_streams_as_chunks(&self, store: &ContentStore, items: &mut [BatchStream<'_>]) -> Vec<Answer> {
        let mut answers: Vec<Option<Answer>> = items.iter().map(|_| None).collect();
        for (nth, part) in items.chunks_mut(FILES_IN_ONE_ENTRY).enumerate() {
            let from = nth * FILES_IN_ONE_ENTRY;
            let mut places = Vec::with_capacity(part.len());
            let mut files: Vec<NewFile<'_>> = Vec::with_capacity(part.len());
            for (nth, item) in part.iter_mut().enumerate() {
                match expectation(item.key, item.condition) {
                    Ok(expect) => {
                        places.push(from + nth);
                        files.push(NewFile {
                            path: item.key,
                            body: &mut *item.body,
                            len: None,
                            expect,
                        });
                    }
                    Err(why) => put_answer(&mut answers, from + nth, Err(why)),
                }
            }
            self.write_batch(store, &mut files, &places, &mut answers);
        }
        all_answered(answers)
    }

    fn write_batch(&self, store: &ContentStore, files: &mut [NewFile<'_>], places: &[usize], answers: &mut [Option<Answer>]) {
        if files.is_empty() {
            return;
        }
        if let Err(why) = self.refuse_changes() {
            for place in places {
                put_answer(answers, *place, Err(why.clone()));
            }
            return;
        }
        let written = store.write(files, self.options.compression, &crate::ctl::Quiet);
        self.release(written.released);
        for (place, file) in places.iter().zip(written.files) {
            put_answer(answers, *place, file.map(|entry| etag(&entry)));
        }
    }

    /// The bytes `range` of a file in chunks, or all of them, checked against the hash of the file.
    pub(crate) fn read_chunks(&self, path: &str, file: &Arc<ChunkedFile>, range: Option<Range<u64>>) -> Result<Vec<u8>, DriveError> {
        let store = self.chunk_store(path)?;
        match range {
            Some(range) => store.read_range(path, file, range),
            None => store.read_whole(path, file),
        }
    }
}

fn expectation(key: &str, condition: Option<&crate::Precondition>) -> Result<Expect, DriveError> {
    check_key(key)?;
    match condition {
        None => Ok(Expect::Any),
        Some(condition) => expect_of(key, condition),
    }
}

fn etag(entry: &IndexEntry) -> Option<String> {
    entry.object_id().map(|id| id.to_hex())
}

fn put_answer(answers: &mut [Option<Answer>], place: usize, answer: Answer) {
    if let Some(there) = answers.get_mut(place) {
        *there = Some(answer);
    }
}

fn all_answered(answers: Vec<Option<Answer>>) -> Vec<Answer> {
    let answer = |answer: Option<Answer>| answer.unwrap_or_else(|| Err(DriveError::Protocol(String::from("not written"))));
    answers.into_iter().map(answer).collect()
}

#[cfg(test)]
#[path = "drive_test.rs"]
mod tests;
