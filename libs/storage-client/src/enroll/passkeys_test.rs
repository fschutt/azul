//! A person sets up a passkey and takes one out. The people are those of `company_test.rs`: Anna has a passkey, and Carol has none.

use azlin_seams::{AccountKind, Stamp};
use azlin_teamlog::A_DAY;
use azlin_webauthn::{
    NewPasskeyAnswer, NewPasskeyQuestion, PasskeyAnswer, PasskeyQuestion, WebauthnError, COSE_ES256,
};
use azul_crypto::compat::{base64url_nopad, es256_signature_to_der, sha256, Es256Key};

use super::{NewPasskey, NoPasskey, Passkey, Passkeys, PasskeysWait};
use crate::enroll::{
    company_test::{at, drawn, Company, ANNAS, DAY, HOUR, LATER},
    stop, AdminOrder, Inside, Needs, Sooner, ToAsk,
};

/// The person touched the sensor, and the chip saw who it was.
const VERIFIED: u8 = 0x05;
/// Somebody touched it, and nobody knows who.
const TOUCHED: u8 = 0x01;

/// A sensor with a passkey that it is about to make.
struct Sensor {
    number: u8,
    /// How the program is called that asks.
    program: &'static str,
    saw: u8,
}

impl Sensor {
    const fn new(number: u8) -> Sensor {
        Sensor {
            number,
            program: "https://azlin.io",
            saw: VERIFIED,
        }
    }

    fn key(&self) -> Es256Key {
        Es256Key::from_secret(&[self.number; 32]).unwrap()
    }

