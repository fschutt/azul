//! What a program says about an order after it was sent. The people are those of `company_test.rs`: Anna is the owner, with a phone and a laptop, and Carol
//! is a member.

use azlin_seams::{AccountKind, Hash48, Stamp};

use super::Became;
use crate::enroll::{
    company_test::{at, drawn, Company, DAY, HOUR, LATER},
    set_role, stop, GivenRole,
};

/// Anna makes Carol an admin and has no passkey with her, so it waits for a day. The answer is the hash of her order.
fn carol_is_admin_tomorrow(company: &mut Company) -> Hash48 {
    let (now, carol) = (at(LATER), company.carol.invitation().member);
    let order = company.on_the_phone(now, |inside| {
        set_role(&carol, GivenRole::Admin, inside, &mut drawn(60)).unwrap()
    });
    company.takes(&order, now);
    order.hash()
}

fn became(company: &Company, order: &Hash48, now: Stamp) -> Became {
    company.servers.log(now).became(order, now).unwrap()
}

#[test]
fn an_order_waits_and_then_it_counts() {
    let mut company = Company::of(AccountKind::Team);
    let order = carol_is_admin_tomorrow(&mut company);
    let until = at(LATER + DAY);
    let waits = Became::Waits { until };
    assert_eq!(became(&company, &order, at(LATER)), waits);
    assert_eq!(became(&company, &order, at(LATER + DAY - 1)), waits);
    assert_eq!(became(&company, &order, until), Became::Counts);
    // The log was read in the morning. Whether somebody has stopped the order since then nobody here can say.
    let read_early = company.servers.log(at(LATER + HOUR));
    assert_eq!(read_early.became(&order, until), Ok(waits));

    let another = Hash48::from_bytes([7; 48]);
    assert_eq!(became(&company, &another, until), Became::NotThere);
}

/// It was not Anna. She sees it on her laptop and stops it. RED when the order that stands in the log is shown as done.
#[test]
fn an_order_that_was_stopped_never_counts() {
    let mut company = Company::of(AccountKind::Team);
    let order = carol_is_admin_tomorrow(&mut company);
    let now = at(LATER + HOUR);
    let log = company.servers.log(now).at(now);
    let entry = log.waiting().next().unwrap().place;
    let stops = company.servers.read_on(&company.laptop, now, |inside| {
        let stops = stop(&entry, inside, &mut drawn(61)).unwrap();
        stops.change(inside).unwrap()
    });
    company.servers.take(&stops, now);
    for later in [now, at(LATER + 2 * DAY)] {
        assert_eq!(became(&company, &order, later), Became::Stopped);
    }
}
