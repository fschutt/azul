//! The note about one upload.
//!
//! It is written before the next step begins, so after a crash it says at least what was tried:
//!
//! | the note says | what may be on the server | what follows after a crash |
//! |---|---|---|
//! | nothing | nothing | the upload begins |
//! | [`Stage::Begun`] | nothing, a part, or the whole pack without a name | ask whether it is there, else send it |
//! | [`Stage::Sent`] | the pack; perhaps it was committed | commit the same upload again: that does no harm |
//! | [`Stage::Committed`] | the pack with its name | nothing to do until a head names it |
//!
//! Example: the program dies after the server has committed the pack and before the answer comes.
//! The note says `Sent`. The next start commits the same upload once more, and the server answers that it
//! is there already.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits as Form, Value};
use azlin_content::{PackId, PackName};
use azlin_known::{Read, Why};
use azlin_wire::ids::{ObjectName, RepositoryName, UploadId};

use crate::node::NodeId;

/// The number of this form of the note. Another number is not read.
const FORM: u64 = 2;

/// Where the bytes of an upload are: this node has them, and holds them under this id until they are
/// committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) node: NodeId,
    pub(crate) upload: UploadId,
}

/// How far an upload is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Begun,
    Sent(Sent),
    /// The pack has its name. A second commit of the same upload brings the receipts of the servers once
    /// more, when there were too few the first time.
    Committed(Sent),
    /// The storage had the pack before this device sent it, or the upload that brought it is forgotten.
    There,
}

/// Under which name the bytes of an upload are to be found when it is committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Under {
    /// The id of the pack, which is the beginning of the hash of its bytes.
    Pack,
    /// A name in the repository of the space, for an entry of its log or a checkpoint.
    Repository(RepositoryName),
}

impl Under {
    pub(crate) fn object(&self, pack: PackId) -> ObjectName {
        match self {
            Under::Pack => ObjectName::Pack { id: pack },
            Under::Repository(name) => ObjectName::Repository { name: name.clone() },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    /// The hash of the pack, by which the server is asked whether it has these bytes.
    pub(crate) name: PackName,
    pub(crate) under: Under,
    pub(crate) length: u64,
    pub(crate) stage: Stage,
}

impl Sent {
    fn put(self, map: IntMapBuilder) -> IntMapBuilder {
        map.put(5, Value::Text(self.node.to_string()))
            .put(6, Value::Bytes(self.upload.as_bytes().to_vec()))
    }

    fn read(map: &mut IntMap<'_>) -> Option<Sent> {
        Some(Sent {
            node: NodeId::parse(map.req_text(5).ok()?)?,
            upload: UploadId::from_bytes(map.req_bytes_n(6).ok()?),
        })
    }
}

impl Note {
    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>, Why> {
        let map = IntMapBuilder::new()
            .put(1, Value::Uint(FORM))
            .put(2, Value::Bytes(self.name.as_bytes().to_vec()))
            .put(3, Value::Uint(self.length));
        let map = match &self.under {
            Under::Pack => map,
            Under::Repository(name) => map.put(8, Value::Text(name.to_string())),
        };
        let map = match self.stage {
            Stage::Begun => map.put(4, Value::Uint(1)),
            Stage::Sent(sent) => sent.put(map.put(4, Value::Uint(2))),
            Stage::Committed(sent) => sent.put(map.put(4, Value::Uint(3))),
            Stage::There => map.put(4, Value::Uint(4)),
        };
        let value = map.build().map_err(|_| Why::Unreadable)?;
        encode(&value, &Form::HEADER).map_err(|_| Why::Unreadable)
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Read<Note> {
        match Note::read(bytes) {
            Some(note) => Read::Known(note),
            None => Read::NotKnown(Why::Unreadable),
        }
    }

    fn read(bytes: &[u8]) -> Option<Note> {
        let value = decode(bytes, &Form::HEADER).ok()?;
        let mut map = IntMap::new(&value).ok()?;
        if map.req_u64(1).ok()? != FORM {
            return None;
        }
        let name = PackName::from_bytes(map.req_bytes_n(2).ok()?);
        let length = map.req_u64(3).ok()?;
        let stage = match map.req_u64(4).ok()? {
            1 => Stage::Begun,
            2 => Stage::Sent(Sent::read(&mut map)?),
            3 => Stage::Committed(Sent::read(&mut map)?),
            4 => Stage::There,
            _ => return None,
        };
        let under = match map.opt_text(8).ok()? {
            None => Under::Pack,
            Some(name) => Under::Repository(RepositoryName::parse(name).ok()?),
        };
        map.finish().ok()?.is_empty().then_some(Note {
            name,
            under,
            length,
            stage,
        })
    }
}
