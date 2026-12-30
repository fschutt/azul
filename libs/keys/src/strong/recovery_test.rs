//! The ways back: the paper code, the contacts and their cards, the two key pairs of a way. The keys are
//! made from fixed seeds and are throw-away test keys. The derivation runs in the cheap form that only
//! tests have; the form of the programs runs once.

use super::recovery::*;
use super::*;
use crate::envelope::RecoveryMethod;
use crate::ids::{AccountId, MemberId};
use crate::seam::{FailingEntropy, SeededEntropy};
use azul_crypto::sig::{sign, verify};

const LIGHT: WayForm = WayForm::ForTests;
/// The name of a signed text that exists only here.
const DOMAIN: &str = "azlin-test-entry-v1";

fn member() -> MemberId {
    MemberId::from_bytes([7u8; 16])
}

fn owner() -> WayOwner {
    WayOwner { account: AccountId::from_bytes([1u8; 16]), member: member() }
}

fn code_ctx() -> Ctx {
    Ctx::recovery(&member(), RecoveryMethod::Code)
}

fn share_ctx() -> Ctx {
    Ctx::recovery(&member(), RecoveryMethod::Share)
}

struct Party {
    bundle: KeyBundle,
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { bundle, keys, device: DeviceId::from_bytes([device; 16]) }
}

fn directory(parties: &[&Party]) -> MapStrongDirectory {
    let mut dir = MapStrongDirectory::new();
    for party in parties {
        dir.insert_active(party.device, party.keys.public().expect("public keys").verify);
    }
    dir
}

fn signer(party: &Party) -> Signer<'_> {
    Signer { device: &party.device, keys: &party.keys }
}

fn public_of(party: &Party) -> StrongPublic {
    party.keys.public().expect("public keys")
}

fn code(seed: u64) -> StrongCode {
    StrongCode::generate(&mut SeededEntropy::from_u64(seed)).expect("a code")
}

fn contacts(seed: u64) -> ContactsSecret {
    ContactsSecret::generate(&mut SeededEntropy::from_u64(seed)).expect("a secret")
}

fn code_keys(seed: u64) -> WayKeys {
    WayKeys::of_code(&Policy::strongest(), &code(seed), &owner(), LIGHT).expect("the keys of a code")
}

fn contact_keys(seed: u64) -> WayKeys {
    WayKeys::of_contacts(&Policy::strongest(), &contacts(seed), &owner(), LIGHT).expect("the keys of the contacts")
}

// ---------------------------------------------------------------------------------------------
// The code
// ---------------------------------------------------------------------------------------------

#[test]
fn a_code_has_52_symbols_in_13_groups_and_reads_back() {
    let c = code(1);
    let text = c.to_text();
    assert_eq!(text.len(), CODE_SYMBOLS + CODE_SYMBOLS / GROUP_SYMBOLS - 1);
    assert_eq!(text.split('-').count(), 13);
    assert!(text.split('-').all(|group| group.len() == GROUP_SYMBOLS));
    assert!(c.ct_eq(&StrongCode::parse(&text).expect("reads back")));
    // The way a person types it: lower case, spaces, no hyphens.
    let typed = text.to_lowercase().replace('-', " ");
    assert!(c.ct_eq(&StrongCode::parse(&typed).expect("reads back")));
    assert!(!c.ct_eq(&code(2)));
}

#[test]
fn the_text_of_two_known_codes_is_fixed() {
    let zero = StrongCode::from_secret(Secret::from_bytes([0u8; CODE_BYTES]));
    assert_eq!(&**zero.to_text(), "0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000");
    // 256 one bits: 51 symbols of 31 (Z), then one bit and four padding bits (16, G).
    let ones = StrongCode::from_secret(Secret::from_bytes([0xFFu8; CODE_BYTES]));
    assert_eq!(&**ones.to_text(), "ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZG");
    // O is 0 for a person who types it.
    let typed = StrongCode::parse(&"O".repeat(CODE_SYMBOLS)).expect("reads");
    assert!(typed.ct_eq(&zero));
}

