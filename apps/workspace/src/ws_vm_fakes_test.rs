use azul_storage::transport::Method;
use azworkspace_core::{limits::Limits, vm::hetzner::Hetzner, vm::provider::VmProvider};

use super::*;

fn token() -> azworkspace_core::stalwart_plan::Secret {
    azworkspace_core::stalwart_plan::Secret::new(SAMPLE_VM_TOKEN)
}

#[test]
fn the_web_serves_the_four_providers_and_the_shop_of_buyvm_and_nothing_else() {
    for dialect in Dialect::all() {
        assert!(VmWorld::serves(&format!("https://{}/anything", dialect.host())), "{dialect:?}");
    }
    assert!(VmWorld::serves(&format!("https://{}/cart.php?gid=1", buyvm_sim::HOST)));
    for other in ["https://example.org/", "https://api.cloudflare.com/client/v4/zones", "not a url", ""] {
        assert!(!VmWorld::serves(other), "{other}");
    }
}

#[test]
fn every_provider_with_an_interface_has_an_account_of_its_own_and_buyvm_has_none() {
    let world = VmWorld::new();
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert!(world.sim(provider).is_some(), "{provider:?}");
    }
    assert!(world.sim(ProviderId::BuyVm).is_none());
    world.sim(ProviderId::Hetzner).expect("a simulator").reprice("cx23", "9.99");
    let vultr = world.sim(ProviderId::Vultr).expect("a simulator");
    assert!(vultr.servers().is_empty() && vultr.ledger().is_empty());
}

#[test]
fn the_catalog_is_read_through_the_web_and_a_read_does_not_use_up_the_lost_call() {
    let world = VmWorld::new();
    world.lose_next_create(Lose::Before);
    let list = Hetzner::production(&world, token(), Limits::default()).catalog().expect("the catalog is read");
    assert!(!list.is_empty());
    let sim = world.sim(ProviderId::Hetzner).expect("a simulator");
    assert!(sim.calls().iter().all(|(method, _)| *method == Method::Get), "a read is a read");
    assert!(world.lose.lock().expect("the lock").is_some(), "the lost call is still waiting for a create");
}

#[test]
fn a_sample_run_has_a_journal_in_memory_that_every_job_shares_and_a_run_for_users_has_a_file() {
    let sample = VmServices::sample(VmWorld::new());
    let one = sample.journal_in(Path::new("/azworkspace-test-nothing-is-written-here"));
    let two = sample.journal_in(Path::new("/azworkspace-test-nothing-is-written-here"));
    assert!(Arc::ptr_eq(&one, &two));
    let real = VmServices::real();
    assert!(real.journal.is_none() && real.world.is_none());
}
