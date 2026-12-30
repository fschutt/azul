//! S9A-02 (the registry half), S9A-03, S9A-22 and S9A-25, and the codec of the rows: what makes a
//! row a row (typed times, no address, nothing secret printed, fixtures that are consistent) and the
//! canonical bytes the digest and the dump are made of.

use azlin_keys::UnixTime;
use azlin_regbase::{
    DayStart, Features, LeaderTime, MemberId, RegionId, RegionSet, SealedBlob, SmallText,
    TokenHash, UsedHashes,
};

use crate::canon::{from_slice, to_vec, Reader, Writer};
use crate::columns::{ColumnKind, TimeKind, NODE_STATE_COLUMNS, REGISTRY_COLUMNS};
use crate::digest::registry_digest;
use crate::error::CanonError;
use crate::rows::{
    AccountRow, AppFacts, DeviceRow, FamilyRow, Holds, InvitationRow, KeyEpochRow, LogLine,
    MemberRow, RevocationRow, VoterSet,
};
use crate::store::{PageLimit, RegistryRead};
use crate::testkit::{
    check_fixture_invariants, golden_registry, CountingRead, FaultyRead, Fixture, SeededRng,
};
use crate::{Change, MemRegistry, StoreError};
use azlin_contract::ReadOnlyWhy;

/// The exact time columns: the one the plan says is exact (`hold_until`, section 5.3) and the
/// windows of the replicated key state (DRIFT X-DELTA-W1S9A-12: a key's window is a leader stamp).
const EXACT_COLUMNS: &[(&str, &str)] = &[
    ("reg_device", "hold_until"),
    ("reg_key_epoch", "not_before"),
    ("reg_key_epoch", "not_after"),
    ("reg_anchor", "not_before"),
    ("reg_anchor", "not_after"),
    ("reg_anchor", "revoked_from"),
];

fn all_columns() -> Vec<&'static crate::columns::Column> {
    REGISTRY_COLUMNS
        .iter()
        .chain(NODE_STATE_COLUMNS.iter())
        .collect()
}

/// S9A-02 `times_are_day_starts_except_hold_until`: every column that holds a time is a `DayStart`
/// column, except the exact ones listed (and the sequence numbers are counters, not times).
#[test]
fn s9a_02_times_are_day_starts_except_hold_until() {
    for column in all_columns() {
        let key = (column.table, column.name);
        match column.time {
            TimeKind::Exact => assert!(
                EXACT_COLUMNS.contains(&key),
                "{key:?} is an exact time and the plan does not say so"
            ),
            TimeKind::DayStart => assert_eq!(column.holds, ColumnKind::Time, "{key:?}"),
            TimeKind::NotATime => assert_ne!(column.holds, ColumnKind::Time, "{key:?}"),
        }
        // a column named like a time is a time column
        let n = column.name;
        let time_like = n.ends_with("_at")
            || n.ends_with("_until")
            || n.ends_with("_seen")
            || n.ends_with("_after")
            || n.ends_with("_from")
            || n.ends_with("_due")
            || n == "last_used"
            || n == "at"
            || n == "not_before"
            || n == "not_after";
        assert_eq!(
            time_like,
            column.holds == ColumnKind::Time,
            "{key:?}: a time column is named like one and nothing else is"
        );
    }
    // the exact columns are all there, and only they
    let exact: Vec<(&str, &str)> = all_columns()
        .iter()
        .filter(|c| c.time == TimeKind::Exact)
        .map(|c| (c.table, c.name))
        .collect();
    assert_eq!(exact.len(), EXACT_COLUMNS.len());
    for expected in EXACT_COLUMNS {
        assert!(exact.contains(expected), "{expected:?}");
    }
    // the sequence numbers of the team log are counters, not times
    for name in [
        "added_seq",
        "removed_seq",
        "log_seq",
        "operator_seq",
        "entitlement_version",
    ] {
        assert!(all_columns()
            .iter()
            .filter(|c| c.name == name)
            .all(|c| c.time == TimeKind::NotATime && c.holds == ColumnKind::Count));
    }
}

