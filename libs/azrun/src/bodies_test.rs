use super::*;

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
