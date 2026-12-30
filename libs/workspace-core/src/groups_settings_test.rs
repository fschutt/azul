//! The groups as a signed file: the document, the signature and its domain, writing and reading
//! the folder, and the import.

use azul_crypto::{
    rng::testing::SeqRng,
    sig::{default_suite, sig_keygen},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};

use super::*;
use crate::{
    admin_model::Role,
    groups::{day_of, GroupKind, GroupRole, Membership},
    groups_ops::sample_with_groups,
    key_store::MemoryKeyStore,
    limits::Limits,
    signed_doc::SIGNING_KEY_NAME,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";

fn rng() -> SeqRng {
    SeqRng::counting(9, 16_384)
}

fn today() -> u32 {
    day_of(1_800_000_000)
}

/// A folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "azworkspace-groups-file-{}-{name}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// The workspace of the pictures with its groups taken away: the same people, no groups.
fn without_groups() -> Workspace {
    let mut ws = sample_with_groups();
    ws.groups = Groups::default();
    ws
}

fn read_signed(dir: &Path) -> SignedSettings {
    serde_json::from_slice(&fs::read(dir.join(GROUPS_FILE)).expect("the groups file"))
        .expect("a signed file")
}

fn error<T: std::fmt::Debug>(result: Outcome<T>) -> Words {
    result.expect_err("a refusal")
}

fn keys() -> (azul_crypto::sig::VerifyKeys, SigningKeys) {
    sig_keygen(default_suite(false), &mut SeqRng::counting(1, 4096)).expect("a key pair")
}

// ---- the document ----

#[test]
fn the_document_is_the_saved_groups_and_holds_no_secret() {
    let ws = sample_with_groups();
    let doc = groups_doc(&ws);
    assert_eq!(doc.fmt_ver, GROUPS_FMT);
    assert_eq!(doc.groups, ws.groups);
    assert!(doc.groups.groups.len() > 3 && !doc.groups.memberships.is_empty());
    let text = String::from_utf8(groups_bytes(&doc).expect("bytes")).expect("text");
    assert!(text.contains("Engineering") && text.contains("clara@example.org") && doc.people.iter().any(|one| one.name == "Clara Example"));
    assert!(!text.to_ascii_lowercase().contains("secret") && !text.contains("password"));
}

#[test]
fn the_same_groups_are_the_same_bytes() {
    let ws = sample_with_groups();
    assert_eq!(
        groups_bytes(&groups_doc(&ws)).expect("one"),
        groups_bytes(&groups_doc(&ws)).expect("two")
    );
}

#[test]
fn a_change_of_the_groups_is_a_change_of_the_bytes() {
    let mut ws = sample_with_groups();
    let before = groups_bytes(&groups_doc(&ws)).expect("before");
    ws.groups.rev += 1;
    assert_ne!(groups_bytes(&groups_doc(&ws)).expect("after"), before);
}

// ---- the signature ----

#[test]
fn a_signed_file_opens_with_the_public_key_and_gives_back_the_document() {
    let ws = sample_with_groups();
    let (verify, sign) = keys();
    let signed = sign_groups(&ws, &Policy::default(), &sign, &mut rng()).expect("signed");
    let doc = open_groups(&signed, &Policy::default(), &verify).expect("a verified file");
    assert_eq!(doc, groups_doc(&ws));
}

#[test]
fn a_signature_under_another_domain_is_no_signature_of_the_groups_and_the_other_way_round() {
    let ws = sample_with_groups();
    let (verify, sign) = keys();
    let policy = Policy::default();
    let other = sign_document(b"another document", 1, "azlin-another-document-v1", &policy, &sign, &mut rng()).expect("signed");
    let groups = sign_groups(&ws, &policy, &sign, &mut rng()).expect("groups");
    // the same key signed both; each file opens as itself only
    let open_other = |file: &SignedSettings| open_document(file, "azlin-another-document-v1", &policy, &verify);
    assert_eq!(open_other(&other).expect("the other as itself"), b"another document");
    open_groups(&groups, &policy, &verify).expect("groups as groups");
    // put the bytes of one under the signature of the other: the domain differs, so it fails
    let mut crossed = groups.clone();
    crossed.signatures = other.signatures.clone();
    assert_eq!(
        error(open_groups(&crossed, &policy, &verify)).key,
        "azworkspace-runners-settings-unverified"
    );
    let mut crossed = other.clone();
    crossed.signatures = groups.signatures.clone();
    assert_eq!(
        error(open_other(&crossed)).key,
        "azworkspace-runners-settings-unverified"
    );
}

#[test]
fn a_document_changed_by_hand_does_not_open() {
    let ws = sample_with_groups();
    let (verify, sign) = keys();
    let mut signed = sign_groups(&ws, &Policy::default(), &sign, &mut rng()).expect("signed");
    let mut doc = STANDARD.decode(&signed.document).expect("base64");
    let at = doc
        .windows(11)
        .position(|w| w == b"Engineering")
        .expect("a name to change");
    doc[at] = b'F';
    signed.document = STANDARD.encode(&doc);
    assert_eq!(
        error(open_groups(&signed, &Policy::default(), &verify)).key,
        "azworkspace-runners-settings-unverified"
    );
}

#[test]
fn the_key_of_another_workspace_does_not_open_it() {
    let ws = sample_with_groups();
    let (_verify, sign) = keys();
    let (other_verify, _other_sign) =
        sig_keygen(default_suite(false), &mut SeqRng::counting(77, 4096)).expect("another pair");
    let signed = sign_groups(&ws, &Policy::default(), &sign, &mut rng()).expect("signed");
    assert_eq!(
        error(open_groups(&signed, &Policy::default(), &other_verify)).key,
        "azworkspace-runners-settings-unverified"
    );
}

#[test]
fn a_newer_layout_is_said_with_its_number_and_never_guessed() {
    let ws = sample_with_groups();
    let (verify, sign) = keys();
    let mut doc = groups_doc(&ws);
    doc.fmt_ver = GROUPS_FMT + 1;
    let signed = sign_document(
        &groups_bytes(&doc).expect("bytes"),
        GROUPS_FMT,
        GROUPS_DOMAIN,
        &Policy::default(),
        &sign,
        &mut rng(),
    )
    .expect("signed");
    let refusal = error(open_groups(&signed, &Policy::default(), &verify));
    assert_eq!(refusal.key, "azworkspace-runners-settings-too-new");
    assert_eq!(refusal.get("version"), Some("2"));
}

#[test]
fn a_document_over_its_cap_is_not_signed() {
    let mut ws = sample_with_groups();
    let (_verify, sign) = keys();
    // one long name per group: a hand-made workspace over the cap of the file
    for at in 0..2000 {
        let long = "x".repeat(1000);
        ws.groups.groups.push(crate::groups::Group {
            id: format!("grp-big-{at}"),
            parent: None,
            name: long,
            kind: GroupKind::Team,
            state: crate::groups::GroupState::Active,
            ends_on: None,
            policy: crate::group_policy::PolicyPatch::default(),
        });
    }
    assert_eq!(
        error(sign_groups(&ws, &Policy::default(), &sign, &mut rng())).key,
        "azworkspace-runners-settings-too-big"
    );
}

// ---- the folder ----

#[test]
fn the_first_write_makes_the_key_and_writes_the_groups_and_the_public_key() {
    let ws = sample_with_groups();
    let dir = folder("first");
    let store = MemoryKeyStore::new();
    let published =
        publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    assert!(published.made_key);
    assert_eq!(published.file, dir.join(GROUPS_FILE));
    assert_eq!(published.rev, ws.groups.rev);
    assert_eq!(published.groups, ws.groups.groups.len());
    assert_eq!(published.memberships, ws.groups.memberships.len());
    assert_eq!(store.names(), [SIGNING_KEY_NAME.to_string()]);
    let files: Vec<String> = fs::read_dir(&dir)
        .expect("a folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        files.iter().all(|f| f == GROUPS_FILE || f == KEY_FILE),
        "nothing else was left: {files:?}"
    );
}

#[test]
fn the_second_write_signs_with_the_same_key() {
    let ws = sample_with_groups();
    let dir = folder("second");
    let store = MemoryKeyStore::new();
    let first = publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("first");
    let second = publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("second");
    assert!(!second.made_key);
    assert_eq!(second.key_id, first.key_id);
    assert_eq!(store.names().len(), 1);
}

/// After a new key the file would read as one of somebody else until a person publishes it again.
#[test]
fn a_file_of_a_key_of_before_is_signed_with_the_one_of_today() {
    let mut ws = sample_with_groups();
    let (dir, store) = (folder("again"), MemoryKeyStore::new());
    let again = |ws: &Workspace| sign_again(ws, &dir, &store, &Policy::default(), &mut rng());
    assert_eq!(again(&ws), Ok(SignedAgain::Not), "nothing was published");
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    assert_eq!(again(&ws), Ok(SignedAgain::Not), "the key is still the same");

    crate::signing_change::change(&store, &mut SeqRng::counting(77, 16_384)).expect("a new key");
    let own = || read_groups_file(&dir, &store, &Policy::default()).expect("a file").own_key;
    assert!(!own());
    // whoever has the old key could have written it, so it does not get the new signature
    ws.groups.rev += 1;
    assert_eq!(again(&ws), Ok(SignedAgain::Not));
    assert!(!own());
    ws.groups.rev -= 1;
    // the last try broke off between the two files
    let (now, _) = signing_keys(&store, &mut rng()).expect("the key of today");
    fs::write(dir.join(KEY_FILE), serde_json::to_vec(&PublicKeyFile::of(&now.verify_keys())).expect("bytes")).expect("written");
    assert!(matches!(again(&ws), Ok(SignedAgain::Yes(_))));
    assert!(own());
    assert_eq!(read_groups_file(&dir, &store, &Policy::default()).expect("a file").doc, groups_doc(&ws));
}

#[test]
fn no_file_holds_the_private_half_of_the_key() {
    let ws = sample_with_groups();
    let dir = folder("private");
    let store = MemoryKeyStore::new();
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    let kept = store
        .get(SIGNING_KEY_NAME)
        .expect("the store answers")
        .expect("the key");
    let seeds = kept
        .expose()
        .split_once(':')
        .expect("suite and seeds")
        .1
        .to_string();
    for name in [GROUPS_FILE, KEY_FILE] {
        let text = fs::read_to_string(dir.join(name)).expect("a file");
        assert!(!text.contains(&seeds), "{name} holds the seeds of the key");
    }
}

#[test]
fn a_folder_that_is_not_there_is_said_and_makes_no_key() {
    let ws = sample_with_groups();
    let dir = std::env::temp_dir().join(format!(
        "azworkspace-groups-file-{}-nothing",
        std::process::id()
    ));
    let store = MemoryKeyStore::new();
    assert_eq!(
        error(publish_groups(
            &ws,
            &dir,
            &store,
            &Policy::default(),
            &mut rng()
        ))
        .key,
        "azworkspace-runners-publish-folder-missing"
    );
    assert!(store.names().is_empty(), "no key was made for nothing");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-runners-publish-folder-missing"
    );
}