/// The row fields have the types the columns say: a day start where the column is a day start, an
/// exact `LeaderTime` only for `hold_until` and the key windows.
#[test]
fn s9a_02_the_fields_have_the_types_of_their_columns() {
    let registry = golden_registry();
    let account = registry
        .accounts_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0);
    let _: Option<DayStart> = account.ban_until;
    let _: Option<DayStart> = account.period_until;
    let _: Option<DayStart> = account.step_due;
    let members = registry
        .members_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    for member in &members {
        let _: DayStart = member.added_at;
        let _: Option<DayStart> = member.removed_at;
    }
    let devices = registry
        .devices_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    for device in &devices {
        let _: Option<LeaderTime> = device.hold_until;
        let _: DayStart = device.last_seen;
        let _: Option<DayStart> = device.wipe_requested_at;
    }
    let family = registry
        .families_page(&account.account, None, PageLimit::MAX)
        .unwrap()
        .remove(0);
    let _: (DayStart, DayStart, DayStart, Option<DayStart>) = (
        family.created_at,
        family.rotated_at,
        family.last_used,
        family.revoked_at,
    );
    let revocation = registry
        .revocations_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0);
    let _: (DayStart, Option<DayStart>) = (revocation.at, revocation.prune_after);
    let keys = registry
        .key_epochs(crate::base::MetaGroupId::FIRST)
        .unwrap();
    let _: (LeaderTime, LeaderTime) = (keys[0].not_before, keys[0].not_after);
}

/// `DayStart::of` is the day start of `azlin_proto::time::day_start` for every time (S9a's
/// regbase has its own three lines of it; this is the cross-check the brief assigns to the
/// integration unit, done where both crates are in reach).
#[test]
fn s9a_02_day_start_agrees_with_the_iso_function() {
    let mut rng = SeededRng::new(0x02);
    let mut times = vec![
        0u64,
        1,
        86_399,
        86_400,
        86_401,
        1_800_000_000,
        4_102_444_800,
    ];
    for _ in 0..5_000 {
        times.push(rng.below(1 << 38));
    }
    for t in times {
        let ours = DayStart::of(UnixTime::from_secs(t)).start().as_secs();
        let theirs = azlin_proto::time::day_start(t as i64);
        assert_eq!(ours as i64, theirs, "t = {t}");
    }
}

const BANNED_WORDS: [&str; 6] = ["ip", "addr", "address", "prefix", "host", "endpoint"];

/// A name has an address word: `client_ip`, `peer_address`, but not `description` or `zip_code`.
fn has_address_word(name: &str) -> bool {
    name.split('_').any(|word| BANNED_WORDS.contains(&word))
}

/// The fields of the rows' source: `pub name: Type` lines of a source file.
fn declared_fields(source: &str) -> Vec<(String, String)> {
    source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("pub ")?;
            let (name, ty) = rest.split_once(':')?;
            let ty = ty.split("=>").next()?.trim().trim_end_matches(',');
            let name = name.trim();
            (name.chars().all(|c| c.is_ascii_lowercase() || c == '_') && !name.is_empty())
                .then(|| (name.to_string(), ty.to_string()))
        })
        .collect()
}

/// S9A-03 `no_address_column` (R1, R3): no column or field name has `ip`, `addr`, `address`,
/// `prefix`, `host` or `endpoint` as a word, and no field is an unbounded `String` or byte vector.
#[test]
fn s9a_03_no_address_column() {
    for column in all_columns() {
        assert!(
            !has_address_word(column.name),
            "{}.{}",
            column.table,
            column.name
        );
        assert!(!has_address_word(column.table), "{}", column.table);
    }
    let rows_source = azlin_proto::pins::gate::code(include_str!("../rows.rs"));
    let policy_source = azlin_proto::pins::gate::code(include_str!("../policy.rs"));
    let fields: Vec<(String, String)> = declared_fields(&rows_source)
        .into_iter()
        .chain(declared_fields(&policy_source))
        .collect();
    assert!(fields.len() > 100, "the scan found {} fields", fields.len());
    for (name, ty) in &fields {
        assert!(!has_address_word(name), "field {name}");
        assert!(
            !matches!(ty.as_str(), "String" | "Vec<u8>" | "&str")
                && !ty.starts_with("Option<String"),
            "field {name} is an unbounded {ty}: a registry column is a bounded newtype"
        );
    }
    // the check itself: planted names are found, clean ones are not
    for planted in [
        "client_ip",
        "peer_address",
        "host",
        "ip_prefix",
        "endpoint_url",
        "addr",
    ] {
        assert!(has_address_word(planted), "{planted}");
    }
    for clean in [
        "description",
        "zip_code",
        "p2p_id",
        "label_sealed",
        "shipping",
    ] {
        assert!(!has_address_word(clean), "{clean}");
    }
    let planted = declared_fields("    pub note: String,\n    pub blob: Vec<u8>,");
    assert_eq!(planted.len(), 2);
    assert!(planted
        .iter()
        .all(|(_, ty)| ty == "String" || ty == "Vec<u8>"));
}

