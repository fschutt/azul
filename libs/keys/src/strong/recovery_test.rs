//! The recovery paths of the strong lane: the code of 256 bits, the wrap of the member key under
//! it, and the shares for contacts. The keys are made from fixed seeds and are throw-away test
//! keys. The cost of the key derivation is light (64 KiB) under a policy whose floor is lowered to
//! match; the floor of the default policy is tested on its own.

use super::recovery::*;
use super::*;
use crate::envelope::RecoveryMethod;
use crate::ids::MemberId;
use crate::seam::{FailingEntropy, SeededEntropy};
use azul_crypto::pwhash::KdfCost;

const LIGHT: KdfCost = KdfCost { memory_kib: 64, passes: 1, lanes: 1 };

fn light_policy() -> Policy {
    let mut policy = Policy::strongest();
    policy.limits.min_new_kdf_memory_kib = 64;
    policy
}

fn member() -> MemberId {
    MemberId::from_bytes([7u8; 16])
}

fn code_ctx() -> Ctx {
    Ctx::recovery(&member(), RecoveryMethod::Code)
}

fn share_ctx() -> Ctx {
    Ctx::recovery(&member(), RecoveryMethod::Share)
}

struct Party {
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { keys, device: DeviceId::from_bytes([device; 16]) }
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

fn kem_of_party(party: &Party) -> KemPublic {
    party.keys.public().expect("public keys").kem
}

fn code(seed: u64) -> StrongCode {
    StrongCode::generate(&mut SeededEntropy::from_u64(seed)).expect("a code")
}

const MEMBER_KEY: &[u8] = b"a member key of thirty-two bytes";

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

#[test]
fn the_check_value_is_the_first_four_bytes_of_its_derivation() {
    // The primitive has its own known-answer tests in azlin-crypto, so the role is the reference here.
    let bytes = [7u8; CODE_BYTES];
    let derived = blake3_derive_key("azlin 2026-12 strong recovery code check v1", &bytes);
    let c = StrongCode::from_secret(Secret::from_bytes(bytes));
    assert_eq!(c.check_value().as_slice(), &derived[..CHECK_BYTES]);
    assert_ne!(code(1).check_value(), code(2).check_value());
}

// ---------------------------------------------------------------------------------------------
// The wrap
// ---------------------------------------------------------------------------------------------

fn wrapped(policy: &Policy, device: &Party, c: &StrongCode) -> CodeWrap {
    wrap_with_code(policy, MEMBER_KEY, c, &code_ctx(), &LIGHT, &signer(device), &mut SeededEntropy::from_u64(9)).expect("a wrap")
}

#[test]
fn the_member_key_goes_under_the_code_and_comes_back_with_it() {
    let policy = light_policy();
    let device = party(1, 1);
    let dir = directory(&[&device]);
    let c = code(5);
    let wrap = wrapped(&policy, &device, &c);
    assert_eq!(wrap.envelope().header().expect("a header").suite, STRONG_SUITE);
    assert_eq!(wrap.envelope().sealed_len(), 1765);
    assert_eq!(wrap.cost(), &LIGHT);
    let opened = open_with_code(&policy, &wrap, &c, &code_ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(&**opened, MEMBER_KEY);

    // The bytes read back to the same wrap, which opens too.
    let bytes = wrap.to_bytes();
    assert!(bytes.len() < 8192);
    let again = CodeWrap::from_bytes(&policy, &bytes).expect("reads back");
    assert_eq!(again, wrap);
    assert_eq!(&**open_with_code(&policy, &again, &c, &code_ctx(), &dir, VerifyAt::Now).expect("opens"), MEMBER_KEY);
}

#[test]
fn a_wrong_code_a_wrong_context_and_a_changed_salt_do_not_open() {
    let policy = light_policy();
    let device = party(1, 1);
    let dir = directory(&[&device]);
    let c = code(5);
    let wrap = wrapped(&policy, &device, &c);

    let wrong = open_with_code(&policy, &wrap, &code(6), &code_ctx(), &dir, VerifyAt::Now);
    assert!(matches!(wrong, Err(StrongError::Crypto(_))));
    // The share context is not the code's.
    let other_method = open_with_code(&policy, &wrap, &c, &share_ctx(), &dir, VerifyAt::Now);
    assert_eq!(other_method.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
    // Another member's code context is refused before the key derivation.
    let elsewhere = Ctx::recovery(&MemberId::from_bytes([8u8; 16]), RecoveryMethod::Code);
    let other_member = open_with_code(&policy, &wrap, &c, &elsewhere, &dir, VerifyAt::Now);
    assert_eq!(other_member.err(), Some(StrongError::CtxMismatch));

    // A changed salt (the first byte after the magic and the version) gives another key.
    let mut bytes = wrap.to_bytes();
    bytes[5] ^= 1;
    let changed = CodeWrap::from_bytes(&policy, &bytes).expect("still a layout");
    assert!(matches!(open_with_code(&policy, &changed, &c, &code_ctx(), &dir, VerifyAt::Now), Err(StrongError::Crypto(_))));
}

#[test]
fn the_signer_is_checked_before_the_key_derivation() {
    let policy = light_policy();
    let device = party(1, 1);
    let c = code(5);
    let wrap = wrapped(&policy, &device, &c);

    // An unknown signer and a revoked one stop the call with the directory's answer, not with
    // the answer of a wrong code (the code here is wrong on purpose).
    let empty = MapStrongDirectory::new();
    let unknown = open_with_code(&policy, &wrap, &code(6), &code_ctx(), &empty, VerifyAt::Now);
    assert_eq!(unknown.err(), Some(StrongError::Directory(DirectoryError::Unknown)));
    let mut revoked = directory(&[&device]);
    revoked.revoke(&device.device);
    let outcome = open_with_code(&policy, &wrap, &code(6), &code_ctx(), &revoked, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Directory(DirectoryError::Revoked)));

    // Another device's keys do not verify a signature of this one.
    let stranger = party(2, 1);
    let outcome = open_with_code(&policy, &wrap, &c, &code_ctx(), &directory(&[&stranger]), VerifyAt::Now);
    assert!(matches!(outcome, Err(StrongError::Unverified(_))));
}

#[test]
fn a_new_slot_needs_the_floor_and_an_old_slot_below_it_still_opens() {
    let device = party(1, 1);
    let c = code(5);
    // The default policy asks 256 MiB for a new slot. The refusal comes before anything is drawn.
    let refused = wrap_with_code(&Policy::strongest(), MEMBER_KEY, &c, &code_ctx(), &LIGHT, &signer(&device), &mut FailingEntropy::after(0));
    assert!(matches!(refused, Err(StrongError::Crypto(azul_crypto::error::CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }))));

    // A slot made under a lower floor opens under the default policy: the floor is for new slots.
    let wrap = wrapped(&light_policy(), &device, &c);
    let dir = directory(&[&device]);
    assert_eq!(&**open_with_code(&Policy::strongest(), &wrap, &c, &code_ctx(), &dir, VerifyAt::Now).expect("opens"), MEMBER_KEY);
}

#[test]
fn a_cost_over_the_caps_is_refused_when_writing_and_when_opening() {
    let policy = light_policy();
    let device = party(1, 1);
    let c = code(5);
    let huge = KdfCost { memory_kib: policy.limits.max_kdf_memory_kib + 8, passes: 1, lanes: 1 };
    let refused = wrap_with_code(&policy, MEMBER_KEY, &c, &code_ctx(), &huge, &signer(&device), &mut SeededEntropy::from_u64(9));
    assert!(matches!(refused, Err(StrongError::Crypto(azul_crypto::error::CryptoError::CostOutOfRange { .. }))));

    // A stored wrap that names such a cost: the memory field is the four bytes after the salt.
    let wrap = wrapped(&policy, &device, &c);
    let mut bytes = wrap.to_bytes();
    let at = 4 + 1 + SALT_BYTES;
    bytes[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let greedy = CodeWrap::from_bytes(&policy, &bytes).expect("still a layout");
    let outcome = open_with_code(&policy, &greedy, &c, &code_ctx(), &directory(&[&device]), VerifyAt::Now);
    assert!(matches!(outcome, Err(StrongError::Crypto(azul_crypto::error::CryptoError::CostOutOfRange { .. }))));
}

#[test]
fn a_wrap_that_is_cut_anywhere_or_changed_in_its_frame_is_an_error() {
    let policy = light_policy();
    let device = party(1, 1);
    let wrap = wrapped(&policy, &device, &code(5));
    let bytes = wrap.to_bytes();
    for length in 0..bytes.len() {
        assert!(CodeWrap::from_bytes(&policy, &bytes[..length]).is_err(), "cut at {length}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(CodeWrap::from_bytes(&policy, &longer).is_err());
    let mut magic = bytes.clone();
    magic[0] ^= 1;
    assert_eq!(CodeWrap::from_bytes(&policy, &magic).err(), Some(StrongError::Malformed("code-magic")));
    let mut version = bytes;
    version[4] = 2;
    assert_eq!(CodeWrap::from_bytes(&policy, &version).err(), Some(StrongError::Malformed("code-version")));
}

#[test]
fn the_context_of_a_wrap_must_be_the_codes() {
    let policy = light_policy();
    let device = party(1, 1);
    let c = code(5);
    let outcome = wrap_with_code(&policy, MEMBER_KEY, &c, &share_ctx(), &LIGHT, &signer(&device), &mut FailingEntropy::after(0));
    assert_eq!(outcome.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
    let outcome = wrap_with_code(&policy, MEMBER_KEY, &c, &Ctx::member_key(&member()), &LIGHT, &signer(&device), &mut FailingEntropy::after(0));
    assert_eq!(outcome.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
    // No entropy, no wrap: the salt is the first draw.
    let outcome = wrap_with_code(&policy, MEMBER_KEY, &c, &code_ctx(), &LIGHT, &signer(&device), &mut FailingEntropy::after(0));
    assert!(matches!(outcome, Err(StrongError::Entropy(_))));
}

// ---------------------------------------------------------------------------------------------
// The shares
// ---------------------------------------------------------------------------------------------

fn pick(shares: &[CodeShare], indexes: &[usize]) -> Vec<CodeShare> {
    indexes
        .iter()
        .map(|i| CodeShare::from_bytes(&shares[*i].to_bytes()).expect("a copy"))
        .collect()
}

#[test]
fn any_two_of_three_shares_give_the_code_back() {
    let c = code(11);
    let mut ent = SeededEntropy::from_u64(12);
    let shares = split(&c, 2, 3, &mut ent).expect("a split");
    assert_eq!(ent.drawn(), CODE_BYTES);
    assert_eq!(shares.len(), 3);
    assert_eq!(shares.iter().map(CodeShare::x).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(shares.iter().all(|s| s.k() == 2 && s.n() == 3 && s.split_id() == &c.check_value()));
    for pair in [[0, 1], [0, 2], [1, 2], [2, 0]] {
        let back = combine(&pick(&shares, &pair)).expect("a recombination");
        assert!(back.ct_eq(&c), "shares {pair:?}");
    }
    assert!(combine(&shares).expect("all three").ct_eq(&c));
}

#[test]
fn a_larger_threshold_needs_that_many() {
    let c = code(13);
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
    let c = code(11);
    let shares = split(&c, 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");
    assert_eq!(combine(&[]).err(), Some(StrongError::Code(RecoveryError::NotEnough)));
    assert_eq!(combine(&pick(&shares, &[0])).err(), Some(StrongError::Code(RecoveryError::NotEnough)));
    assert_eq!(combine(&pick(&shares, &[1, 1])).err(), Some(StrongError::Code(RecoveryError::DuplicateShare)));

    // Shares of another code are another split.
    let other = split(&code(21), 2, 3, &mut SeededEntropy::from_u64(22)).expect("a split");
    let mixed = [pick(&shares, &[0]).remove(0), pick(&other, &[1]).remove(0)];
    assert_eq!(combine(&mixed).err(), Some(StrongError::Code(RecoveryError::MixedSplits)));

    // A mistyped share is found by the check value, before any key derivation.
    let mut bytes = shares[1].to_bytes().to_vec();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x10;
    let mistyped = CodeShare::from_bytes(&bytes).expect("a layout");
    let set = [pick(&shares, &[0]).remove(0), mistyped];
    assert_eq!(combine(&set).err(), Some(StrongError::Code(RecoveryError::CheckMismatch)));
}

#[test]
fn a_split_that_cannot_be_made_is_an_error_and_a_failing_source_makes_no_share() {
    let c = code(11);
    let mut ent = SeededEntropy::from_u64(12);
    for (k, n) in [(1u8, 3u8), (0, 3), (4, 3), (2, 1)] {
        assert_eq!(split(&c, k, n, &mut ent).err(), Some(StrongError::Code(RecoveryError::BadSplit)), "{k} of {n}");
    }
    assert_eq!(ent.drawn(), 0);
    assert!(matches!(split(&c, 2, 3, &mut FailingEntropy::after(CODE_BYTES - 1)), Err(StrongError::Entropy(_))));
}

#[test]
fn a_share_is_39_bytes_and_a_bad_one_is_an_error() {
    let shares = split(&code(11), 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");
    let bytes = shares[0].to_bytes();
    assert_eq!(bytes.len(), 39);
    let again = CodeShare::from_bytes(&bytes).expect("reads back");
    assert_eq!((again.x(), again.k(), again.n()), (1, 2, 3));
    for length in 0..bytes.len() {
        assert!(CodeShare::from_bytes(&bytes[..length]).is_err(), "cut at {length}");
    }
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert!(CodeShare::from_bytes(&longer).is_err());
    let mut zero_index = bytes.to_vec();
    zero_index[0] = 0;
    assert_eq!(CodeShare::from_bytes(&zero_index).err(), Some(StrongError::Code(RecoveryError::ShareIndex)));
    let mut threshold_one = bytes.to_vec();
    threshold_one[1] = 1;
    assert_eq!(CodeShare::from_bytes(&threshold_one).err(), Some(StrongError::Code(RecoveryError::BadShare)));
    let mut over_count = bytes.to_vec();
    over_count[1] = 4;
    assert_eq!(CodeShare::from_bytes(&over_count).err(), Some(StrongError::Code(RecoveryError::BadShare)));
    // The debug form names the index and the split and no byte of the value.
    let shown = format!("{:?}", shares[0]);
    assert!(shown.starts_with("CodeShare(x = 1, 2 of 3, split "));
    assert!(shown.ends_with("y ***)"));
}

#[test]
fn a_share_goes_to_a_contact_and_only_that_contact_opens_it() {
    let policy = light_policy();
    let owner = party(1, 1);
    let contact = party(2, 2);
    let stranger = party(3, 3);
    let dir = directory(&[&owner]);
    let c = code(11);
    let shares = split(&c, 2, 3, &mut SeededEntropy::from_u64(12)).expect("a split");

    let sealed = seal_share(&policy, &shares[0], &kem_of_party(&contact), &share_ctx(), &signer(&owner), &mut SeededEntropy::from_u64(13)).expect("sealed");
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
    let outcome = seal_share(&policy, &shares[0], &kem_of_party(&contact), &code_ctx(), &signer(&owner), &mut FailingEntropy::after(0));
    assert_eq!(outcome.err(), Some(StrongError::Code(RecoveryError::WrongCtx)));
}

#[test]
fn the_whole_path_from_two_contacts_to_the_member_key() {
    let policy = light_policy();
    let owner = party(1, 1);
    let contacts = [party(2, 2), party(3, 3), party(4, 4)];
    let dir = directory(&[&owner]);
    let c = code(31);
    let wrap = wrapped(&policy, &owner, &c);
    let shares = split(&c, 2, 3, &mut SeededEntropy::from_u64(32)).expect("a split");
    let sealed: Vec<StrongEnvelope> = shares
        .iter()
        .zip(contacts.iter())
        .enumerate()
        .map(|(i, (share, contact))| {
            seal_share(&policy, share, &kem_of_party(contact), &share_ctx(), &signer(&owner), &mut SeededEntropy::from_u64(40 + i as u64)).expect("sealed")
        })
        .collect();

    // Contacts 1 and 3 answer. The owner recombines, then opens the wrap.
    let answers: Vec<CodeShare> = [0usize, 2]
        .iter()
        .map(|i| open_share(&policy, &sealed[*i], &contacts[*i].keys, &share_ctx(), &dir, VerifyAt::Now).expect("a share"))
        .collect();
    let recovered = combine(&answers).expect("the code");
    assert!(recovered.ct_eq(&c));
    let key = open_with_code(&policy, &wrap, &recovered, &code_ctx(), &dir, VerifyAt::Now).expect("the member key");
    assert_eq!(&**key, MEMBER_KEY);
    // The code typed from the paper key does the same.
    let typed = StrongCode::parse(&c.to_text()).expect("typed");
    assert_eq!(&**open_with_code(&policy, &wrap, &typed, &code_ctx(), &dir, VerifyAt::Now).expect("opens"), MEMBER_KEY);
}

// ---------------------------------------------------------------------------------------------
// The slot as a registry stores it, and the "rotate" flag
// ---------------------------------------------------------------------------------------------

#[test]
fn a_strong_slot_is_read_and_flagged_for_rotation_only_below_the_floor() {
    let policy = light_policy();
    let device = party(1, 1);
    let wrap = wrapped(&policy, &device, &code(5));
    let stored = StoredCodeWrap::from_bytes(&policy, &wrap.to_bytes()).expect("reads");
    assert!(matches!(stored, StoredCodeWrap::Strong(_)));
    assert_eq!(stored.suite(), 3);
    assert!(!stored.rotate(&policy));
    // 64 KiB is far below the memory the default policy asks of a new slot.
    assert!(stored.rotate(&Policy::strongest()));
    // A cost outside the caps is flagged too.
    let mut capped = policy.clone();
    capped.limits.max_kdf_passes = 0;
    assert!(stored.rotate(&capped));
}

#[test]
fn an_old_slot_is_read_as_suite_1_and_always_flagged_for_rotation() {
    let policy = light_policy();
    let device = party(1, 1);
    let key = SignKeypair::generate(&mut SeededEntropy::from_u64(31)).expect("a key");
    let old_code = crate::recovery::RecoveryCode::from_secret(Secret::from_bytes([3u8; 16]));
    let old = crate::recovery::wrap_with_code(
        &Secret::<32>::from_bytes([9u8; 32]),
        &old_code,
        &code_ctx(),
        crate::recovery::KdfProfile::Test,
        &device.device,
        &key,
        &mut SeededEntropy::from_u64(32),
    )
    .expect("an old wrap");
    let bytes = old.to_cbor().expect("bytes");
    let stored = StoredCodeWrap::from_bytes(&policy, &bytes).expect("reads");
    assert!(matches!(stored, StoredCodeWrap::Classic(_)));
    assert_eq!(stored.suite(), 1);
    assert!(stored.rotate(&policy));
    assert!(stored.rotate(&Policy::strongest()));
}

#[test]
fn a_slot_that_is_neither_wrap_is_an_error_and_never_a_panic() {
    let policy = light_policy();
    let device = party(1, 1);
    let bytes = wrapped(&policy, &device, &code(5)).to_bytes();
    assert!(StoredCodeWrap::from_bytes(&policy, b"").is_err());
    assert!(StoredCodeWrap::from_bytes(&policy, b"not a wrap at all").is_err());
    assert_eq!(StoredCodeWrap::from_bytes(&policy, b"not a wrap at all"), Err(StrongError::Malformed("code-wrap")));
    for cut in (0..bytes.len()).step_by(257) {
        assert!(StoredCodeWrap::from_bytes(&policy, &bytes[..cut]).is_err(), "cut at {cut}");
    }
    let mut small = policy.clone();
    small.limits.max_envelope = 16;
    assert!(matches!(StoredCodeWrap::from_bytes(&small, &[0u8; 17]), Err(StrongError::Crypto(_))));
}
