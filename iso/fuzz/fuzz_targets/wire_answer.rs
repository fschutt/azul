#![no_main]
//! What a client reads of a storage node that may be broken or taken over: the status, the header of an answer or of a refusal.
//! No answer ends the client or makes it take more memory than its verb can have, and what it takes is written back byte for byte.
use azlin_contract::native::{ResponsePrefix, RESPONSE_PREFIX_BYTES};
use azlin_wire::head::Header;
use azlin_wire::question::{Answer, Answered};
use azlin_wire::verbs::*;
use libfuzzer_sys::fuzz_target;

fn answer<A: Answer>(data: &[u8]) {
    let Ok(prefix) = ResponsePrefix::parse(data) else {
        return;
    };
    let Ok(length) = Answered::<A>::room(&prefix) else {
        return;
    };
    let end = RESPONSE_PREFIX_BYTES + length;
    let Some(header) = data.get(RESPONSE_PREFIX_BYTES..end) else {
        return;
    };
    let Ok(answered) = Answered::<A>::decode(prefix.status, header) else {
        return;
    };
    let answered = answered.to_check();
    assert_eq!(answered.status(), prefix.status);
    let again = answered.start().expect("what was read can be written");
    assert_eq!(again, data[..end], "two spellings of one answer");
}

/// A document in the body of an answer.
fn document<H: Header>(bytes: &[u8]) {
    let Ok(document) = H::decode(bytes) else {
        return;
    };
    let again = document.encode().expect("what was read can be written");
    assert_eq!(again, bytes, "two spellings of one document");
}

/// The answer of each question. The first byte says to which one the bytes belong: a client knows what it asked.
const ANSWERS: &[fn(&[u8])] = &[
    answer::<DeviceEnrollBeginAnswer>,
    answer::<EntitlementPutAnswer>,
    answer::<EntryAdded>,
    answer::<HeadGetAnswer>,
    answer::<HeadListAnswer>,
    answer::<HeadSetAnswer>,
    answer::<HelloAnswer>,
    answer::<HoldSetAnswer>,
    answer::<InboxListAnswer>,
    answer::<KeysAddAnswer>,
    answer::<LinkCreateAnswer>,
    answer::<LinkListAnswer>,
    answer::<LinkLoginAnswer>,
    answer::<LinkResolveAnswer>,
    answer::<LinkRevokeAnswer>,
    answer::<LinkUpdateAnswer>,
    answer::<LockGetAnswer>,
    answer::<LockSetAnswer>,
    answer::<LogAppendAnswer>,
    answer::<LogGetAnswer>,
    answer::<MapGetAnswer>,
    answer::<MemberAssertAnswer>,
    answer::<MemberGetAnswer>,
    answer::<ObjectDeleteAnswer>,
    answer::<ObjectGetAnswer>,
    answer::<ObjectListAnswer>,
    answer::<ObjectLocateAnswer>,
    answer::<ObjectRestoreAnswer>,
    answer::<ObjectVerifyAnswer>,
    answer::<PackCancelAnswer>,
    answer::<PackCommitAnswer>,
    answer::<PackPutAnswer>,
    answer::<PingAnswer>,
    answer::<PriceListAnswer>,
    answer::<PushRegisterAnswer>,
    answer::<ReplicaStatusAnswer>,
    answer::<ReplicateStreamAnswer>,
    answer::<RequestUploadAnswer>,
    answer::<RestoreAsOfAnswer>,
    answer::<SessionRefreshAnswer>,
    answer::<ShardForwardAnswer>,
    answer::<ShardPutAnswer>,
    answer::<SpaceChainGetAnswer>,
    answer::<SpaceKeyGetAnswer>,
    answer::<SpacePromoteAnswer>,
    answer::<TeamLogGetAnswer>,
    answer::<WatchAnswer>,
    document::<Deletions>,
    document::<WatchNews>,
];

fuzz_target!(|data: &[u8]| {
    if let [which, bytes @ ..] = data {
        ANSWERS[usize::from(*which) % ANSWERS.len()](bytes);
    }
});