/// The text of a value's `Debug`, for the checks that nothing secret prints.
fn dbg(value: &impl core::fmt::Debug) -> String {
    format!("{value:?}")
}

/// S9A-22 `secrets_never_print` (QUALITY rule 26): `Debug` of every row type built with planted byte
/// patterns has none of them (a sealed blob prints its length, a hash at most four bytes); no row
/// field is a `Secret`, and the only 32-byte arrays are public keys and hashes of public data.
#[test]
fn s9a_22_secrets_never_print() {
    let registry = golden_registry();
    let mut texts: Vec<String> = Vec::new();
    let account = registry
        .accounts_page(None, PageLimit::MAX)
        .unwrap()
        .remove(0);
    texts.push(dbg(&account));
    let members = registry
        .members_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    texts.extend(members.iter().map(dbg));
    let devices = registry
        .devices_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    texts.extend(devices.iter().map(dbg));
    let families = registry
        .families_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    texts.extend(families.iter().map(dbg));
    texts.extend(
        registry
            .revocations_page(None, PageLimit::MAX)
            .unwrap()
            .iter()
            .map(dbg),
    );
    texts.extend(
        registry
            .key_epochs(crate::base::MetaGroupId::FIRST)
            .unwrap()
            .iter()
            .map(dbg),
    );
    texts.push(dbg(
        &crate::dump::dump_account(&registry, &account.account).unwrap()
    ));

    // the planted patterns of golden_registry: blobs, signed bytes and the bundles of the public keys,
    // and the token hashes. A bundle is public, but 2,624 bytes of one in a log line hide the rest
    let blob_bytes = [
        0xa1u8, 0xb3, 0xb4, 0xe1, 0xf2, 0xf3, 0xf4, 0x82, 0x83, 0x84, 0x85, 0xb1, 0xb2,
    ];
    for text in &texts {
        for byte in blob_bytes {
            let hex = format!("{byte:02x}");
            assert!(
                !text.contains(&hex.repeat(2)),
                "{byte:#x} printed in {text}"
            );
            assert!(
                !text.contains(&format!("{byte}, {byte}, {byte}")),
                "{byte} printed in {text}"
            );
        }
        for byte in [0xc1u8, 0xc2, 0xc3] {
            let hex = format!("{byte:02x}");
            // a hash prints at most four bytes: never five in a row
            assert!(
                !text.contains(&hex.repeat(5)),
                "{byte:#x} printed whole in {text}"
            );
        }
    }
    assert!(
        texts.iter().any(|t| t.contains("len ")),
        "blobs print their lengths"
    );

    // no row field is a Secret, and a 32-byte array is a public id or the hash of public data
    for source in [
        azlin_proto::pins::gate::code(include_str!("../rows.rs")),
        azlin_proto::pins::gate::code(include_str!("../policy.rs")),
    ] {
        for (name, ty) in declared_fields(&source) {
            assert!(!ty.contains("Secret"), "field {name}: {ty}");
            if ty.contains("[u8; 32]") {
                assert!(
                    ["p2p_id", "genesis_hash", "digest"].contains(&name.as_str()),
                    "field {name}: a 32-byte array that is none of the known public ones"
                );
            }
        }
    }
    // a family row holds hashes, never a token: its fields are TokenHash and UsedHashes
    let family = &families[0];
    let _: &TokenHash = &family.current;
    let _: &UsedHashes = &family.used;
}