#[test]
fn a_text_of_the_wrong_length_character_or_padding_is_refused() {
    let zeros = |n: usize| "0".repeat(n);
    assert_eq!(StrongCode::parse(&zeros(51)).err(), Some(StrongError::Crypto(CryptoError::Malformed("code-length"))));
    assert_eq!(StrongCode::parse(&zeros(53)).err(), Some(StrongError::Crypto(CryptoError::Malformed("code-length"))));
    assert_eq!(StrongCode::parse("").err(), Some(StrongError::Crypto(CryptoError::Malformed("code-length"))));
    // U is no symbol.
    assert_eq!(StrongCode::parse(&format!("{}U", zeros(51))).err(), Some(StrongError::Crypto(CryptoError::Malformed("code-character"))));
    // The last symbol holds one bit of the code and four padding bits: H is 17 and sets a padding bit.
    assert_eq!(StrongCode::parse(&format!("{}H", zeros(51))).err(), Some(StrongError::Crypto(CryptoError::Malformed("code-padding"))));
    assert!(StrongCode::parse(&format!("{}G", zeros(51))).is_ok());
    // A text over the cap is refused before it is read.
    assert!(matches!(StrongCode::parse(&" ".repeat(300)), Err(StrongError::Crypto(_))));
}

#[test]
fn a_code_draws_32_bytes_and_a_failing_source_makes_none() {
    let mut ent = SeededEntropy::from_u64(3);
    StrongCode::generate(&mut ent).expect("a code");
    assert_eq!(ent.drawn(), CODE_BYTES);
    assert!(matches!(StrongCode::generate(&mut FailingEntropy::after(CODE_BYTES - 1)), Err(StrongError::Entropy(_))));
    assert_eq!(format!("{:?}", code(1)), "StrongCode(***)");
}

// ---------------------------------------------------------------------------------------------
// The keys of a way
// ---------------------------------------------------------------------------------------------

#[test]
fn the_salt_is_made_from_the_numbers_of_the_account_and_the_member() {
    // Computed with the HMAC of Python: HKDF-SHA-512 under the salt "azul-crypto/1 kdf", over the form
    // (1), the account (16 times 1), the member (16 times 7) and the word, each with its length.
    let hex = |way: Way| {
        let salt = salt_of(&owner(), way, WayForm::One).expect("a salt");
        salt.iter().map(|byte| format!("{byte:02x}")).collect::<String>()
    };
    assert_eq!(hex(Way::Code), "972d80e762349a4f2fa2c67d3f2bf7a24a33f402f29b6449ecfa5e446f7b0561");
    assert_eq!(hex(Way::Contacts), "4bcd74aafb5863739830fbb0ac9770c27e2d69c342c69b3031a6daa41ab76748");
    assert_eq!(salt_of(&owner(), Way::Code, WayForm::One).expect("a salt").len(), SALT_BYTES);
}

#[test]
fn the_same_code_in_another_account_for_another_member_or_as_another_way_gives_other_keys() {
    let policy = Policy::strongest();
    let public = |keys: WayKeys| keys.public().expect("public halves");
    let hers = public(code_keys(5));
    assert_eq!(public(code_keys(5)), hers, "the same code gives the same keys on every device");
    let elsewhere = WayOwner { account: AccountId::from_bytes([2u8; 16]), ..owner() };
    let somebody = WayOwner { member: MemberId::from_bytes([8u8; 16]), ..owner() };
    for other in [elsewhere, somebody] {
        let keys = public(WayKeys::of_code(&policy, &code(5), &other, LIGHT).expect("keys"));
        assert_ne!(keys.seal, hers.seal);
        assert_ne!(keys.sign, hers.sign);
    }
    // The same 32 bytes as the secret of the contacts.
    let theirs = public(contact_keys(5));
    assert_ne!(theirs.seal, hers.seal);
    assert_ne!(theirs.sign, hers.sign);
    assert_ne!(public(code_keys(6)).seal, hers.seal);
}

