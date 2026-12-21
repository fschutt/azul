use super::*;
use crate::pki;

const NOW: u64 = 1_800_000_000;

fn read(pki: &pki::Pki, limits: &Limits) -> Result<Loaded, Failure> {
    load(&pki.chain_pem, &pki.key_pem, limits, Policy::Hybrid, NOW)
}

#[test]
fn a_refusal_is_an_integrity_failure_with_its_code() {
    let old = pki::make(&["a.test"], (1_577_836_800, 1_580_515_200), 1);
    let error = read(&old, &Limits::default()).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (65, "certificate-expired"));
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let other = pki::make_with(&["a.test"], pki::LONG, 1, 9);
    let error = load(&one.chain_pem, &other.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (65, "certificate-key"));
}

#[test]
fn the_caps_are_the_settings_and_the_refusal_names_the_setting() {
    let pki = pki::make(&["a.test"], pki::LONG, 1);
    let cases: [(&str, fn(&mut Limits, &pki::Pki)); 3] = [
        ("chain-bytes", |limits, pki| limits.chain_bytes = pki.chain_pem.len() - 1),
        ("key-bytes", |limits, pki| limits.key_bytes = pki.key_pem.len() - 1),
        ("chain-certs", |limits, _| limits.chain_certs = 1),
    ];
    for (setting, shrink) in cases {
        let mut small = Limits::default();
        shrink(&mut small, &pki);
        let error = read(&pki, &small).unwrap_err();
        assert_eq!(error.code, "certificate-too-big");
        assert!(error.message.contains(&format!("(setting {setting})")), "{}", error.message);
        assert!(crate::limits::SETTINGS.iter().any(|known| known.name == setting), "{setting} is a setting");
    }
    read(&pki, &Limits::default()).unwrap();
}

#[test]
fn a_site_needs_a_certificate_with_a_host_name() {
    for hosts in [&[][..], &["192.0.2.7"][..]] {
        let error = read(&pki::make(hosts, pki::LONG, 1), &Limits::default()).unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (65, "certificate-bad"), "{hosts:?}");
        assert!(error.message.contains("names no host"), "{}", error.message);
    }
}

#[test]
fn first_host_is_the_first_exact_name_of_the_leaf() {
    let of = |hosts: &[&str]| first_host(&pki::make(hosts, pki::LONG, 1).chain_pem);
    assert_eq!(of(&["*.pages.test", "pages.test", "www.pages.test"]).as_deref(), Some("pages.test"));
    assert_eq!(of(&["*.pages.test"]), None);
    assert_eq!(first_host(b"not a chain"), None);
    assert_eq!(of(&["Example.test"]).as_deref(), Some("example.test"));
}