/// S9A-25 `testkit_fixtures_are_consistent`: the fixtures satisfy `check_fixture_invariants` and the
/// checker finds each way a registry can be inconsistent; `FaultyRead` fails exactly the n-th
/// call, `CountingRead` counts, `SeededRng` repeats.
#[test]
fn s9a_25_testkit_fixtures_are_consistent() {
    let personal = Fixture::personal();
    check_fixture_invariants(&personal.reg).unwrap();
    assert_eq!(personal.reg.account_count(), 1);
    let family = personal.reg.family(&personal.family).unwrap().unwrap();
    assert_eq!(
        family.current, personal.token.hash,
        "the first token of the family"
    );
    assert_eq!(family.generation.get(), 0);
    assert!(!family.current_used && family.used.is_empty() && family.revoked_at.is_none());
    let device = personal.reg.device(&personal.device).unwrap().unwrap();
    assert_eq!(device.state, crate::DeviceState::Active);

    let business = Fixture::business(2, 5);
    check_fixture_invariants(&business.reg).unwrap();
    assert_eq!(business.admins.len(), 2);
    assert_eq!(business.members.len(), 5);
    let members = business
        .reg
        .members_page(&business.account, None, PageLimit::MAX)
        .unwrap();
    assert_eq!(members.len(), 1 + 2 + 5);
    for admin in &business.admins {
        let devices = business
            .reg
            .devices_of_member(&business.account, admin)
            .unwrap();
        assert_eq!(devices.len(), 2);
    }
    for (index, member) in business.members.iter().enumerate() {
        let devices = business
            .reg
            .devices_of_member(&business.account, member)
            .unwrap();
        assert_eq!(devices.len(), 1 + index % 3);
    }

    // the checker finds the ways a registry is inconsistent (negative controls)
    let mut broken = Fixture::personal();
    let account = broken.account;
    let ghost = MemberId::from_bytes([0xee; 16]);
    broken.add_device(account, ghost, crate::DeviceState::Active);
    assert!(check_fixture_invariants(&broken.reg)
        .unwrap_err()
        .contains("no member"));
    let mut broken = Fixture::personal();
    let account = broken.account;
    broken.add_member(
        account,
        crate::base::AccountRole::Owner,
        crate::MemberState::Active,
    );
    assert!(check_fixture_invariants(&broken.reg)
        .unwrap_err()
        .contains("owners"));
    let mut broken = Fixture::personal();
    let (account, owner) = (broken.account, broken.owner);
    let hold = broken.add_device(account, owner, crate::DeviceState::Pending);
    let mut row = broken.reg.device(&hold).unwrap().unwrap();
    row.enrolled_by = crate::EnrolledBy::Code;
    broken.reg.seed(&[Change::PutDevice(row)]);
    assert!(check_fixture_invariants(&broken.reg)
        .unwrap_err()
        .contains("no hold"));

    // FaultyRead fails exactly the n-th call, whatever the method
    let reg = &personal.reg;
    let faulty = FaultyRead::new(reg, 3);
    assert!(faulty.account(&personal.account).is_ok());
    assert!(faulty.device(&personal.device).is_ok());
    assert_eq!(
        faulty.family(&personal.family),
        Err(StoreError::Unavailable)
    );
    assert!(faulty.family(&personal.family).is_ok());
    assert_eq!(faulty.calls(), 4);
    // CountingRead counts per method
    let counting = CountingRead::new(reg);
    counting.account(&personal.account).unwrap();
    counting.account(&personal.account).unwrap();
    counting.device(&personal.device).unwrap();
    assert_eq!(counting.counts().get("account"), Some(&2));
    assert_eq!(counting.counts().get("device"), Some(&1));
    assert_eq!(counting.total(), 3);
    // SeededRng repeats, differs by seed and shuffles into a permutation
    let (mut a, mut b, mut c) = (SeededRng::new(5), SeededRng::new(5), SeededRng::new(6));
    let first: Vec<u64> = (0..8).map(|_| a.next_u64()).collect();
    let second: Vec<u64> = (0..8).map(|_| b.next_u64()).collect();
    let other: Vec<u64> = (0..8).map(|_| c.next_u64()).collect();
    assert_eq!(first, second);
    assert_ne!(first, other);
    let mut items: Vec<u32> = (0..50).collect();
    SeededRng::new(9).shuffle(&mut items);
    assert_ne!(items, (0..50).collect::<Vec<u32>>());
    items.sort();
    assert_eq!(items, (0..50).collect::<Vec<u32>>());
    assert_eq!(SeededRng::new(1).below(0), 0);
}