#[test]
fn what_one_computer_wrote_another_reads_with_the_key_of_the_folder_and_says_it_is_not_its_own() {
    let ws = sample_with_groups();
    let dir = folder("two-computers");
    publish_groups(
        &ws,
        &dir,
        &MemoryKeyStore::new(),
        &Policy::default(),
        &mut rng(),
    )
    .expect("published");
    let other_store = MemoryKeyStore::new();
    let file = read_groups_file(&dir, &other_store, &Policy::default()).expect("read");
    assert_eq!(file.doc, groups_doc(&ws));
    assert!(
        !file.own_key,
        "a key that came from the folder is not the key of this computer"
    );
    assert!(other_store.names().is_empty(), "reading makes no key");
}

#[test]
fn the_same_computer_reads_its_own_file_and_knows_the_key() {
    let ws = sample_with_groups();
    let dir = folder("own");
    let store = MemoryKeyStore::new();
    let published =
        publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    let file = read_groups_file(&dir, &store, &Policy::default()).expect("read");
    assert!(file.own_key);
    assert_eq!(file.key_id, published.key_id);
}

#[test]
fn a_folder_without_the_file_or_without_the_key_is_said() {
    let ws = sample_with_groups();
    let dir = folder("missing");
    let store = MemoryKeyStore::new();
    let refusal = error(read_groups_file(&dir, &store, &Policy::default()));
    assert_eq!(refusal.key, "azworkspace-groups-file-missing");
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    fs::remove_file(dir.join(KEY_FILE)).expect("remove the key file");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-groups-key-missing"
    );
}

