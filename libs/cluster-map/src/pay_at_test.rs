//! Which sites a map can name.

use super::*;
use crate::fixture::{even, grid, pay_at};
use crate::map::{AccountKind, FreeAccount, MapError, Rule};

/// RED when a map counts under which everybody has to pay and nobody hears where, or when a new cluster names a site before the operator
/// did.
#[test]
fn whoever_has_to_pay_hears_where() {
    let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    assert_eq!(map.pay_at, PayAt::Nobody);
    let free = SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 1,
        seats: 1,
    });
    for (sign_up, site, good) in [
        (SignUp::Paid, PayAt::Nobody, false),
        (SignUp::Paid, pay_at(), true),
        (SignUp::Invited, PayAt::Nobody, true),
        (SignUp::Invited, pay_at(), true),
        (free, PayAt::Nobody, true),
        (free, pay_at(), true),
    ] {
        (map.sign_up, map.pay_at) = (sign_up, site);
        let judged = map.validate();
        assert_eq!(judged.is_ok(), good, "{sign_up:?} {:?}", map.pay_at);
        assert!(matches!(judged, Ok(()) | Err(MapError::Invalid(_))));
    }
}

/// RED when a map reads whose site is more than a name: with a port or a path an app would open another page than the one that it shows.
#[test]
fn a_site_is_a_name_and_nothing_else() {
    let read = |text: &str| serde_json::from_str::<PayAt>(text).ok();
    let site = |host: &str| format!(r#"{{"site":{{"host":"{host}"}}}}"#);
    let host = HostName::parse("pay.example.com").expect("a name");
    assert_eq!(
        read(&site("pay.example.com")),
        Some(PayAt::Site { host: host.clone() })
    );
    assert_eq!(read(r#""nobody""#), Some(PayAt::Nobody));
    assert_eq!(
        serde_json::to_string(&PayAt::Site { host }).ok(),
        Some(site("pay.example.com"))
    );
    for other in [
        "https://pay.example.com",
        "pay.example.com/",
        "pay.example.com:443",
        "anna@pay.example.com",
        "Pay.example.com",
        "192.0.2.7",
        "nobody",
        "",
    ] {
        assert_eq!(read(&site(other)), None, "{other}");
    }
    assert_eq!(
        read(r#"{"site":{"host":"pay.example.com","port":444}}"#),
        None
    );
}