// ---- the codec ------------------------------------------------------------------------------------

/// Every row of the golden registry, as canonical bytes.
fn golden_rows() -> (Vec<Vec<u8>>, Vec<&'static str>) {
    let registry = golden_registry();
    let account = registry
        .accounts_page(None, PageLimit::MAX)
        .unwrap()
        .remove(0);
    let mut rows = vec![to_vec(&account)];
    let mut names = vec!["AccountRow"];
    for row in registry
        .members_page(&account.account, None, PageLimit::MAX)
        .unwrap()
    {
        rows.push(to_vec(&row));
        names.push("MemberRow");
    }
    for row in registry
        .devices_page(&account.account, None, PageLimit::MAX)
        .unwrap()
    {
        rows.push(to_vec(&row));
        names.push("DeviceRow");
    }
    for row in registry
        .families_page(&account.account, None, PageLimit::MAX)
        .unwrap()
    {
        rows.push(to_vec(&row));
        names.push("FamilyRow");
    }
    for row in registry.revocations_page(None, PageLimit::MAX).unwrap() {
        rows.push(to_vec(&row));
        names.push("RevocationRow");
    }
    for row in registry
        .key_epochs(crate::base::MetaGroupId::FIRST)
        .unwrap()
    {
        rows.push(to_vec(&row));
        names.push("KeyEpochRow");
    }
    for line in registry
        .log_page(&account.account, None, PageLimit::MAX)
        .unwrap()
    {
        rows.push(to_vec(&line.line));
        names.push("LogLine");
    }
    rows.push(to_vec(&registry.anchors().unwrap()));
    names.push("AnchorSet");
    rows.push(to_vec(&registry.voters().unwrap()));
    names.push("VoterSet");
    (rows, names)
}

/// Decodes `bytes` as the row type named `name`.
fn decode(name: &str, bytes: &[u8]) -> Result<Vec<u8>, CanonError> {
    match name {
        "AccountRow" => from_slice::<AccountRow>(bytes).map(|row| to_vec(&row)),
        "MemberRow" => from_slice::<MemberRow>(bytes).map(|row| to_vec(&row)),
        "DeviceRow" => from_slice::<DeviceRow>(bytes).map(|row| to_vec(&row)),
        "FamilyRow" => from_slice::<FamilyRow>(bytes).map(|row| to_vec(&row)),
        "RevocationRow" => from_slice::<RevocationRow>(bytes).map(|row| to_vec(&row)),
        "KeyEpochRow" => from_slice::<KeyEpochRow>(bytes).map(|row| to_vec(&row)),
        "LogLine" => from_slice::<LogLine>(bytes).map(|row| to_vec(&row)),
        "AnchorSet" => from_slice::<crate::base::AnchorSet>(bytes).map(|row| to_vec(&row)),
        "VoterSet" => from_slice::<VoterSet>(bytes).map(|row| to_vec(&row)),
        other => panic!("no row type {other}"),
    }
}

/// A value has exactly one encoding: `encode(decode(b)) == b` for every row, a byte after the end
/// is refused, and so is every shorter prefix.
#[test]
fn s9a_rows_have_one_canonical_encoding() {
    let (rows, names) = golden_rows();
    assert!(rows.len() >= 12);
    for (bytes, name) in rows.iter().zip(&names) {
        assert_eq!(
            decode(name, bytes).as_deref(),
            Ok(bytes.as_slice()),
            "{name}"
        );
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            decode(name, &longer),
            Err(CanonError::TrailingBytes),
            "{name}"
        );
        // every proper prefix is refused (a decode never reads past the end)
        for len in (0..bytes.len()).step_by(usize::max(1, bytes.len() / 60)) {
            assert!(decode(name, &bytes[..len]).is_err(), "{name} prefix {len}");
        }
    }
}

