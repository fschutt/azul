use azlin_client::{first::StorageAddress, Anchors};
use azlin_cluster_map::names::{LinkId, RootId};
use azlin_keys::OsEntropy;
use azlin_regbase::{new_key_suite, AccountId, DocumentKey, MemberId, RequestId, SealPublic};
use azlin_seams::SpaceId;
use azul_crypto::kem::kem_keygen_from_seed;

use super::*;

/// What the computer of the person makes is what the program on the server signs in with.
#[test]
fn the_line_has_the_key_with_which_the_server_signs_in() {
    let root = RootId::from_bytes([5; 48]);
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let public = key.public().clone();
    let (seal, _) = kem_keygen_from_seed(new_key_suite(), &[1; 32]).unwrap();
    let made = MailServer {
        storage: Anchors {
            root,
            cluster: Some("eu1".to_string()),
        },
        account: AccountId::from_bytes([2; 16]),
        member: MemberId::from_bytes([3; 16]),
        key,
        space: SpaceId::from_bytes([4; 16]),
        request: RequestId::from_bytes([6; 16]),
        seal_to: SealPublic::new(seal.suite, seal.bytes).unwrap(),
        request_is: RequestIs::New,
        old_key_counts: None,
    };
    let server = "203.0.113.7:12611".parse().unwrap();
    let address = StorageAddress::new(server, LinkId::from_bytes([7; 48]), root).unwrap();

    let line = line_of(address.to_string(), made).unwrap();
    let read = SetUp::read(&line).unwrap();

    // The file that the program for root writes from it.
    let file = json!({ "version": 2, "account": read.account.to_string(), "member": read.member.to_string(), "key": *read.key });
    let there = ServerKey::parse(file.to_string().as_bytes()).unwrap();
    assert_eq!(there.key.public(), &public);
    assert_eq!(read.drop.place.request, RequestId::from_bytes([6; 16]));
}

/// A line that nobody could use would leave a key in the account that nobody has. So the words are looked at first, and the server is let in
/// afterwards.
#[test]
fn what_the_server_shows_is_read_from_the_middle_of_a_copied_window() {
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let line = letter::sender_line(key.public());
    let copied = format!("root@mail:~# azdrive deliver key\n{line}root@mail:~# ");
    assert_eq!(letter::sender_from(&copied).as_ref(), Some(key.public()));
    for wrong in ["", "SENDER=", "SENDER=AAAA", &line["SENDER=".len()..], &line[..line.len() / 2]] {
        assert!(letter::sender_from(wrong).is_none(), "{wrong}");
    }
}
