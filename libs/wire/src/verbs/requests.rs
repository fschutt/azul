//! File requests, places where somebody can put files without reading any: `request_create`, `request_upload`, `request_revoke`, `inbox_list`.
//!
//! Whoever has the address of a request seals a file to its key and sends it. A device of the space reads it with `object_get`
//! ([`crate::verbs::Wanted::Drop`]), takes it into a folder, and deletes it.

use azlin_content::PackName;
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{LeaderTime, SpaceId};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{DropId, RequestId},
    limits::{INBOX_MOST, RECEIPTS_MOST},
    question::{Answer, Ask},
    values::{InboxCount, List, ObjectLength, Setting, Signatures},
    verbs::{
        chain::{EntryAdded, SpaceChange},
        data::{Pieces, Rest},
        papers::{receipts_of_servers, PackReceipt},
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
    /// Puts one sealed file into a request, or one piece of a file that is longer than an object can be. The body is the file or the piece.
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
        /// For a later piece of a file: the id of its first piece. Such a piece is not counted as a file of its own. It is not signed: which pieces
        /// belong together says their sealed head, and only a device of the space reads that.
        6 must first: Setting<DropId>,
    }
}

choice! {
    /// What became of a file that somebody sent.
    #[derive(Copy)]
    Dropped {
        1 Now { pieces: Pieces },
        /// The same file with the same id is there. `pieces` is how safe it is now.
        ///
        /// Whoever has only the address of the request always hears the same words here, [`Pieces::Home`] with
        /// [`MayLose::NoServer`](crate::verbs::MayLose::NoServer) and an empty list of receipts, whether the file lies there or a device has taken it out
        /// since. The node gives this answer without a look at its servers. It says nothing about how safe the file is: that he heard with
        /// [`Dropped::Now`].
        2 Already { pieces: Pieces },
        /// Another file with this id is there.
        3 IdTaken,
        /// The request is over: it was ended, its time has passed, or its link was ended.
        4 Over,
        5 TooManyFiles,
        6 TooManyBytes,
        /// The request takes files from one sender only, and this file is not signed by him.
        7 OtherSender,
        /// The first piece that this one names is not there: it never came, or a device has taken it out with its file. To take such a piece in would mean
        /// to keep bytes that nobody can read.
        8 NoFirst,
        /// The same file with the same id came before, and a device of the space has taken it out since. No server has anything of it that it could sign
        /// for, so this is no proof that it was ever stored. Example: a mail server sends a mail and the answer gets lost. Before it sends the mail
        /// again, the phone of its reader has filed it.
        ///
        /// Only somebody with a grant for this request hears it. Whoever has nothing but its address hears [`Dropped::Already`], as if the file lay there,
        /// because it is not for him to know when somebody reads it.
        9 TakenOut,
    }
}

header! {
    /// For [`Dropped::Now`] and [`Dropped::Already`] the body is a [`DropReceipts`].
    RequestUploadAnswer {
        1 must outcome: Dropped,
    }
}

header! {
    /// Which servers have the parts of the file, as [`crate::verbs::PackReceipts`] says it for a pack. Example: the server that takes mail in deletes a mail
    /// on its own disk only when enough servers have signed for it. It has a grant for this request, `Uploader`. A stranger gets an empty list, because
    /// the receipts name our servers.
    DropReceipts {
        1 must receipts: List<PackReceipt, 0, RECEIPTS_MOST>,
    }
}

impl Body for DropReceipts {
    fn check(&self) -> Result<(), Bad> {
        receipts_of_servers(self.receipts.as_slice())
    }
}

impl Ask for RequestUpload {
    const VERB: Verb = Verb::RequestUpload;
    type Answer = RequestUploadAnswer;

    fn right(&self) -> Right {
        Right::Drop
    }

    fn check(&self) -> Result<(), Bad> {
        if self.first == Setting::Is(self.drop) {
            return Err(Bad::NotAllowed { field: "first" });
        }
        Ok(())
    }

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.length.get())
    }
}

impl Answer for RequestUploadAnswer {
    fn body(&self) -> BodyLength {
        match self.outcome {
            Dropped::Now { .. } | Dropped::Already { .. } => BodyLength::UpTo(DropReceipts::MOST),
            Dropped::IdTaken
            | Dropped::Over
            | Dropped::TooManyFiles
            | Dropped::TooManyBytes
            | Dropped::OtherSender
            | Dropped::NoFirst
            | Dropped::TakenOut => BodyLength::None,
        }
    }
}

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

impl InboxListAnswer {
    /// The place that the next question names, out of the body of this answer. Nothing when this was the last part.
    ///
    /// # Errors
    ///
    /// The files are not in order, one of them stood in a part before or belongs to another space or request than the question, or more is to come
    /// after a part without any.
    pub fn next(&self, asked: &InboxList, body: &Inbox) -> Result<Option<AfterDrop>, Bad> {
        body.check()?;
        let files = body.files.as_slice();
        let is_asked = |file: &InboxFile| match asked.of {
            InboxOf::Everything => true,
            InboxOf::Space { space } => file.space == space,
            InboxOf::Request { request } => file.request == request,
        };
        if !files.iter().all(is_asked) {
            return Err(Bad::NotAllowed { field: "files" });
        }
        let after = match asked.after {
            AfterDrop::Start => None,
            AfterDrop::Drop { request, drop } => Some((request, drop)),
        };
        let next = self
            .rest
            .next(files.iter().map(InboxFile::place), after, "files")?;
        Ok(next.map(|(request, drop)| AfterDrop::Drop { request, drop }))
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
        /// The first piece of its file, when it is a later one.
        8 must first: Setting<DropId>,
    }
}

impl InboxFile {
    /// Where the file stands in the list.
    const fn place(&self) -> (RequestId, DropId) {
        (self.request, self.drop)
    }
}

header! {
    /// The body of the answer to `inbox_list`, in the order of the requests and of the ids of the files.
    Inbox {
        1 must files: List<InboxFile, 0, INBOX_MOST>,
    }
}

impl Body for Inbox {
    fn check(&self) -> Result<(), Bad> {
        let files = self.files.as_slice();
        if files.is_sorted_by(|one, next| one.place() < next.place()) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "files" })
        }
    }
}

impl Ask for InboxList {
    const VERB: Verb = Verb::InboxList;
    type Answer = InboxListAnswer;

    /// [`InboxOf::Everything`] names no space. There the node looks for the space of each request by itself whether he may change it, and leaves out
    /// the others.
    fn right(&self) -> Right {
        match self.of {
            InboxOf::Everything => Right::Own,
            InboxOf::Space { .. } | InboxOf::Request { .. } => Right::Change,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match (self.of, self.after) {
            (InboxOf::Request { request: of }, AfterDrop::Drop { request, .. })
                if of != request =>
            {
                Err(Bad::NotAllowed { field: "after" })
            }
            (InboxOf::Everything | InboxOf::Space { .. } | InboxOf::Request { .. }, _) => Ok(()),
        }
    }
}

impl Answer for InboxListAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Inbox::MOST)
    }
}