#[test]
fn s9a_the_decoder_refuses_what_is_not_canonical() {
    // a time that is not a day start
    let mut w = Writer::new();
    w.u64(86_401);
    assert_eq!(
        from_slice::<DayStart>(&w.into_bytes()),
        Err(CanonError::BadValue("DayStart"))
    );
    // a bool, an option and a tag that are none
    assert_eq!(from_slice::<bool>(&[2]), Err(CanonError::BadTag("bool")));
    assert_eq!(
        from_slice::<Option<u8>>(&[2, 0]),
        Err(CanonError::BadTag("option"))
    );
    assert_eq!(
        from_slice::<crate::AccountState>(&[9]),
        Err(CanonError::BadTag("account state"))
    );
    // a hold bit that is no reason
    assert_eq!(
        from_slice::<Holds>(&[0b100_0000]),
        Err(CanonError::BadValue("Holds"))
    );
    assert!(from_slice::<Holds>(&[0b11_1111]).is_ok());
    // a set that is not sorted, or has a duplicate, or a name that is no word
    let unsorted = to_vec(&vec![
        SmallText::new("b").unwrap(),
        SmallText::new("a").unwrap(),
    ]);
    assert_eq!(
        from_slice::<Features>(&unsorted),
        Err(CanonError::BadValue("Features"))
    );
    let duplicate = to_vec(&vec![
        SmallText::new("a").unwrap(),
        SmallText::new("a").unwrap(),
    ]);
    assert_eq!(
        from_slice::<Features>(&duplicate),
        Err(CanonError::BadValue("Features"))
    );
    let not_a_word = to_vec(&vec![SmallText::new("A b").unwrap()]);
    assert_eq!(
        from_slice::<Features>(&not_a_word),
        Err(CanonError::BadValue("Features"))
    );
    let regions = to_vec(&vec![RegionId::new(2), RegionId::new(1)]);
    assert_eq!(
        from_slice::<RegionSet>(&regions),
        Err(CanonError::BadValue("RegionSet"))
    );
    let voters = to_vec(&vec![
        crate::base::VoterId::new(3),
        crate::base::VoterId::new(3),
    ]);
    assert_eq!(
        from_slice::<VoterSet>(&voters),
        Err(CanonError::BadValue("VoterSet"))
    );
    // an anchor set that breaks its own rules is refused whole, not decoded
    let window = crate::base::KeyWindow {
        public: crate::testkit::filler_signer(1),
        not_before: UnixTime::from_secs(0),
        not_after: None,
        revoked_from: None,
    };
    let too_many = crate::base::AnchorSet {
        payments: vec![window; crate::base::ANCHOR_WINDOWS_MAX + 1],
        ..crate::base::AnchorSet::empty()
    };
    assert_eq!(
        from_slice::<crate::base::AnchorSet>(&to_vec(&too_many)),
        Err(CanonError::BadValue("AnchorSet"))
    );
    // a blob above its bound, and a count above the bytes that are left
    let over = azlin_regbase::SEALED_BLOB_MAX.get() as usize + 1;
    let mut w = Writer::new();
    w.count(over);
    w.raw(&vec![0; over]);
    assert!(from_slice::<SealedBlob>(&w.into_bytes()).is_err());
    let mut w = Writer::new();
    w.count(u32::MAX as usize);
    assert_eq!(
        from_slice::<Vec<u8>>(&w.into_bytes()),
        Err(CanonError::Truncated)
    );
    // too many used hashes
    let twenty_one = to_vec(&vec![TokenHash::from_bytes([1; 32]); 21]);
    assert_eq!(
        from_slice::<UsedHashes>(&twenty_one),
        Err(CanonError::BadValue("UsedHashes"))
    );
    // text with a control byte
    let mut w = Writer::new();
    w.blob(b"a\x01b");
    assert!(from_slice::<SmallText>(&w.into_bytes()).is_err());
    // the reader refuses what is not there
    let mut r = Reader::new(&[1, 2, 3]);
    assert!(r.take(4).is_err());
    assert_eq!(r.remaining(), 3);
    assert!(r.u64().is_err());
}

