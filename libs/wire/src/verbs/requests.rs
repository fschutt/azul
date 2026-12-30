//! File requests, places where somebody can put files without reading any: `request_create`, `request_upload`, `request_revoke`, `inbox_list`.
//!
//! Whoever has the address of a request seals a file to its key and sends it. A device of the space reads it with `object_get`
//! ([`crate::verbs::Wanted::Drop`]), takes it into a folder, and deletes it.

use azlin_content::PackName;
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{LeaderTime, SpaceId};

use crate::{
    body::BodyLength,
    head::Header,
    ids::{DropId, RequestId},
    limits::INBOX_MOST,
    question::{Answer, Ask},
    values::{InboxCount, List, ObjectLength, Setting, Signatures},
    verbs::{
        chain::{EntryAdded, SpaceChange},
        data::{Pieces, Rest},
    },
};

// ---- request_create ----

header! {
    /// Makes a file request. The body is a [`SpaceChange`] with the entry `request_set`: the key to which the files are sealed, who may send some, until
    /// when, and how many. A manager signs it, so a server cannot put a key of its own there and read what people send.
    RequestCreate {
        1 must space: SpaceId,
    }
}

impl Ask for RequestCreate {
    const VERB: Verb = Verb::RequestCreate;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

// ---- request_upload ----

header! {
    /// Puts one sealed file into a request. The body is the file.
    RequestUpload {
        1 must request: RequestId,
        /// The sender draws it. When an answer was lost, he sends the same file with the same id again.
        2 must drop: DropId,
        3 must length: ObjectLength,
        /// The BLAKE3 hash of the body.
        4 must hash: PackName,
        /// For a request that takes files from one sender only, such as the server that takes mail in: his signatures under `azlin-drop-v1`, over the
        /// request, the id, the hash and the length.
        5 must sender: Setting<Signatures>,
    }
}

choice! {
    /// What became of a file that somebody sent.
    #[derive(Copy)]
    Dropped {
        1 Now { pieces: Pieces },
        /// The same file with the same id is there. `pieces` is how safe it is now.
        2 Already { pieces: Pieces },
        /// Another file with this id is there.
        3 IdTaken,
        /// The request is over: it was ended, its time has passed, or its link was ended.
        4 Over,
        5 TooManyFiles,
        6 TooManyBytes,
        /// The request takes files from one sender only, and this file is not signed by him.
        7 OtherSender,
    }
}

header! {
    RequestUploadAnswer {
        1 must outcome: Dropped,
    }
}

impl Ask for RequestUpload {
    const VERB: Verb = Verb::RequestUpload;
    type Answer = RequestUploadAnswer;

    fn right(&self) -> Right {
        Right::Drop
    }

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.length.get())
    }
}

impl Answer for RequestUploadAnswer {}

// ---- request_revoke ----

header! {
    /// Ends a file request. The body is a [`SpaceChange`] with the entry `request_end`. The files that came in stay.
    RequestRevoke {
        1 must space: SpaceId,
    }
}

impl Ask for RequestRevoke {
    const VERB: Verb = Verb::RequestRevoke;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

// ---- inbox_list ----

choice! {
    /// Whose files.
    #[derive(Copy)]
    InboxOf {
        /// Of all requests that the device may see.
        1 Everything,
        2 Space { space: SpaceId },
        3 Request { request: RequestId },
    }
}

choice! {
    /// Where a part of the list begins.
    #[derive(Copy)]
    AfterDrop {
        1 Start,
        2 Drop { request: RequestId, drop: DropId },
    }
}

header! {
    /// The files that came in and that no device has taken yet, in the order of their requests and their ids.
    InboxList {
        1 must of: InboxOf,
        2 must after: AfterDrop,
        3 must most: InboxCount,
    }
}

header! {
    /// The body is an [`Inbox`].
    InboxListAnswer {
        1 must rest: Rest,
    }
}

header! {
    /// One file that came in.
    InboxFile {
        1 must request: RequestId,
        2 must drop: DropId,
        3 must space: SpaceId,
        4 must length: ObjectLength,
        /// The BLAKE3 hash of the sealed file.
        5 must hash: PackName,
        6 must time: LeaderTime,
        /// The signatures that came with [`RequestUpload`]. The device checks them again with the key in the entry `request_set`, and takes a file without
        /// them only when the request is open for everybody.
        7 must sender: Setting<Signatures>,
    }
}

header! {
    /// The body of the answer to `inbox_list`.
    Inbox {
        1 must files: List<InboxFile, 0, INBOX_MOST>,
    }
}

impl Ask for InboxList {
    const VERB: Verb = Verb::InboxList;
    type Answer = InboxListAnswer;

    fn right(&self) -> Right {
        Right::Change
    }
}

impl Answer for InboxListAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Inbox::MOST)
    }
}