#[test]
fn the_form_of_today_costs_half_a_gigabyte_and_makes_keys() {
    let cost = WayForm::One.cost();
    assert_eq!((cost.memory_kib, cost.passes, cost.lanes), (512 * 1024, 3, 4));
    assert!(!cost.below_floor(&Policy::strongest().limits));
    let real = WayKeys::of_code(&Policy::strongest(), &code(5), &owner(), WayForm::One).expect("keys");
    assert_ne!(real.public().expect("public halves"), code_keys(5).public().expect("public halves"));
    // A policy that forbids so much memory gives an error and no weaker key.
    let mut small = Policy::strongest();
    small.limits.max_kdf_memory_kib = 1024;
    let refused = WayKeys::of_code(&small, &code(5), &owner(), WayForm::One);
    assert!(matches!(refused, Err(StrongError::Crypto(CryptoError::CostOutOfRange { .. }))));
}

#[test]
fn a_way_signs_and_only_its_own_public_half_verifies_it() {
    let policy = Policy::strongest();
    let keys = code_keys(5);
    let mut ent = SeededEntropy::from_u64(1);
    let set = sign(&policy, keys.signing_keys(), DOMAIN, b"let this laptop in", &mut EntropyRng::new(&mut ent)).expect("signed");
    let says = |way: &WayKeys, text: &[u8]| verify(&policy, &way.public().expect("public halves").sign, DOMAIN, text, &set);
    assert!(matches!(says(&keys, b"let this laptop in"), Verdict::Verified(_)));
    assert!(matches!(says(&keys, b"let that laptop in"), Verdict::Unverified(_)));
    assert!(matches!(says(&code_keys(6), b"let this laptop in"), Verdict::Unverified(_)));
    assert!(matches!(says(&contact_keys(5), b"let this laptop in"), Verdict::Unverified(_)));
}

#[test]
fn the_key_of_the_person_goes_to_a_way_and_comes_back_with_it() {
    let policy = Policy::strongest();
    let laptop = party(1, 1);
    let anna = party(2, 0);
    let dir = directory(&[&laptop]);
    for keys in [code_keys(5), contact_keys(9)] {
        let to = keys.public().expect("public halves");
        let sealed = seal_to_way(&policy, &anna.bundle, &member(), &to, &signer(&laptop), &mut SeededEntropy::from_u64(9)).expect("sealed");
        assert_eq!(sealed.header().expect("a header").suite, STRONG_SUITE);
        assert!(sealed.to_bytes().len() < 8192);
        let back = StrongEnvelope::from_bytes(&policy, &sealed.to_bytes()).expect("reads back");
        let opened = open_with_way(&policy, &back, &keys, &public_of(&anna), &dir, VerifyAt::Now).expect("opens");
        assert_eq!(opened.to_plaintext().expose(), anna.bundle.to_plaintext().expose());
        assert!(!format!("{keys:?}").contains("seed"));
    }
}

#[test]
fn a_wrong_code_another_way_and_another_member_do_not_open() {
    let policy = Policy::strongest();
    let laptop = party(1, 1);
    let anna = party(2, 0);
    let dir = directory(&[&laptop]);
    let to = code_keys(5).public().expect("public halves");
    let sealed = seal_to_way(&policy, &anna.bundle, &member(), &to, &signer(&laptop), &mut SeededEntropy::from_u64(9)).expect("sealed");
    let open = |keys: &WayKeys| open_with_way(&policy, &sealed, keys, &public_of(&anna), &dir, VerifyAt::Now).err();
    assert!(matches!(open(&code_keys(6)), Some(StrongError::Crypto(_))));
    assert_eq!(open(&contact_keys(5)), Some(StrongError::CtxMismatch));
    let somebody = WayOwner { member: MemberId::from_bytes([8u8; 16]), ..owner() };
    let theirs = WayKeys::of_code(&policy, &code(5), &somebody, LIGHT).expect("keys");
    assert_eq!(open(&theirs), Some(StrongError::CtxMismatch));
}

