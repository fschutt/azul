use azul_storage::testing::TempDir;

use super::*;

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

#[test]
fn the_web_serves_the_four_companies_and_nothing_else() {
    for dialect in Dialect::all() {
        assert!(VmWorld::serves(&format!("https://{}/anything", dialect.host())), "{dialect:?}");
    }
    for other in ["https://example.org/", "https://my.frantech.ca/cart.php?gid=37", "https://api.cloudflare.com/client/v4/zones", "not a url", ""] {
        assert!(!VmWorld::serves(other), "{other}");
    }
}

#[test]
fn every_company_with_an_interface_has_an_account_of_its_own() {
    let world = VmWorld::new();
    let _id = world.sim(ProviderId::Hetzner).expect("a simulator").place("azlin-1");
    assert_eq!(world.sim(ProviderId::Hetzner).expect("a simulator").servers().len(), 1);
    for provider in [ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert!(world.sim(provider).expect("a simulator").servers().is_empty(), "{provider:?}");
    }
    assert!(world.sim(ProviderId::BuyVm).is_none());
}

#[test]
fn a_sample_run_has_one_list_in_memory_and_reads_no_folder() {
    let sample = VmServices::sample(VmWorld::new());
    let (one, two) = (sample.journal_in(Path::new(NOWHERE)), sample.journal_in(Path::new(NOWHERE)));
    assert!(Arc::ptr_eq(&one, &two));
    one.save(&serde_json::to_vec(&VmJournalFile::new()).expect("JSON")).expect("saved");
    assert_eq!(sample.lists_of(Path::new(NOWHERE), Path::new(NOWHERE)).expect("the lists").len(), 1);
}

/// A token is shared by every account of the computer: a list that cannot be read is not a list without servers.
#[test]
fn a_run_for_users_asks_the_folders_and_one_that_cannot_be_read_is_an_error() {
    let home = TempDir::new("vm-lists");
    let real = VmServices::real();
    assert!(real.world.is_none());
    assert!(real.lists_of(home.path(), home.path()).expect("no list yet").iter().all(|list| list.intents.is_empty()));
    std::fs::write(home.path().join(JOURNAL_FILE), b"{ half of a").expect("a file");
    assert_eq!(real.lists_of(home.path(), home.path()).expect_err("not known").key, "azworkspace-vm-journal-unreadable");
}
