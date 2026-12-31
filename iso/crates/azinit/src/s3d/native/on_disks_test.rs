use azlin_proto::raft::QuotaCheck;
use azlin_proto::units::ByteSize;

use super::*;

fn body(session: Option<[u8; 16]>) -> BodyWritten {
    BodyWritten {
        chunks: Vec::new(),
        md5: String::new(),
        sha256: String::new(),
        size: ByteSize::new(5),
        session,
        receipts: Vec::new(),
        quota: QuotaCheck::of_quota(Some(ByteSize::gib(1))),
    }
}

/// RED when an upload begins with a body that has no session. Its commit gets lost, the client asks again, and the group takes the same bytes for
/// those of somebody else.
#[test]
fn a_body_without_a_session_is_no_upload() {
    let whole = OnDisks::of(body(Some([7; 16]))).expect("it has a session");
    assert_eq!(whole.session(), [7; 16]);
    let back = OnDisks::of(body(None)).expect_err("it has none");
    assert_eq!(back.size, ByteSize::new(5));
}
