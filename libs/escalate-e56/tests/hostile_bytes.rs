//! Damaged and made-up bytes at every reader that a stranger reaches. Each reader has two answers: a refusal, or
//! something that is written back to the same bytes. A third one, bytes that say one thing here and another thing
//! there, is where somebody gets in.

use azlin_enroll::join_code::JoinCode;
use azlin_escalate_e2::people::{party, Keys, Passkey};
use azlin_escalate_e56::damage::damaged;
use azlin_escalate_e56::{bytes_of, check, Dice, Fault};
use azlin_linkkit::page::{NewKeys, PageLink, PassError};
use azlin_linkkit::LinkUrl;
use azlin_linkpass::{Challenge, Record};
use azlin_regbase::{new_key_suite, DropId, LeaderTime, RequestId, SealPublic};
use azlin_requests::{open, seal, FileSecret, Folder, Head, Mail, Rest, SentName, What};
use azlin_seams::{hash48, DeviceId};
use azlin_webauthn::{says_yes, Assertion, Party};
use azul_crypto::kem::{kem_keygen_from_seed, KemPublic, KemSecret};
use azul_crypto::pwhash::KdfCost;
use azul_crypto::{seal as envelope, Policy};

/// A link in somebody's mail, with every kind of damage. What is still read as a link is written back as the same
/// link, and neither a refusal nor a log line has its key.
#[test]
fn a_damaged_link_is_refused_or_is_a_link() -> Result<(), Fault> {
    let mut dice = Dice::new(5_301);
    let names = ["abcdefghijkl", "offer-2027"];
    let key = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
    let mut read = 0;
    for name in names {
        let good = format!("https://drive.example.com/l/{name}#{key}");
        for case in damaged(good.as_bytes(), &mut dice)? {
            let text = String::from_utf8_lossy(&case.bytes);
            match LinkUrl::parse(&text) {
                Ok(link) => {
                    read += 1;
                    let again = LinkUrl::parse(&link.to_text()).map_err(Fault::at(&case.how))?;
                    check(&case.how, again == link)?;
                    let shown = format!("{link:?}");
                    let end = link.to_text();
                    let secret = end.rsplit('#').next().unwrap_or_default();
                    check("the key is not printed", !shown.contains(secret))?;
                }
                Err(why) => {
                    let shown = format!("{why} {why:?}");
                    check("the refusal has no text", !shown.contains("BwcH"))?;
                }
            }
        }
    }
    check("some damage makes another link", read > 0)
}

/// The same for the link to a page, whose end somebody can write as he likes: it says how much work the browser of
/// the visitor has to do for the password.
#[test]
fn a_damaged_page_link_is_refused_or_is_one() -> Result<(), Fault> {
    let mut dice = Dice::new(5_302);
    let page = "https://pages.example.com/open.html";
    let keys = NewKeys::new(None, &mut dice).map_err(Fault::at("a page link"))?;
    let link = keys.link("https://bucket.example.com/list?sig=a+b&x=1%202", false);
    let good = link.to_text(page).map_err(Fault::at("a page link"))?;
    let with_password = format!("{}&p={}.65536.3.1", good.as_str(), "07".repeat(16));
    for good in [good.as_str(), with_password.as_str()] {
        PageLink::parse(good).map_err(Fault::at("the good one"))?;
        for case in damaged(good.as_bytes(), &mut dice)? {
            let text = String::from_utf8_lossy(&case.bytes);
            let Ok(link) = PageLink::parse(&text) else {
                continue;
            };
            let written = link.to_text(page).map_err(Fault::at(&case.how))?;
            let again = PageLink::parse(&written).map_err(Fault::at(&case.how))?;
            check(&case.how, again == link)?;
        }
    }
    Ok(())
}

/// Whoever makes the link says how long the browser works for a password. A number that would stop the computer of the
/// visitor is refused before the work begins.
#[test]
fn a_page_link_cannot_ask_for_all_the_work_there_is() -> Result<(), Fault> {
    let mut dice = Dice::new(5_303);
    let keys = NewKeys::new(None, &mut dice).map_err(Fault::at("a page link"))?;
    let good = keys
        .link("https://bucket.example.com/list", false)
        .to_text("https://pages.example.com/open.html")
        .map_err(Fault::at("a page link"))?;
    let salt = "07".repeat(16);
    let most = u32::MAX;
    for cost in [
        format!("{most}.1.1"),
        format!("65536.{most}.1"),
        format!("65536.1.{most}"),
        format!("{most}.{most}.{most}"),
        String::from("0.0.0"),
        String::from("65536.0.1"),
        String::from("4294967296.1.1"),
        String::from("-1.1.1"),
        String::from("65536.1.1.1"),
    ] {
        let text = format!("{}&p={salt}.{cost}", good.as_str());
        let refused = match PageLink::parse(&text) {
            Err(_) => true,
            Ok(link) => matches!(link.list_key(Some("apfel baum")), Err(PassError::Crypto(_))),
        };
        check(&format!("the cost {cost}"), refused)?;
    }
    Ok(())
}