    fn client_data(&self, kind: &str, challenge: &[u8]) -> Vec<u8> {
        let (asked, program) = (base64url_nopad(challenge), self.program);
        format!(r#"{{"type":"{kind}","challenge":"{asked}","origin":"{program}"}}"#).into_bytes()
    }

    fn auth_data(&self, party: &str) -> Vec<u8> {
        let mut data = sha256(party.as_bytes()).to_vec();
        data.push(self.saw);
        data.extend_from_slice(&0_u32.to_be_bytes());
        data
    }

    fn makes(&self, asked: &NewPasskeyQuestion) -> NewPasskeyAnswer {
        /// `SubjectPublicKeyInfo` of a P-256 key, up to the point (RFC 5480).
        const BEFORE_THE_POINT: [u8; 26] = [
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        NewPasskeyAnswer {
            passkey: vec![0x70, self.number],
            key: [BEFORE_THE_POINT.as_slice(), self.key().public_sec1()].concat(),
            algorithm: COSE_ES256,
            client_data: self.client_data("webauthn.create", &asked.challenge),
            auth_data: self.auth_data(&asked.party),
        }
    }

    fn says_yes(&self, asked: &PasskeyQuestion) -> PasskeyAnswer {
        let client_data = self.client_data("webauthn.get", &asked.challenge);
        let auth_data = self.auth_data(&asked.party);
        let signed = [auth_data.as_slice(), &sha256(&client_data)].concat();
        PasskeyAnswer {
            passkey: vec![0x70, self.number],
            signature: es256_signature_to_der(&self.key().sign(&signed).unwrap()).unwrap(),
            client_data,
            auth_data,
        }
    }
}

fn draw(inside: &Inside<'_>) -> Result<NewPasskey, NoPasskey> {
    NewPasskey::draw(inside, "carol@example.com", &mut drawn(80))
}

/// Carol sets up a passkey on her phone.
fn sets_up(inside: &Inside<'_>, sensor: &Sensor) -> AdminOrder {
    let new = draw(inside).unwrap();
    let made = new.made(&sensor.makes(new.question())).unwrap();
    made.add(inside, &mut drawn(81)).unwrap()
}

impl Company {
    fn on_carols_phone<T>(&self, now: Stamp, does: impl FnOnce(&Inside<'_>) -> T) -> T {
        self.servers.read_on(self.carols(), now, does)
    }

    fn carol_sends(&mut self, order: &AdminOrder, now: Stamp) {
        let change = self.on_carols_phone(now, |inside| order.change(inside).unwrap());
        self.servers.take(&change, now);
    }
}

fn ids(sensors: &[Sensor]) -> Vec<Vec<u8>> {
    sensors
        .iter()
        .map(|sensor| vec![0x70, sensor.number])
        .collect()
}

fn counting(inside: &Inside<'_>) -> Vec<Vec<u8>> {
    let count = Passkeys::of(inside).unwrap().count;
    count.iter().map(|id| id.as_bytes().to_vec()).collect()
}

/// Nothing confirms the first one, so it waits for a day. The second one is confirmed by the first and counts at once.
#[test]
fn the_first_passkey_waits_and_confirms_the_second_one() {
    let mut company = Company::of(AccountKind::Team);
    let (first, second) = (Sensor::new(7), Sensor::new(8));
    let now = at(LATER);
    let until = now.checked_add(A_DAY).unwrap();
    let order = company.on_carols_phone(now, |inside| sets_up(inside, &first));
    company.on_carols_phone(now, |inside| {
        let waits = Needs::Time {
            until,
            sooner: Sooner::WithPasskeys,
        };
        assert_eq!(order.needs(inside), Ok(waits));
        // The new passkey cannot say yes to itself.
        assert_eq!(order.to_ask(inside), Ok(ToAsk::SheHasNone));
    });
    company.carol_sends(&order, now);
    company.on_carols_phone(at(LATER + HOUR), |inside| {
        let stands = Passkeys::of(inside).unwrap();
        assert!(stands.count.is_empty());
        assert_eq!(stands.waits.map(|waits| waits.until), Some(until));
    });

    let now = at(LATER + DAY);
    let order = company.on_carols_phone(now, |inside| {
        assert_eq!(counting(inside), ids(&[Sensor::new(7)]));
        let new = draw(inside).unwrap();
        assert_eq!(new.question().has, ids(&[Sensor::new(7)]));
        let order = sets_up(inside, &second);
        let ToAsk::Her(question) = order.to_ask(inside).unwrap() else {
            panic!("the first passkey is not asked");
        };
        assert_eq!(question.may_answer, ids(&[Sensor::new(7)]));
        let confirmed = order.answered(inside, first.says_yes(&question)).unwrap();
        assert_eq!(confirmed.needs(inside), Ok(Needs::OnlySending));
        confirmed
    });
    company.carol_sends(&order, now);
    company.on_carols_phone(now, |inside| {
        assert_eq!(counting(inside), ids(&[first, second]));
    });
}

/// A program on Carol's phone has made a passkey of its own, and that list waits. When Carol sets one up, hers does not take the other one along,
/// and hers does not end the other one in silence. She hears that there is one, stops it, and goes on.
#[test]
fn a_list_that_waits_is_neither_taken_along_nor_ended_in_silence() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let of_a_program = company.on_carols_phone(now, |inside| sets_up(inside, &Sensor::new(9)));
    company.carol_sends(&of_a_program, now);

    let now = at(LATER + HOUR);
    let stops = company.on_carols_phone(now, |inside| {
        let refused = draw(inside).unwrap_err();
        let waits = Passkeys::of(inside).unwrap().waits.unwrap();
        assert_eq!(waits.new[0].as_bytes(), [0x70, 9]);
        assert_eq!(refused, NoPasskey::AnotherWaits { until: waits.until });
        let waiting = inside.log.waiting().next().unwrap().place;
        stop(&waiting, inside, &mut drawn(82)).unwrap()
    });
    company.carol_sends(&stops, now);
    let hers = company.on_carols_phone(now, |inside| sets_up(inside, &Sensor::new(10)));
    company.carol_sends(&hers, now);
    company.on_carols_phone(at(LATER + 2 * DAY), |inside| {
        assert_eq!(counting(inside), ids(&[Sensor::new(10)]));
    });
}

/// Anna's phone is stolen. She takes its passkey out without one, and that counts at once.
#[test]
fn a_passkey_goes_at_once_and_without_a_finger() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let order = company.on_the_phone(now, |inside| {
        let order = Passkey::take_out(&ANNAS.id(), inside, &mut drawn(83)).unwrap();
        assert_eq!(order.needs(inside), Ok(Needs::OnlySending));
        order
    });
    company.takes(&order, now);
    company.on_the_phone(now, |inside| {
        let none = Passkeys {
            count: Vec::new(),
            waits: None::<PasskeysWait>,
        };
        assert_eq!(Passkeys::of(inside), Ok(none));
        let again = Passkey::take_out(&ANNAS.id(), inside, &mut drawn(84));
        assert_eq!(again.unwrap_err(), NoPasskey::NoChange);
    });
}

/// A page of somebody else asked, nobody was seen, or the answer is an old one. None of these gets into a list.
#[test]
fn a_passkey_that_was_not_made_for_us_is_refused() {
    let company = Company::of(AccountKind::Team);
    company.on_carols_phone(at(LATER), |inside| {
        let new = draw(inside).unwrap();
        let of_a_page = Sensor {
            program: "https://azlin.io.example.com",
            ..Sensor::new(11)
        };
        let nobody_seen = Sensor {
            saw: TOUCHED,
            ..Sensor::new(11)
        };
        let mut old = new.question().clone();
        old.challenge[0] ^= 1;
        let mut of_another_domain = new.question().clone();
        of_another_domain.party = "example.com".to_owned();
        let sensor = Sensor::new(11);
        for (answer, why) in [
            (of_a_page.makes(new.question()), WebauthnError::Origin),
            (
                nobody_seen.makes(new.question()),
                WebauthnError::NotVerified,
            ),
            (sensor.makes(&old), WebauthnError::Challenge),
            (
                sensor.makes(&of_another_domain),
                WebauthnError::RelyingParty,
            ),
        ] {
            assert_eq!(new.made(&answer), Err(NoPasskey::Unusable(why)));
        }
        assert!(new.made(&sensor.makes(new.question())).is_ok());
    });
}