#[test]
fn a_file_changed_by_hand_in_the_folder_does_not_verify() {
    let ws = sample_with_groups();
    let dir = folder("forged");
    let store = MemoryKeyStore::new();
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    let mut signed = read_signed(&dir);
    let mut doc = STANDARD.decode(&signed.document).expect("base64");
    let at = doc
        .windows(5)
        .position(|w| w == b"Sales")
        .expect("a name to change");
    doc[at] = b'P';
    signed.document = STANDARD.encode(&doc);
    fs::write(
        dir.join(GROUPS_FILE),
        serde_json::to_vec_pretty(&signed).expect("json"),
    )
    .expect("write");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-runners-settings-unverified"
    );
}

#[test]
fn a_file_over_the_cap_or_not_a_file_is_refused_without_reading_it() {
    let ws = sample_with_groups();
    let dir = folder("cap");
    let store = MemoryKeyStore::new();
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    fs::write(
        dir.join(GROUPS_FILE),
        vec![b' '; usize::try_from(MAX_FILE_BYTES).expect("small") + 1],
    )
    .expect("write");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-runners-settings-bad"
    );
    fs::remove_file(dir.join(GROUPS_FILE)).expect("remove");
    fs::create_dir(dir.join(GROUPS_FILE)).expect("a folder where the file should be");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-runners-settings-bad"
    );
}

