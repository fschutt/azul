use super::*;

fn receipt() -> Receipt {
    Receipt {
        epoch: 5,
        bucket: 2,
        chunk: [9; 16],
        pos: 1,
        disk: 3,
        len: 100,
        blake3: [7; 32],
        sig: [0; 64],
    }
}

/// Every way a request can fail, and what it says of the write it carried: a request that left and has no usable answer is never "not
/// stored", and one that never left or was refused is never "not known".
#[test]
fn a_write_without_an_answer_is_not_known_and_one_that_never_left_is_not_stored() {
    use azlin_proto::outcome::MayHaveApplied;
    let remote = |status: u16| ClusterError::Remote(status, "why".into());
    let not_known = [
        ClusterError::Unreachable("reset".into()),
        ClusterError::Timeout("rpc".into()),
        ClusterError::Decode("short".into()),
        remote(500),
        remote(502),
        remote(503),
    ];
    for error in not_known {
        assert!(error.may_have_applied(), "{error}");
        let said = error.to_string();
        let wrote = Wrote::<Receipt>::failed(error);
        assert!(matches!(wrote, Wrote::NotKnown(_)), "{said}: {wrote:?}");
    }
    let not_stored = [
        ClusterError::Unsent("refused".into()),
        ClusterError::UnknownNode(3),
        remote(400),
        remote(403),
        remote(404),
        remote(408),
        remote(413),
        remote(429),
    ];
    for error in not_stored {
        assert!(!error.may_have_applied(), "{error}");
        let said = error.to_string();
        let wrote = Wrote::<Receipt>::failed(error);
        assert!(matches!(wrote, Wrote::NotStored(_)), "{said}: {wrote:?}");
    }
}

/// Only the answer that carries a receipt is a stored shard, and each of the others says where the shard goes next.
#[test]
fn only_an_answer_with_a_receipt_is_stored() {
    assert_eq!(
        Wrote::answered(PutReply::Stored(receipt())),
        Wrote::Stored(receipt())
    );
    let others = [
        (
            PutReply::StaleMap {
                epoch: 6,
                hash: MapHash::from_bytes([1; 48]),
            },
            Again::NewerMap,
        ),
        (PutReply::NotCandidate, Again::OtherDisk),
        (PutReply::Full, Again::OtherDisk),
        (PutReply::Busy("queue".into()), Again::SameDisk),
        (PutReply::Conflict { blake3: [2; 32] }, Again::OtherDisk),
    ];
    for (reply, next) in others {
        match Wrote::answered(reply.clone()) {
            Wrote::NotStored(why) => assert_eq!(why.again(), next, "{reply:?}"),
            other => panic!("{reply:?} became {other:?}"),
        }
    }
    let odd = Wrote::here(Err("bytes against their hash".into()));
    assert!(matches!(odd, Wrote::NotStored(NotStored::OwnDisk(_))));
}