#[test]
fn a_key_that_the_log_does_not_name_is_refused() {
    let policy = Policy::strongest();
    let laptop = party(1, 1);
    let (old, new) = (party(2, 0), party(3, 0));
    let dir = directory(&[&laptop]);
    let keys = code_keys(5);
    let to = keys.public().expect("public halves");
    // A server hands out the envelope of last year. It is genuine, and it is not the key of today.
    let last_year = seal_to_way(&policy, &old.bundle, &member(), &to, &signer(&laptop), &mut SeededEntropy::from_u64(9)).expect("sealed");
    let refused = open_with_way(&policy, &last_year, &keys, &public_of(&new), &dir, VerifyAt::Now);
    assert_eq!(refused.err(), Some(StrongError::Key(KeyError::BundleMismatch)));
}

#[test]
fn the_device_that_signed_is_checked_before_the_cipher() {
    let policy = Policy::strongest();
    let laptop = party(1, 1);
    let anna = party(2, 0);
    let to = code_keys(5).public().expect("public halves");
    let sealed = seal_to_way(&policy, &anna.bundle, &member(), &to, &signer(&laptop), &mut SeededEntropy::from_u64(9)).expect("sealed");
    // The code is wrong on purpose: the answer has to be the one about the device.
    let open = |dir: &MapStrongDirectory| open_with_way(&policy, &sealed, &code_keys(6), &public_of(&anna), dir, VerifyAt::Now).err();
    assert_eq!(open(&MapStrongDirectory::new()), Some(StrongError::Directory(DirectoryError::Unknown)));
    let mut revoked = directory(&[&laptop]);
    revoked.revoke(&laptop.device);
    assert_eq!(open(&revoked), Some(StrongError::Directory(DirectoryError::Revoked)));
    let stranger = party(4, 1);
    assert!(matches!(open(&directory(&[&stranger])), Some(StrongError::Unverified(_))));
}

// ---------------------------------------------------------------------------------------------
// The sets
// ---------------------------------------------------------------------------------------------

fn way(keys: &WayKeys) -> WayPublic {
    keys.public().expect("public halves")
}

#[test]
fn a_set_has_one_or_two_ways_with_keys_of_their_own() {
    let (paper, friends) = (way(&code_keys(5)), way(&contact_keys(6)));
    let set = |ways: Vec<WayPublic>| WaySet::new(SetNumber(1), ways);
    assert!(set(vec![paper.clone()]).is_ok());
    assert!(set(vec![paper.clone(), friends.clone()]).is_ok());
    assert_eq!(set(vec![]), Err(StrongError::Ways(WaysError::NoWay)));
    assert_eq!(set(vec![paper.clone(), way(&code_keys(6))]), Err(StrongError::Ways(WaysError::Twice(Way::Code))));
    // The contacts with the keys of the paper: one key alone is enough for the refusal.
    let same_seal = WayPublic { seal: paper.seal.clone(), ..friends.clone() };
    let same_sign = WayPublic { sign: paper.sign.clone(), ..friends };
    for wrong in [same_seal, same_sign] {
        assert_eq!(set(vec![paper.clone(), wrong]), Err(StrongError::Ways(WaysError::SameKey(Way::Contacts))));
    }
    let mut broken = paper;
    broken.seal.bytes.truncate(10);
    assert!(matches!(set(vec![broken]), Err(StrongError::Crypto(_))));
}

#[test]
fn the_sets_that_wait_have_higher_numbers_and_new_keys() {
    let set = |number: u32, seed: u64| WaySet::new(SetNumber(number), vec![way(&code_keys(seed))]).expect("a set");
    let standing = StandingWays::new(set(3, 5), vec![set(4, 6), set(5, 7)]).expect("sets");
    let numbers: Vec<u32> = standing.all().map(|(number, _)| number.0).collect();
    assert_eq!(numbers, vec![3, 4, 5]);
    for taken in [2, 3] {
        let refused = StandingWays::new(set(3, 5), vec![set(taken, 6)]);
        assert_eq!(refused, Err(StrongError::Ways(WaysError::Number(SetNumber(taken)))));
    }
    assert_eq!(StandingWays::new(set(3, 5), vec![set(4, 6), set(4, 7)]), Err(StrongError::Ways(WaysError::Number(SetNumber(4)))));
    // "A new set" with the old code would leave the old paper alive.
    assert_eq!(StandingWays::new(set(3, 5), vec![set(4, 5)]), Err(StrongError::Ways(WaysError::SameKey(Way::Code))));
    let many = (0..=MOST_WAITING_SETS as u32).map(|n| set(4 + n, 6 + u64::from(n))).collect();
    assert_eq!(StandingWays::new(set(3, 5), many), Err(StrongError::Ways(WaysError::TooManyWaiting(MOST_WAITING_SETS + 1))));
}