#[test]
fn a_file_that_is_not_json_is_refused() {
    let ws = sample_with_groups();
    let dir = folder("junk");
    let store = MemoryKeyStore::new();
    publish_groups(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    fs::write(dir.join(GROUPS_FILE), b"not json").expect("write");
    assert_eq!(
        error(read_groups_file(&dir, &store, &Policy::default())).key,
        "azworkspace-runners-settings-bad"
    );
}

// ---- the import ----

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> GroupCtx<'a> {
    GroupCtx {
        actor,
        today: today(),
        limits,
    }
}

/// What a second computer reads from the folder that the first one wrote.
fn file_of(ws: &Workspace, name: &str) -> GroupsFile {
    let dir = folder(name);
    let store = MemoryKeyStore::new();
    publish_groups(ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    read_groups_file(&dir, &store, &Policy::default()).expect("read")
}

#[test]
fn the_groups_of_one_computer_arrive_whole_on_another() {
    let a = sample_with_groups();
    let file = file_of(&a, "arrive");
    let mut b = without_groups();
    let limits = Limits::default();
    let done = b
        .import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    assert_eq!(b.groups, a.groups);
    assert_eq!(done.groups, a.groups.groups.len());
    assert_eq!(done.memberships, a.groups.memberships.len());
    assert!(done.notes.is_empty(), "{:?}", done.notes);
}

#[test]
fn an_import_replaces_what_was_here_and_does_not_merge() {
    let a = sample_with_groups();
    let file = file_of(&a, "replace");
    let mut b = without_groups();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    b.create_group(&c, "Only here", GroupKind::Department, None)
        .expect("a group");
    b.groups.rev = 1;
    b.import_groups(&c, &file).expect("imported");
    // by its name: the ids are counters of each workspace, so the id of the group that was only
    // here is also one of the file's groups
    assert!(
        !b.groups.groups.iter().any(|g| g.name == "Only here"),
        "the group that was only here is gone"
    );
    assert!(b.groups.groups.iter().any(|g| g.name == "Engineering"));
}

#[test]
fn a_file_that_is_not_newer_is_refused_and_nothing_changes() {
    let a = sample_with_groups();
    let file = file_of(&a, "not-newer");
    let mut same = a.clone();
    let limits = Limits::default();
    let before = same.groups.clone();
    let refusal = error(same.import_groups(&ctx(ANNA, &limits), &file));
    assert_eq!(refusal.key, "azworkspace-groups-import-not-newer");
    assert_eq!(refusal.get("file"), Some(a.groups.rev.to_string().as_str()));
    assert_eq!(refusal.get("here"), Some(a.groups.rev.to_string().as_str()));
    assert_eq!(same.groups, before);
    // a workspace that has gone on since is refused too
    let mut ahead = a.clone();
    ahead.groups.rev += 5;
    assert_eq!(
        error(ahead.import_groups(&ctx(ANNA, &limits), &file)).key,
        "azworkspace-groups-import-not-newer"
    );
}

#[test]
fn only_an_admin_or_an_owner_of_the_workspace_imports() {
    let a = sample_with_groups();
    let file = file_of(&a, "who");
    let limits = Limits::default();
    let mut member = without_groups();
    let before = member.groups.clone();
    // a plain member, a guest and a person who is no one here
    for actor in [
        "clara@example.org",
        "emil@example.org",
        "nobody@example.org",
    ] {
        assert!(
            member.import_groups(&ctx(actor, &limits), &file).is_err(),
            "{actor} may not"
        );
    }
    assert_eq!(member.groups, before);
    // Ben is a plain member until he is made an admin
    assert!(member.import_groups(&ctx(BEN, &limits), &file).is_err());
    member
        .people
        .iter_mut()
        .find(|p| p.is(BEN))
        .expect("Ben")
        .role = Role::Admin;
    member
        .import_groups(&ctx(BEN, &limits), &file)
        .expect("an admin may");
}

#[test]
fn people_who_are_not_in_this_workspace_are_dropped_from_the_memberships_and_it_is_said() {
    let a = sample_with_groups();
    let file = file_of(&a, "strangers");
    let mut b = without_groups();
    let limits = Limits::default();
    b.remove_person("emil@example.org").expect("a person goes");
    let done = b
        .import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    assert!(b
        .groups
        .memberships
        .iter()
        .all(|m| b.person(&m.person).is_some_and(|p| !p.is("emil@example.org"))));
    assert!(
        done.notes
            .iter()
            .any(|n| n.key == "azworkspace-groups-heal-members"),
        "{:?}",
        done.notes
    );
    assert!(b.groups.memberships.len() < a.groups.memberships.len());
}

#[test]
fn a_name_over_its_cap_is_cut_and_it_is_said() {
    let mut a = sample_with_groups();
    let limits = Limits::default();
    a.groups
        .groups
        .iter_mut()
        .find(|g| g.name == "Sales")
        .expect("a group")
        .name = "S".repeat(limits.name_chars + 20);
    a.groups.rev += 1;
    let file = file_of(&a, "long-name");
    let mut b = without_groups();
    let done = b
        .import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    assert!(b
        .groups
        .groups
        .iter()
        .all(|g| g.name.chars().count() <= limits.name_chars));
    assert!(
        done.notes.iter().any(|n| n.key == "azworkspace-limit-name"),
        "{:?}",
        done.notes
    );
}

#[test]
fn a_loop_in_the_tree_is_cut_like_a_saved_file_is_repaired_on_load() {
    let mut a = sample_with_groups();
    let limits = Limits::default();
    let top: Vec<String> = a
        .groups
        .top_level()
        .iter()
        .filter(|g| g.kind == GroupKind::Department)
        .map(|g| g.id.clone())
        .collect();
    // two departments that sit in each other
    a.groups
        .groups
        .iter_mut()
        .find(|g| g.id == top[0])
        .expect("first")
        .parent = Some(top[1].clone());
    a.groups
        .groups
        .iter_mut()
        .find(|g| g.id == top[1])
        .expect("second")
        .parent = Some(top[0].clone());
    a.groups.rev += 1;
    let file = file_of(&a, "loop");
    let mut b = without_groups();
    let done = b
        .import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    assert!(
        done.notes
            .iter()
            .any(|n| n.key == "azworkspace-groups-heal-parent"),
        "{:?}",
        done.notes
    );
    for g in &b.groups.groups {
        assert!(
            b.groups.depth_of(&g.id).is_some(),
            "{} has a way to the top",
            g.id
        );
    }
}

#[test]
fn the_caps_of_this_workspace_hold_on_import() {
    let a = sample_with_groups();
    let file = file_of(&a, "caps");
    let mut b = without_groups();
    let tight = Limits {
        memberships: 3,
        ..Limits::default()
    };
    let done = b
        .import_groups(&ctx(ANNA, &tight), &file)
        .expect("imported");
    assert_eq!(b.groups.memberships.len(), 3);
    assert!(
        done.notes
            .iter()
            .any(|n| n.key == "azworkspace-groups-heal-cap-members"),
        "{:?}",
        done.notes
    );
}

#[test]
fn an_imported_workspace_does_not_import_the_same_file_twice() {
    let a = sample_with_groups();
    let file = file_of(&a, "twice");
    let mut b = without_groups();
    let limits = Limits::default();
    b.import_groups(&ctx(ANNA, &limits), &file).expect("first");
    assert_eq!(
        error(b.import_groups(&ctx(ANNA, &limits), &file)).key,
        "azworkspace-groups-import-not-newer"
    );
}

#[test]
fn the_roles_and_the_end_days_survive_the_trip() {
    let a = sample_with_groups();
    let file = file_of(&a, "roles");
    let mut b = without_groups();
    let limits = Limits::default();
    b.import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    let ends: Vec<&Membership> = b
        .groups
        .memberships
        .iter()
        .filter(|m| m.expires_on.is_some())
        .collect();
    assert!(!ends.is_empty(), "the guest of the project ends on a day");
    assert!(b
        .groups
        .memberships
        .iter()
        .any(|m| m.role == GroupRole::Owner));
    assert!(b
        .groups
        .memberships
        .iter()
        .any(|m| m.role == GroupRole::Admin));
    assert_eq!(
        b.groups.guest_membership_goes_up,
        a.groups.guest_membership_goes_up
    );
    assert_eq!(b.groups.account_policy, a.groups.account_policy);
}

#[test]
fn the_groups_are_the_same_in_every_view_after_the_import() {
    let a = sample_with_groups();
    let file = file_of(&a, "views");
    let mut b = without_groups();
    let limits = Limits::default();
    b.import_groups(&ctx(ANNA, &limits), &file)
        .expect("imported");
    let day = today();
    for person in ["anna@example.org", "clara@example.org", "emil@example.org"] {
        assert_eq!(
            b.groups_of(person, crate::groups::Closure::Effective, day),
            a.groups_of(person, crate::groups::Closure::Effective, day),
            "{person}"
        );
    }
}

/// Another workspace has other people under the same ids.
#[test]
fn a_file_of_another_workspace_puts_nobody_into_a_group_who_only_has_the_same_id() {
    let a = sample_with_groups();
    let file = file_of(&a, "other-ids");
    let limits = Limits::default();
    let mut b = without_groups();
    let clara = b.key_of("clara@example.org");
    let dora = b.key_of("dora@example.org");
    // Clara is somebody else here: no address, another name, the id of before
    let person = b.people.iter_mut().find(|p| p.id == clara).expect("Clara");
    (person.mail, person.name) = (None, "Somebody Else".to_string());
    // Dora has another id here and is known by the address
    b.people.iter_mut().find(|p| p.id == dora).expect("Dora").id = "person-70".to_string();
    b.import_groups(&ctx(ANNA, &limits), &file).expect("imported");
    assert!(b.groups.memberships.iter().all(|m| m.person != clara));
    assert!(b.groups.memberships.iter().any(|m| m.person == "person-70"));
}
