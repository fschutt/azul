use super::*;
use crate::testkit::Scratch;

#[test]
fn an_address_and_a_site_have_only_so_many_bodies_on_their_way() {
    let bodies = Arc::new(Bodies::default());
    let most = Most { of_a_site: 3, of_an_address: 2 };
    let ip = |text: &str| Some(text.parse::<IpAddr>().unwrap());
    // Two addresses of one /64 are one computer.
    let first = bodies.one_from(ip("2001:db8:1:2::1"), most).unwrap();
    let _second = bodies.one_from(ip("2001:db8:1:2::ffff"), most).unwrap();
    assert_eq!(bodies.one_from(ip("2001:db8:1:2:3::"), most).unwrap_err(), TooMany::OfTheAddress);
    let _other = bodies.one_from(ip("203.0.113.7"), most).unwrap();
    assert_eq!(bodies.one_from(None, most).unwrap_err(), TooMany::OfTheSite);
    drop(first);
    assert!(bodies.one_from(None, most).is_ok());
    assert_eq!(bodies.coming.lock().unwrap().len(), 2, "an address without a body is forgotten");
}

const MIB: u64 = 1024 * 1024;

#[test]
fn the_bodies_of_a_site_and_of_all_sites_have_only_so_much_of_the_disk() {
    let room = Scratch::new("bodies");
    let (all, here) = (Arc::new(OnDisk::default()), room.path());
    let (one, other) = (Bodies::default(), Bodies::default());
    let most = MostBytes { of_all_sites: 5 * MIB, of_a_site: 3 * MIB, stay_free: 0 };
    let mut first = one.space(&all, most);
    assert_eq!((first.up_to(1, here), first.up_to(MIB, here), first.up_to(MIB + 1, here)), (Ok(()), Ok(()), Ok(())));
    assert_eq!(all.0.load(Ordering::SeqCst), 2 * MIB, "it takes the steps that it needs, each once");
    let mut second = one.space(&all, most);
    assert_eq!(second.up_to(2 * MIB, here), Err(NoSpace::OfTheSite));
    assert_eq!(second.up_to(MIB, here), Ok(()));
    let mut third = other.space(&all, most);
    assert_eq!(third.up_to(3 * MIB, here), Err(NoSpace::OfAllSites));
    // What was refused is not counted, neither for the site nor for all.
    assert_eq!(third.up_to(2 * MIB, here), Ok(()));
    drop(first);
    assert_eq!(second.up_to(3 * MIB, here), Ok(()), "the first one gave its space back");
    drop((second, third));
    assert_eq!((all.0.load(Ordering::SeqCst), one.on_disk.0.load(Ordering::SeqCst), other.on_disk.0.load(Ordering::SeqCst)), (0, 0, 0));
}

#[test]
fn a_disk_that_is_nearly_full_takes_no_body() {
    let all = Arc::new(OnDisk::default());
    let mut body = Bodies::default().space(&all, MostBytes { of_all_sites: MIB, of_a_site: MIB, stay_free: u64::MAX });
    assert_eq!(body.up_to(1, Scratch::new("no-body").path()), Err(NoSpace::OnTheDisk));
    assert_eq!(all.0.load(Ordering::SeqCst), 0);
}