/// What a server keeps for a password, and what it tells whoever asks: every row that is read has one way to be
/// written.
#[test]
fn a_record_has_one_way_to_be_written() -> Result<(), Fault> {
    let mut dice = Dice::new(5_304);
    let record =
        Record::of_nobody(&bytes_of(&mut dice)?, b"abcdefghijkl").map_err(Fault::at("a record"))?;
    for case in damaged(&record.to_bytes(), &mut dice)? {
        if let Ok(read) = Record::from_bytes(&case.bytes) {
            check(&case.how, read.to_bytes() == case.bytes)?;
        }
    }
    let challenge = Challenge {
        salt: bytes_of(&mut dice)?,
        cost: KdfCost {
            memory_kib: 65_536,
            passes: 3,
            lanes: 1,
        },
    };
    for case in damaged(&challenge.to_bytes(), &mut dice)? {
        if let Ok(read) = Challenge::from_bytes(&case.bytes) {
            check(&case.how, read.to_bytes().as_slice() == case.bytes)?;
        }
    }
    Ok(())
}

/// A new laptop shows its keys as squares. A reflection on the screen or a letter that was copied wrongly never gives
/// the keys of another laptop.
#[test]
fn a_damaged_code_of_a_new_device_is_never_another_device() -> Result<(), Fault> {
    let mut dice = Dice::new(5_305);
    let code = JoinCode {
        device: DeviceId::generate(dice.entropy()).map_err(Fault::at("the id of a device"))?,
        keys: Keys::draw(&mut dice)?.public.columns().clone(),
        chip: None,
    };
    let bytes = code.to_bytes();
    let read = JoinCode::from_bytes(&bytes).map_err(Fault::at("the good one"))?;
    check("the good one", read == code)?;
    for case in damaged(&bytes, &mut dice)? {
        if let Ok(read) = JoinCode::from_bytes(&case.bytes) {
            check(&case.how, read.to_bytes() == case.bytes)?;
        }
    }
    let text = code.squares().map_err(Fault::at("the squares"))?.join("\n");
    for case in damaged(text.as_bytes(), &mut dice)? {
        let text = String::from_utf8_lossy(&case.bytes);
        if let Ok(read) = JoinCode::from_text(&text) {
            check(&case.how, read == code)?;
        }
    }
    Ok(())
}

/// A request for files, with the key that only the devices of its space have.
struct Request {
    public: SealPublic,
    secret: KemSecret,
    request: RequestId,
    drop: DropId,
}

impl Request {
    fn draw(dice: &mut Dice) -> Result<Request, Fault> {
        let seed = bytes_of(dice)?;
        let (public, secret) = kem_keygen_from_seed(new_key_suite(), &seed)
            .map_err(Fault::at("the key of a request"))?;
        Ok(Request {
            public: SealPublic::new(public.suite, public.bytes)
                .map_err(Fault::at("the key of a request"))?,
            secret,
            request: RequestId::from_bytes(bytes_of(dice)?),
            drop: DropId::from_bytes(bytes_of(dice)?),
        })
    }

    /// What the seal is bound to: the request and the id of the file.
    fn place(&self) -> Vec<u8> {
        [
            b"azlin-azd2".as_slice(),
            self.request.as_bytes(),
            self.drop.as_bytes(),
        ]
        .concat()
    }

    /// The bytes inside the seal.
    fn inside(&self, sealed: &[u8]) -> Result<Vec<u8>, Fault> {
        envelope::open(&Policy::strongest(), &self.secret, &self.place(), sealed)
            .map(|inside| inside.to_vec())
            .map_err(Fault::at("a seal of our own"))
    }

    /// Seals any bytes, as everybody can who has the address of the request.
    fn seal_anything(&self, inside: &[u8], dice: &mut Dice) -> Result<Vec<u8>, Fault> {
        let key = KemPublic {
            suite: self.public.suite(),
            bytes: self.public.keys().to_vec(),
        };
        envelope::seal_to(&Policy::strongest(), &key, &self.place(), inside, dice)
            .map_err(Fault::at("a seal of a stranger"))
    }
}