/// The holds are a bit set over `ReadOnlyWhy::ALL`, in its order, without `Unknown`.
#[test]
fn s9a_holds_are_a_set_of_the_read_only_reasons() {
    let mut holds = Holds::empty();
    assert!(holds.is_empty());
    for why in ReadOnlyWhy::ALL {
        assert!(!holds.contains(why));
        holds = holds.with(why).unwrap();
        assert!(holds.contains(why));
    }
    assert_eq!(
        holds.iter().collect::<Vec<_>>(),
        ReadOnlyWhy::ALL.to_vec(),
        "in the order of ALL"
    );
    assert_eq!(holds.bits(), 0b11_1111);
    assert_eq!(
        holds.with(ReadOnlyWhy::Unknown),
        None,
        "Unknown is never a hold"
    );
    assert!(!holds.contains(ReadOnlyWhy::Unknown));
    assert_eq!(holds.without(ReadOnlyWhy::Unknown), holds);
    let fewer = holds.without(ReadOnlyWhy::Operator);
    assert!(!fewer.contains(ReadOnlyWhy::Operator) && fewer.contains(ReadOnlyWhy::Unpaid));
    assert_eq!(
        format!("{fewer:?}"),
        "[\"unpaid\", \"lockdown_pending\", \"archived\", \"moving\", \"closing\"]"
    );
    for bits in 0..=u8::MAX {
        assert_eq!(Holds::from_bits(bits).is_some(), bits < 64, "{bits:#b}");
    }
}

/// Every field of every row is a part of the bytes (so of the digest): each one-field mutation
/// of a row changes its encoding (S9A-09's field half, at the row level).
#[test]
fn s9a_every_field_of_a_row_is_in_its_bytes() {
    let registry = golden_registry();
    let account = registry
        .accounts_page(None, PageLimit::MAX)
        .unwrap()
        .remove(0);
    let base = to_vec(&account);
    let mutations = account.field_mutations();
    assert_eq!(mutations.len(), AccountRow::FIELDS.len());
    for (field, row) in mutations {
        assert_ne!(to_vec(&row), base, "AccountRow.{field}");
    }
    let members = registry
        .members_page(&account.account, None, PageLimit::MAX)
        .unwrap();
    for member in &members {
        let base = to_vec(member);
        for (field, row) in member.field_mutations() {
            assert_ne!(to_vec(&row), base, "MemberRow.{field}");
        }
        if let Some(facts) = &member.app {
            for (field, changed) in facts.field_mutations() {
                assert_ne!(to_vec(&changed), to_vec(facts), "AppFacts.{field}");
            }
            assert_eq!(AppFacts::FIELDS.len(), 3);
        }
    }
    // the columns and the fields line up: every column names a field of its row
    for (table, columns, fields) in [
        ("reg_account", AccountRow::COLUMN_FIELDS, AccountRow::FIELDS),
        ("reg_member", MemberRow::COLUMN_FIELDS, MemberRow::FIELDS),
        ("reg_device", DeviceRow::COLUMN_FIELDS, DeviceRow::FIELDS),
        ("reg_family", FamilyRow::COLUMN_FIELDS, FamilyRow::FIELDS),
        (
            "reg_revocation",
            RevocationRow::COLUMN_FIELDS,
            RevocationRow::FIELDS,
        ),
        (
            "reg_invitation",
            InvitationRow::COLUMN_FIELDS,
            InvitationRow::FIELDS,
        ),
        ("reg_account_log", LogLine::COLUMN_FIELDS, LogLine::FIELDS),
        (
            "reg_key_epoch",
            KeyEpochRow::COLUMN_FIELDS,
            KeyEpochRow::FIELDS,
        ),
    ] {
        for field in fields {
            assert!(
                columns.iter().any(|(_, f)| f == field),
                "{table}: field {field} has no column"
            );
        }
        for (column, field) in columns {
            assert!(fields.contains(field), "{table}.{column} names no field");
        }
    }
}

#[test]
fn s9a_a_registry_digest_of_the_golden_registry_is_stable_across_clones() {
    let registry = golden_registry();
    let digest = registry_digest(&registry).unwrap();
    let mut copy: MemRegistry = registry.clone();
    assert_eq!(registry_digest(&copy).unwrap(), digest);
    copy.seed(&[]);
    assert_eq!(registry_digest(&copy).unwrap(), digest);
}
