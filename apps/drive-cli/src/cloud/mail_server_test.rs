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

fn stands(first: u8, last: u8, apps: &[u8]) -> MailServerStands {
    let mut request = [first; 16];
    request[15] = last;
    MailServerStands {
        request: RequestId::from_bytes(request),
        apps: apps.iter().map(|n| MemberId::from_bytes([*n; 16])).collect(),
    }
}

/// AzWorkspace shows the first eight digits. A wrong server that is taken out stores no mail any more, so the digits have to mean one alone.
#[test]
fn a_mail_server_is_named_by_the_first_digits_of_its_request() {
    let servers = [stands(0x4a, 1, &[1]), stands(0x5b, 1, &[2]), stands(0x5b, 2, &[3])];
    assert_eq!(named(&servers, "4a4a4a4a").unwrap(), servers[0].request);
    assert_eq!(named(&servers, "4A4A4A4A4A").unwrap(), servers[0].request);
    assert_eq!(named(&servers, &servers[2].request.to_string()).unwrap(), servers[2].request);
    for wrong in ["", "4a4a", "4a4a4a4b", "5b5b5b5b", "all of them"] {
        assert!(named(&servers, wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_list_says_what_is_left_of_a_server() {
    let addresses = ["example.de", "example.org"].map(|domain| MailAddress::of(domain, None).unwrap());
    let servers = [stands(0x4a, 1, &[1]), stands(0x5b, 1, &[]), stands(0x6c, 1, &[2, 3])];
    let (value, text) = list(&servers, &AddressIs::At(addresses.into()));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "mail server 4a4a4a4a");
    assert!(lines[1].starts_with("mail server 5b5b5b5b, without a key") && lines[2].contains("older key"), "{text}");
    assert_eq!(value["mail_servers"][2]["servers"].as_array().map(Vec::len), Some(2));
    assert!(lines[3].contains("example.de at mail.example.de") && lines[4].contains("example.org at mail.example.org"), "{text}");
    assert_eq!(value["addresses"][1]["send"]["port"], 465);
    let (value, text) = list(&[], &AddressIs::Nowhere);
    assert!(text.starts_with("no mail server") && value["addresses"] == json!([]));
}

/// "No mail server any more" would be wrong while another domain still has one.
#[test]
fn the_server_of_one_domain_goes_and_the_answer_names_it() {
    assert!(not_found(Some("example.org")).contains("a mail server of example.org any more"));
    assert!(not_found(None).contains("a mail server any more"));
    let left = AddressIs::At(vec![MailAddress::of("example.de", None).unwrap()]);
    assert_eq!(found(&left), "AzMail finds the server of example.de at mail.example.de\n");
    assert_eq!(found(&AddressIs::Nowhere), "");
}

/// A host alone would be written for no domain, and AzMail would not know whose it is.
#[test]
fn the_address_is_read_before_anything_is_done() {
    let read = |words: &[&str]| {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        address_in(&Args::parse(&words).unwrap())
    };
    assert_eq!(read(&["mail-server"]).unwrap(), None);
    let found = read(&["mail-server", "--domain", "example.org", "--host", "mx.example.org"]).unwrap().unwrap();
    assert_eq!((found.domain.as_str(), found.read.host.as_str(), found.read.port), ("example.org", "mx.example.org", 993));
    let elsewhere = &["mail-server", "--domain", "example.org", "--host", "mx.example.net"][..];
    for wrong in [&["mail-server", "--host", "mx.example.org"][..], &["mail-server", "--domain", "203.0.113.7"][..], elsewhere] {
        assert!(read(wrong).is_err(), "{wrong:?}");
    }
}