/// One file of each kind that a sender can send.
fn heads(dice: &mut Dice) -> Result<[Head; 3], Fault> {
    let secret =
        |dice: &mut Dice| FileSecret::draw(dice).map_err(Fault::at("the secret of a file"));
    let name = SentName::new("offer.pdf").map_err(Fault::at("a name"))?;
    Ok([
        Head::First {
            what: What::File { name },
            more: Some(secret(dice)?),
        },
        Head::First {
            what: What::Mail(Mail::new(
                LeaderTime::from_secs(1_800_000_000),
                Folder::Other(String::from("Offers/2027")),
                &[String::from("$Seen")],
                Some("info@example.com"),
            )),
            more: None,
        },
        Head::Next {
            first: DropId::from_bytes(bytes_of(dice)?),
            secret: secret(dice)?,
            number: 2,
            rest: Rest::Last,
        },
    ])
}

/// Whoever holds the bytes on their way, a server for example, changes something in them.
#[test]
fn a_sealed_file_that_was_changed_does_not_open() -> Result<(), Fault> {
    let mut dice = Dice::new(5_306);
    let (policy, here) = (Policy::strongest(), Request::draw(&mut dice)?);
    let place = (&here.request, &here.drop);
    let [head, ..] = heads(&mut dice)?;
    let sealed = seal(&policy, &here.public, place, &head, b"%PDF", &mut dice)
        .map_err(Fault::at("a file"))?;
    let opened = open(&policy, &here.secret, place, &sealed).map_err(Fault::at("the good one"))?;
    check("the good one", opened.head == head)?;
    check("what is in it", opened.contents() == b"%PDF")?;
    for case in damaged(&sealed, &mut dice)? {
        let opened = open(&policy, &here.secret, place, &case.bytes);
        check(&case.how, opened.is_err())?;
    }
    Ok(())
}

/// The sender himself is the stranger. He seals bytes that no program of ours writes, and the seal is good. The device
/// of the person opens it, and either finds no file in it or one that says the same when it is written again.
#[test]
fn a_good_seal_around_bad_bytes_is_no_file() -> Result<(), Fault> {
    let mut dice = Dice::new(5_307);
    let (policy, here) = (Policy::strongest(), Request::draw(&mut dice)?);
    let place = (&here.request, &here.drop);
    let mut refused = 0;
    for head in heads(&mut dice)? {
        let good = seal(&policy, &here.public, place, &head, b"%PDF", &mut dice)
            .map_err(Fault::at("a file"))?;
        let inside = here.inside(&good)?;
        for case in damaged(&inside, &mut dice)? {
            let sealed = here.seal_anything(&case.bytes, &mut dice)?;
            let Ok(opened) = open(&policy, &here.secret, place, &sealed) else {
                refused += 1;
                continue;
            };
            let contents = opened.contents();
            let again = seal(
                &policy,
                &here.public,
                place,
                &opened.head,
                contents,
                &mut dice,
            )
            .map_err(Fault::at(&case.how))?;
            check(&case.how, here.inside(&again)? == case.bytes)?;
        }
    }
    check("most of it is no file", refused > 200)
}

/// An answer of a passkey is good for the bytes that the person saw, and for no others.
#[test]
fn a_changed_answer_of_a_passkey_says_nothing() -> Result<(), Fault> {
    let mut dice = Dice::new(5_308);
    let passkey = Passkey::draw(&mut dice)?;
    let (_, key) = passkey.listed()?;
    let asked = hash48("azlin-escalate-e56", &[b"let my phone in"]);
    let answer = passkey.yes(&asked)?;
    let ours = party();
    let for_us = Party {
        rp_id: &ours.name,
        origins: &ours.origins,
    };
    let (chip, client, signature) = (
        answer.authenticator_data.as_bytes(),
        answer.client_data.as_bytes(),
        answer.signature.as_bytes(),
    );
    let holds = |auth_data: &[u8], client_data_json: &[u8], signature_der: &[u8]| {
        let answer = Assertion {
            auth_data,
            client_data_json,
            signature_der,
        };
        says_yes(key.as_bytes(), &answer, asked.as_bytes(), &for_us).is_ok()
    };
    check("the good one", holds(chip, client, signature))?;
    for case in damaged(chip, &mut dice)? {
        let what = format!("the chip: {}", case.how);
        check(&what, !holds(&case.bytes, client, signature))?;
    }
    for case in damaged(client, &mut dice)? {
        let what = format!("the browser: {}", case.how);
        check(&what, !holds(chip, &case.bytes, signature))?;
    }
    for case in damaged(signature, &mut dice)? {
        let what = format!("the signature: {}", case.how);
        check(&what, !holds(chip, client, &case.bytes))?;
    }
    Ok(())
}
