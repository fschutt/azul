//! The question of a right as bytes. It stands in the log of the metadata group, so every server
//! has to read the same out of it.

use azlin_contract::native::Right;
use azlin_creds::{AppPerms, AppScope, LinkRef, LogRef, RequestRef, Scope, Scopes};
use azlin_keys::UnixTime;
use azlin_regbase::{
    AccountId, CredentialNonce, DeviceId, DropId, KeyEpoch, LogName, MemberId, MetaGroupId,
    ObjectName, Place, PolicyEpoch, RepositoryName, RequestId, SpaceId,
};
use azlin_seams::{ByteCount, ChainSeq, Hash48, RestoreEpoch};
use azlin_wire::ids::UploadId;

use crate::canon::{from_slice, to_vec, Canon};
use crate::check::{About, Asker, Known, Part, Places, Reach, SignedWith, Whether, Who};

const SPACE: SpaceId = SpaceId::from_bytes([5; 16]);

fn place(seq: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: Hash48::from_bytes([9; 48]),
        restores: RestoreEpoch::new(2),
    }
}

fn known(reach: Reach) -> Known {
    Known {
        who: Who {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([2; 16]),
            device: match &reach {
                Reach::AllOfThePerson => Some(DeviceId::from_bytes([3; 16])),
                Reach::Only(_) => None,
            },
        },
        nonce: CredentialNonce::from_bytes([6; 16]),
        signed_with: SignedWith {
            group: MetaGroupId::new(1),
            epoch: KeyEpoch::new(4),
        },
        rules: PolicyEpoch::new(7),
        place: place(58),
        reach,
        since: UnixTime::from_secs(1_799_996_400),
        until: UnixTime::from_secs(1_800_000_000),
        signed_in: Some(UnixTime::from_secs(1_799_990_000)),
    }
}

fn scopes() -> Scopes {
    let app = |space, perms| {
        Scope::App(AppScope {
            space: SpaceId::from_bytes([space; 16]),
            perms,
        })
    };
    let scopes = vec![
        app(8, AppPerms::READ.union(AppPerms::WRITE)),
        app(5, AppPerms::MANAGE),
        Scope::LinkRead {
            link: LinkRef::from_bytes([1; 16]),
        },
        Scope::RequestUpload {
            request: RequestRef::from_bytes([2; 16]),
        },
        Scope::LogAppend {
            log: LogRef::from_bytes([3; 16]),
        },
        Scope::Recovering,
        Scope::AppItself,
    ];
    Scopes::new(scopes).expect("six scopes")
}

/// The value is read as it was written, and no shorter or longer row of bytes is taken for it.
fn there_and_back<T: Canon + PartialEq + std::fmt::Debug>(value: &T) {
    let bytes = to_vec(value);
    assert_eq!(from_slice::<T>(&bytes).as_ref(), Ok(value));
    for end in 0..bytes.len() {
        assert!(from_slice::<T>(&bytes[..end]).is_err(), "{value:?}: {end}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert!(from_slice::<T>(&longer).is_err(), "{value:?}");
}

#[test]
fn every_question_is_read_as_it_was_written() {
    let askers = [
        Asker::Known(Box::new(known(Reach::AllOfThePerson))),
        Asker::Known(Box::new(known(Reach::Only(scopes())))),
        Asker::Stranger,
        Asker::OtherNode,
    ];
    let name = RepositoryName::parse("log/00000000000000a7-3f9c").expect("a name");
    let request = RequestId::from_bytes([7; 16]);
    let drop = DropId::from_bytes([8; 16]);
    let account = AccountId::from_bytes([1; 16]);
    let abouts = [
        About::Account,
        About::Space(SPACE),
        About::Object(SPACE, ObjectName::Repository { name }),
        About::Object(SPACE, ObjectName::Drop { request, drop }),
        About::Part(
            SPACE,
            ObjectName::Drop { request, drop },
            Part {
                from: ByteCount::new(4_096),
                much: Some(ByteCount::new(1)),
            },
        ),
        About::Part(
            SPACE,
            ObjectName::Drop { request, drop },
            Part {
                from: ByteCount::ZERO,
                much: None,
            },
        ),
        About::Log(SPACE, LogName::from_bytes([10; 16])),
        About::Upload(UploadId::from_bytes([9; 16])),
        About::Request(request),
        About::Link([1, 2, 3, 4, 5, 6, 7, 8]),
        About::Invitation {
            account,
            member: MemberId::from_bytes([2; 16]),
        },
        About::NewAccount {
            account,
            voucher: None,
        },
        About::NewAccount {
            account,
            voucher: Some(Hash48::from_bytes([11; 48])),
        },
        About::Members(SPACE),
        About::Orders(SPACE),
        About::NewSpace(SPACE),
    ];
    for asker in &askers {
        for about in &abouts {
            there_and_back(&Whether {
                asker: asker.clone(),
                right: Right::Change,
                about: about.clone(),
            });
        }
    }
    for right in Right::ALL.iter().copied() {
        there_and_back(&right);
    }
    there_and_back(&Places::default());
    there_and_back(&Places {
        team: Some(place(58)),
        space: Some(place(0)),
    });
}

/// Two servers that read one list of scopes in two ways would not agree on a right.
#[test]
fn scopes_have_one_form_only() {
    let reach = Reach::Only(scopes());
    let bytes = to_vec(&reach);
    let mut twice = bytes.clone();
    // the tag, then the count in eight bytes
    twice[8] += 1;
    twice.push(5);
    assert!(from_slice::<Reach>(&bytes).is_ok());
    assert!(from_slice::<Reach>(&twice).is_err(), "one scope two times");

    let mut many = vec![2];
    many.extend(u64::MAX.to_be_bytes());
    assert!(
        from_slice::<Reach>(&many).is_err(),
        "no memory is taken for it"
    );
}
