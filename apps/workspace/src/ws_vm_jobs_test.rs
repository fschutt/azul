//! The jobs of "Add server": the note about the key, the tokens that nothing needs, and the delete of a server that an earlier version
//! ordered. No test reaches a real provider.

use azul_storage::{keyring::KeyringError, testing::TempDir, transport::Method};
use azworkspace_core::{
    registrar::{JournalStore, Money},
    vm::{
        ordered::{VmIntent, VmState},
        token::entry_name,
    },
};
use azworkspace_testbeds::vm_sim::{Trouble, VmSim, TOKEN};

use super::*;
use crate::ws::Services;

fn env_in(services: &Services, dir: &TempDir) -> Env {
    Env { http: services.http.clone(), vm: services.vm.clone(), keyring: services.keyring.clone(), dir: dir.path().to_path_buf(), home: dir.path().to_path_buf() }
}

fn limits() -> Limits {
    Limits::default()
}

fn sim(services: &Services) -> VmSim {
    services.vm.world.as_ref().and_then(|world| world.sim(ProviderId::Hetzner)).cloned().expect("a simulator")
}

/// A server at Hetzner in the list, and in the account of the simulator.
fn ordered(services: &Services, env: &Env, state: VmState) -> VmIntent {
    let id = sim(services).place("azlin-1");
    let intent = VmIntent {
        seq: 1,
        provider: ProviderId::Hetzner,
        name: "azlin-1".to_string(),
        region: "nbg1".to_string(),
        size: "cx23".to_string(),
        price: Money::parse("5.99").expect("a price"),
        currency: "EUR".to_string(),
        at: 1_796_000_000,
        state,
        server_id: (state != VmState::Unknown).then_some(id),
        key_id: None,
        ipv4: Some("203.0.113.41".to_string()),
        delete_lost: false,
    };
    let list = VmJournalFile { intents: vec![intent.clone()], ..VmJournalFile::new() };
    services.vm.journal_in(&env.dir).save(&serde_json::to_vec(&list).expect("JSON")).expect("saved");
    intent
}

fn shown(intent: &VmIntent) -> ShownDelete {
    DeleteOrder::from_intent(intent).expect("a server").shown()
}

fn end_it(env: &Env, intent: &VmIntent) -> (Deletion, VmJournalFile, Sweep) {
    match run(Job::End { env: env.clone(), seq: intent.seq, shown: shown(intent) }, &limits()) {
        Answer::Ended { deletion, file, sweep, .. } => (deletion, file.expect("the list"), sweep),
        other => panic!("not the end: {other:?}"),
    }
}

fn swept(sweep: &Sweep, provider: ProviderId) -> &Swept {
    match sweep {
        Sweep::Looked(all) => &all.iter().find(|(id, _)| *id == provider).expect("one for each").1,
        Sweep::ListUnreadable => panic!("the list can be read"),
    }
}

/// A key store that cannot be read now: the person did not open it, or it is broken.
struct Shut;

impl KeyringStore for Shut {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Err(KeyringError::Failed("locked".to_string()))
    }
    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Ok(())
    }
    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Failed("locked".to_string()))
    }
}

#[test]
fn a_token_that_no_server_needs_is_taken_out_and_one_that_a_server_needs_stays() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-sweep"));
    let env = env_in(&services, &dir);
    for provider in [ProviderId::Hetzner, ProviderId::Vultr] {
        services.keyring.set(&entry_name(provider), TOKEN).expect("kept");
    }
    ordered(&services, &env, VmState::Ready);
    let Answer::Looked { file, sweep, pending } = run(Job::Look { env: env.clone() }, &limits()) else { panic!("not the look") };
    assert_eq!((file.expect("the list").intents.len(), pending), (1, Ok(None)));
    assert_eq!((swept(&sweep, ProviderId::Hetzner), swept(&sweep, ProviderId::Vultr), swept(&sweep, ProviderId::Linode)), (&Swept::InUse, &Swept::Removed, &Swept::Absent));
    assert_eq!(services.keyring.get(&entry_name(ProviderId::Vultr)), Ok(None));
    assert_eq!(services.keyring.get(&entry_name(ProviderId::Hetzner)), Ok(Some(TOKEN.to_string())));
    assert!(sim(&services).calls().is_empty(), "nobody asked the provider");
}

#[test]
fn a_list_that_cannot_be_read_keeps_every_token() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-unreadable"));
    let env = env_in(&services, &dir);
    services.keyring.set(&entry_name(ProviderId::Hetzner), TOKEN).expect("kept");
    services.vm.journal_in(&env.dir).save(b"{ half of a").expect("saved");
    let Answer::Looked { file, sweep, .. } = run(Job::Look { env }, &limits()) else { panic!("not the look") };
    assert!(file.is_err());
    assert_eq!(sweep, Sweep::ListUnreadable);
    assert_eq!(services.keyring.get(&entry_name(ProviderId::Hetzner)), Ok(Some(TOKEN.to_string())));
}

#[test]
fn the_server_is_deleted_with_the_kept_token_which_goes_with_the_last_server() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-end"));
    let env = env_in(&services, &dir);
    let intent = ordered(&services, &env, VmState::Ready);
    services.keyring.set(&entry_name(ProviderId::Hetzner), TOKEN).expect("kept");
    let (deletion, list, sweep) = end_it(&env, &intent);
    assert_eq!((deletion, list.intents[0].state), (Deletion::Deleted, VmState::Deleted));
    assert_eq!(swept(&sweep, ProviderId::Hetzner), &Swept::Removed);
    assert_eq!(sim(&services).calls().iter().filter(|(method, _)| *method == Method::Delete).count(), 1);
    assert!(sim(&services).servers().is_empty());
}

