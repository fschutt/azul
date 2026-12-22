use super::*;

fn visitor(signed_in: bool, groups: &str) -> VisitorClaims {
    let mut visitor = VisitorClaims { signed_in, ..VisitorClaims::default() };
    visitor.claims.insert("user.group".into(), Value::Bytes(groups.as_bytes().to_vec()));
    visitor
}

fn target(name: &str, host: &str, port: u16, who: Who) -> Target {
    Target { name: name.into(), host: host.into(), port, who: vec![who] }
}

#[test]
fn a_page_reaches_what_the_file_names_and_only_as_it_is_written_there() {
    let targets = [target("whois", "whois.denic.de", 43, Who::Anyone), target("time", "time.example", 37, Who::User), target("staff", "erp.example", 700, Who::Group("staff".into()))];
    let anon = visitor(false, "staff");
    let named = |named, visitor: &VisitorClaims| find(&targets, named, visitor).map(|target| target.name.as_str());
    assert_eq!(named(Named::Name("whois"), &anon), Some("whois"));
    assert_eq!(named(Named::To("whois.denic.de:43"), &anon), Some("whois"));
    assert_eq!(named(Named::To("WHOIS.denic.de:43"), &anon), Some("whois"));
    for other in ["whois.denic.de", "whois.denic.de:44", "whois.denic.de:043", "whois.denic.de:43 ", "whois.denic.de.:43", "whois.denic.de:43:43", "evil.example:43", "169.254.169.254:80", "[::1]:43", ":43", ":", "", "tcp://whois.denic.de:43"] {
        assert_eq!(named(Named::To(other), &anon), None, "{other}");
        assert_eq!(named(Named::Name(other), &anon), None, "{other}");
    }
    assert_eq!(named(Named::Name("whois.denic.de"), &anon), None);
    // Who asks counts: a claim without a sign-in is nothing.
    assert_eq!((named(Named::Name("time"), &anon), named(Named::Name("staff"), &anon)), (None, None));
    assert_eq!(named(Named::Name("time"), &visitor(true, "")), Some("time"));
    for (groups, wanted) in [("staff", true), ("a, staff ,b", true), ("a,staffer", false), ("", false), ("Staff", false)] {
        assert_eq!(named(Named::Name("staff"), &visitor(true, groups)).is_some(), wanted, "{groups}");
    }
    assert!(!is_one_of(&[], &visitor(true, "staff")), "nobody is named");
}
