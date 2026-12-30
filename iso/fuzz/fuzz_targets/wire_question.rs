#![no_main]
//! What a storage node reads of somebody it does not know: the first bytes of a stream, the header of a question, and the bodies that
//! are written like a header. None of them ends the node, and what it takes is written back byte for byte: so a question has one
//! spelling, and what was signed or named by its hash is what was read.
use azlin_contract::native::{RequestPrefix, Verb, REQUEST_PREFIX_BYTES};
use azlin_wire::body::Body;
use azlin_wire::head::Header;
use azlin_wire::question::{room, Question};
use azlin_wire::verbs::{
    HelloBody, NewHead, Record, Records, SignedPromote, SpaceChange, Stripe, WatchWish, WrappedKeys,
};
use libfuzzer_sys::fuzz_target;

/// As the door reads a stream: the prefix, then as many bytes as it says, and never more than the verb can have.
fn stream(data: &[u8]) {
    let Ok(prefix) = RequestPrefix::parse(data) else {
        return;
    };
    let Ok(length) = room(&prefix) else { return };
    let end = REQUEST_PREFIX_BYTES + length;
    let Some(header) = data.get(REQUEST_PREFIX_BYTES..end) else {
        return;
    };
    let Ok(question) = Question::decode(prefix.verb, header) else {
        return;
    };
    let again = question.start().expect("what was read can be written");
    assert_eq!(again, data[..end], "two spellings of one question");
}

/// The verb out of one byte, so that the fuzzer does not have to find the numbers of the table first.
fn header(which: u8, header: &[u8]) {
    let verb = Verb::ALL[usize::from(which) % Verb::ALL.len()];
    let Ok(question) = Question::decode(verb, header) else {
        return;
    };
    let again = question.encode().expect("what was read can be written");
    assert_eq!(again, header, "two spellings of one header");
    // the node asks both before it does anything else
    let _ = (question.right(), question.body());
}

fn plain<H: Header>(bytes: &[u8]) {
    let Ok(body) = H::decode(bytes) else { return };
    let again = body.encode().expect("what was read can be written");
    assert_eq!(again, bytes, "two spellings of one body");
}

fn checked<B: Body>(bytes: &[u8]) {
    let Ok(body) = B::read(bytes) else { return };
    let again = body.write().expect("what was read can be written");
    assert_eq!(again, bytes, "two spellings of one body");
}

const BODIES: &[fn(&[u8])] = &[
    plain::<HelloBody>,
    plain::<Record>,
    plain::<WatchWish>,
    checked::<NewHead>,
    checked::<Records>,
    checked::<SignedPromote>,
    checked::<SpaceChange>,
    checked::<Stripe>,
    checked::<WrappedKeys>,
];

fuzz_target!(|data: &[u8]| {
    stream(data);
    if let [which, bytes @ ..] = data {
        header(*which, bytes);
        BODIES[usize::from(*which) % BODIES.len()](bytes);
    }
});