#[test]
fn a_server_without_a_token_or_without_a_number_is_ended_by_the_person_and_nothing_is_sent() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-by-hand"));
    let env = env_in(&services, &dir);
    let intent = ordered(&services, &env, VmState::Ready);
    let (deletion, list, _) = end_it(&env, &intent);
    assert!(matches!(deletion, Deletion::ByHand(_)), "no token: {deletion:?}");
    assert_eq!(list.intents[0].state, VmState::Ready);
    services.keyring.set(&entry_name(ProviderId::Hetzner), TOKEN).expect("kept");
    let intent = ordered(&services, &env, VmState::Unknown);
    let (deletion, list, _) = end_it(&env, &intent);
    assert!(matches!(deletion, Deletion::ByHand(_)), "no number: {deletion:?}");
    assert_eq!(list.intents[0].state, VmState::Unknown);
    assert!(sim(&services).calls().is_empty());
    // the person looked and it is gone
    let Answer::Ended { deletion, file, .. } = run(Job::Gone { env, seq: intent.seq }, &limits()) else { panic!("not the end") };
    assert_eq!((deletion, file.expect("the list").intents[0].state), (Deletion::Deleted, VmState::Deleted));
}

#[test]
fn a_provider_that_refuses_leaves_the_server_and_its_token() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-refused"));
    let env = env_in(&services, &dir);
    let intent = ordered(&services, &env, VmState::Ready);
    services.keyring.set(&entry_name(ProviderId::Hetzner), TOKEN).expect("kept");
    sim(&services).trouble_next(Trouble::Refuses(423));
    let (deletion, list, sweep) = end_it(&env, &intent);
    assert!(matches!(deletion, Deletion::Failed(_)), "{deletion:?}");
    assert_eq!((list.intents[0].state, swept(&sweep, ProviderId::Hetzner)), (VmState::Ready, &Swept::InUse));
}

#[test]
fn a_sheet_that_showed_something_else_deletes_nothing() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-mismatch"));
    let env = env_in(&services, &dir);
    let intent = ordered(&services, &env, VmState::Ready);
    services.keyring.set(&entry_name(ProviderId::Hetzner), TOKEN).expect("kept");
    let other = ShownDelete { address: "192.0.2.9".to_string(), ..shown(&intent) };
    let Answer::Ended { deletion, .. } = run(Job::End { env, seq: intent.seq, shown: other }, &limits()) else { panic!("not the end") };
    assert!(matches!(deletion, Deletion::Refused(_)), "{deletion:?}");
    assert!(sim(&services).calls().is_empty());
}

// ---- the key ----

fn make(env: &Env, at: MadeAt) -> Result<Pending, Words> {
    match run(Job::Key { env: env.clone(), role: ServerRole::Mail, at }, &limits()) {
        Answer::Key(made) => made,
        other => panic!("not a key: {other:?}"),
    }
}

#[test]
fn the_same_key_waits_for_whatever_vendor_is_opened_next() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-key"));
    let env = env_in(&services, &dir);
    let first = make(&env, MadeAt::Vendor("hetzner".to_string())).expect("a key");
    let second = make(&env, MadeAt::Vendor("vultr".to_string())).expect("a key");
    assert_eq!(first.key, second.key, "it may be at the first vendor already");
    assert_eq!(read_pending(dir.path()).map(|pending| pending.at), Some(MadeAt::Vendor("vultr".to_string())));
    // the flow was left: the key stays, and nothing goes on by itself
    assert!(matches!(run(Job::Leave { dir: dir.path().to_path_buf() }, &limits()), Answer::Noted));
    assert_eq!(read_pending(dir.path()), Some(Pending { at: MadeAt::Nowhere, ..second }));
    // it belongs to a server now
    assert!(matches!(run(Job::ForgetKey { dir: dir.path().to_path_buf() }, &limits()), Answer::Noted));
    assert_eq!(read_pending(dir.path()), None);
    assert!(matches!(run(Job::ForgetKey { dir: dir.path().to_path_buf() }, &limits()), Answer::Noted), "there is no note, as it should be");
    assert_ne!(make(&env, MadeAt::Own).expect("a key").key.key_id, first.key.key_id, "each server has a key of its own");
}

/// The public half may be at the vendor. A second key would be made without a word, and the server would take neither.
#[test]
fn a_key_store_that_cannot_be_read_is_no_reason_for_another_key() {
    let (services, dir) = (Services::sample(), TempDir::new("vm-key-shut"));
    let mut env = env_in(&services, &dir);
    let first = make(&env, MadeAt::Own).expect("a key");
    env.keyring = Arc::new(Shut);
    make(&env, MadeAt::Own).expect_err("the key store cannot be read");
    assert_eq!(read_pending(dir.path()), Some(first), "the note still names the first key");
    let Answer::Looked { pending, .. } = run(Job::Look { env }, &limits()) else { panic!("not the look") };
    assert!(pending.is_err(), "not known is not none");
}

#[cfg(unix)]
#[test]
fn the_pending_key_file_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(module_path!(), "the_pending_key_file_is_0600_in_a_folder_of_0700_under_umask_002", |base| {
        let (services, dir) = (Services::sample(), TempDir::new("vm-umask"));
        let env = Env { dir: base.join("workspace"), ..env_in(&services, &dir) };
        make(&env, MadeAt::Own).expect("a key");
        assert_eq!(mode_bits(&env.dir.join(PENDING_FILE)), 0o600, "the pending key file");
        assert_eq!(mode_bits(&env.dir), 0o700, "the workspace folder");
    });
}