// ---------------------------------------------------------------------------------------------
// The shares
// ---------------------------------------------------------------------------------------------

fn pick(shares: &[ContactShare], indexes: &[usize]) -> Vec<ContactShare> {
    indexes
        .iter()
        .map(|i| ContactShare::from_bytes(&shares[*i].to_bytes()).expect("a copy"))
        .collect()
}

#[test]
fn any_two_of_three_shares_give_the_secret_back() {
    let c = contacts(11);
    let mut ent = SeededEntropy::from_u64(12);
    let shares = split(&c, 2, 3, &mut ent).expect("a split");
    assert_eq!(ent.drawn(), CODE_BYTES);
    assert_eq!(shares.len(), 3);
    assert_eq!(shares.iter().map(ContactShare::x).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(shares.iter().all(|s| s.k() == 2 && s.n() == 3 && s.split_id() == shares[0].split_id()));
    for pair in [[0, 1], [0, 2], [1, 2], [2, 0]] {
        let back = combine(&pick(&shares, &pair)).expect("a recombination");
        assert!(back.ct_eq(&c), "shares {pair:?}");
    }
    assert!(combine(&shares).expect("all three").ct_eq(&c));
}

#[test]
fn a_larger_threshold_needs_that_many() {
    let c = contacts(13);
    let mut ent = SeededEntropy::from_u64(14);
    let shares = split(&c, 3, 5, &mut ent).expect("a split");
    assert_eq!(ent.drawn(), CODE_BYTES * 2);
    assert!(combine(&pick(&shares, &[0, 2, 4])).expect("three").ct_eq(&c));
    assert_eq!(combine(&pick(&shares, &[0, 2])).err(), Some(StrongError::Code(RecoveryError::NotEnough)));
    // The most shares: index 255 exists.
    let many = split(&c, 2, 255, &mut SeededEntropy::from_u64(15)).expect("255 shares");
    assert_eq!(many.len(), 255);
    assert!(combine(&pick(&many, &[16, 254])).expect("two").ct_eq(&c));
}

#[test]
fn a_bad_set_of_shares_is_refused_for_its_own_reason() {
    let c = contacts(11);
    let shares = split(&c, 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");
    assert_eq!(combine(&[]).err(), Some(StrongError::Code(RecoveryError::NotEnough)));
    assert_eq!(combine(&pick(&shares, &[0])).err(), Some(StrongError::Code(RecoveryError::NotEnough)));
    assert_eq!(combine(&pick(&shares, &[1, 1])).err(), Some(StrongError::Code(RecoveryError::DuplicateShare)));

    // Shares of another secret are another split.
    let other = split(&contacts(21), 2, 3, &mut SeededEntropy::from_u64(22)).expect("a split");
    let mixed = [pick(&shares, &[0]).remove(0), pick(&other, &[1]).remove(0)];
    assert_eq!(combine(&mixed).err(), Some(StrongError::Code(RecoveryError::MixedSplits)));

    // A mistyped share is found by the check value, before any key derivation.
    let mut bytes = shares[1].to_bytes().to_vec();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x10;
    let mistyped = ContactShare::from_bytes(&bytes).expect("a layout");
    let set = [pick(&shares, &[0]).remove(0), mistyped];
    assert_eq!(combine(&set).err(), Some(StrongError::Code(RecoveryError::CheckMismatch)));
}

#[test]
fn a_split_that_cannot_be_made_is_an_error_and_a_failing_source_makes_no_share() {
    let c = contacts(11);
    let mut ent = SeededEntropy::from_u64(12);
    for (k, n) in [(1u8, 3u8), (0, 3), (4, 3), (2, 1)] {
        assert_eq!(split(&c, k, n, &mut ent).err(), Some(StrongError::Code(RecoveryError::BadSplit)), "{k} of {n}");
    }
    assert_eq!(ent.drawn(), 0);
    assert!(matches!(split(&c, 2, 3, &mut FailingEntropy::after(CODE_BYTES - 1)), Err(StrongError::Entropy(_))));
}

#[test]
fn a_share_is_39_bytes_and_a_bad_one_is_an_error() {
    let shares = split(&contacts(11), 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");
    let bytes = shares[0].to_bytes();
    assert_eq!(bytes.len(), 39);
    let again = ContactShare::from_bytes(&bytes).expect("reads back");
    assert_eq!((again.x(), again.k(), again.n()), (1, 2, 3));
    for length in 0..bytes.len() {
        assert!(ContactShare::from_bytes(&bytes[..length]).is_err(), "cut at {length}");
    }
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert!(ContactShare::from_bytes(&longer).is_err());
    let mut zero_index = bytes.to_vec();
    zero_index[0] = 0;
    assert_eq!(ContactShare::from_bytes(&zero_index).err(), Some(StrongError::Code(RecoveryError::ShareIndex)));
    let mut threshold_one = bytes.to_vec();
    threshold_one[1] = 1;
    assert_eq!(ContactShare::from_bytes(&threshold_one).err(), Some(StrongError::Code(RecoveryError::BadShare)));
    let mut over_count = bytes.to_vec();
    over_count[1] = 4;
    assert_eq!(ContactShare::from_bytes(&over_count).err(), Some(StrongError::Code(RecoveryError::BadShare)));
    // The debug form names the index and the split and no byte of the value.
    let shown = format!("{:?}", shares[0]);
    assert!(shown.starts_with("ContactShare(x = 1, 2 of 3, split "));
    assert!(shown.ends_with("y ***)"));
}

#[test]
fn a_share_goes_to_a_contact_and_only_that_contact_opens_it() {
    let policy = Policy::strongest();
    let owner = party(1, 1);
    let contact = party(2, 2);
    let stranger = party(3, 3);
    let dir = directory(&[&owner]);
    let c = contacts(11);
    let shares = split(&c, 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");

    let sealed = seal_share(&policy, &shares[0], &public_of(&contact).kem, &share_ctx(), &signer(&owner), &mut SeededEntropy::from_u64(13)).expect("sealed");
    assert_eq!(sealed.header().expect("a header").suite, STRONG_SUITE);
    let opened = open_share(&policy, &sealed, &contact.keys, &share_ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_bytes().as_slice(), shares[0].to_bytes().as_slice());

    assert!(matches!(open_share(&policy, &sealed, &stranger.keys, &share_ctx(), &dir, VerifyAt::Now), Err(StrongError::Crypto(_))));
    // The context of the code is not the share's, and another member's share context is another.
    let wrong_method = open_share(&policy, &sealed, &contact.keys, &code_ctx(), &dir, VerifyAt::Now);
    assert_eq!(wrong_method.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
    let elsewhere = Ctx::recovery(&MemberId::from_bytes([8u8; 16]), RecoveryMethod::Share);
    assert_eq!(open_share(&policy, &sealed, &contact.keys, &elsewhere, &dir, VerifyAt::Now).err(), Some(StrongError::CtxMismatch));
    // A share is not sealed for the context of the code.
    let outcome = seal_share(&policy, &shares[0], &public_of(&contact).kem, &code_ctx(), &signer(&owner), &mut FailingEntropy::after(0));
    assert_eq!(outcome.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
}

#[test]
fn a_card_reads_back_and_a_changed_one_is_found() {
    let secret = contacts(11);
    let shares = split(&secret, 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");
    let card = shares[1].to_card();
    let id: String = shares[1].split_id().iter().map(|byte| format!("{byte:02x}")).collect();
    assert!(card.starts_with(&format!("azlin-card:1:2:2:3:{id}:")), "x, k, n, the split");
    let again = ContactShare::from_card(&format!("  {}\n", card.as_str())).expect("reads back");
    assert_eq!(again.to_bytes().as_slice(), shares[1].to_bytes().as_slice());

    // One wrong symbol in the value: the card reads, and the secret that comes out is refused.
    let last_group = card.len() - 4;
    let other = if &card[last_group..=last_group] == "7" { "8" } else { "7" };
    let mistyped = format!("{}{other}{}", &card[..last_group], &card[last_group + 1..]);
    let wrong = ContactShare::from_card(&mistyped).expect("a card");
    let set = [pick(&shares, &[0]).remove(0), wrong];
    assert_eq!(combine(&set).err(), Some(StrongError::Code(RecoveryError::CheckMismatch)));

    let value = card.rsplit(':').next().expect("a value").to_string();
    for (text, why) in [
        (String::new(), RecoveryError::TextPrefix),
        (format!("azlin-card:2:2:2:3:{id}:{value}"), RecoveryError::TextPrefix),
        (format!("azlin-card:1:02:2:3:{id}:{value}"), RecoveryError::TextDigit),
        (format!("azlin-card:1:256:2:3:{id}:{value}"), RecoveryError::TextDigit),
        (format!("azlin-card:1:0:2:3:{id}:{value}"), RecoveryError::ShareIndex),
        (format!("azlin-card:1:2:1:3:{id}:{value}"), RecoveryError::BadShare),
        ("azlin-card:1:2:2:3".to_string(), RecoveryError::TextLength),
        (format!("azlin-card:1:2:2:3:{}:{value}", id.replace(|c: char| c.is_ascii_hexdigit(), "g")), RecoveryError::TextDigit),
        ("a".repeat(1000), RecoveryError::TextTooLong),
    ] {
        assert_eq!(ContactShare::from_card(&text).err(), Some(StrongError::Code(why)), "{text}");
    }
}

#[test]
fn the_shares_of_the_contacts_do_not_give_the_paper_code() {
    let policy = Policy::strongest();
    let laptop = party(1, 1);
    let anna = party(2, 0);
    let dir = directory(&[&laptop]);
    let paper = code_keys(5);
    let secret = contacts(31);
    let friends = WayKeys::of_contacts(&policy, &secret, &owner(), LIGHT).expect("keys");
    // Two friends put their cards together, all of what they have.
    let cards: Vec<String> = split(&secret, 2, 3, &mut SeededEntropy::from_u64(32)).expect("a split").iter().map(|s| s.to_card().to_string()).collect();
    let shares = [0, 2].map(|i| ContactShare::from_card(&cards[i]).expect("a card"));
    let together = combine(&shares).expect("the secret of the contacts");
    let theirs = WayKeys::of_contacts(&policy, &together, &owner(), LIGHT).expect("keys");
    assert_eq!(way(&theirs), way(&friends), "they have their own way");

    // The envelope for the paper stays closed for them, and what they sign does not count as the paper.
    let sealed = seal_to_way(&policy, &anna.bundle, &member(), &way(&paper), &signer(&laptop), &mut SeededEntropy::from_u64(9)).expect("sealed");
    assert!(open_with_way(&policy, &sealed, &paper, &public_of(&anna), &dir, VerifyAt::Now).is_ok());
    assert!(open_with_way(&policy, &sealed, &theirs, &public_of(&anna), &dir, VerifyAt::Now).is_err());
    let read_as_code = StrongCode::from_secret(Secret::from_bytes(*Secret::<CODE_BYTES>::generate(&mut SeededEntropy::from_u64(31)).expect("bytes").expose()));
    let tried = WayKeys::of_code(&policy, &read_as_code, &owner(), LIGHT).expect("keys");
    assert!(open_with_way(&policy, &sealed, &tried, &public_of(&anna), &dir, VerifyAt::Now).is_err(), "typed as if it were the code");
    let mut ent = SeededEntropy::from_u64(1);
    let set = sign(&policy, theirs.signing_keys(), DOMAIN, b"let this laptop in", &mut EntropyRng::new(&mut ent)).expect("signed");
    assert!(matches!(verify(&policy, &way(&paper).sign, DOMAIN, b"let this laptop in", &set), Verdict::Unverified(_)));
}
