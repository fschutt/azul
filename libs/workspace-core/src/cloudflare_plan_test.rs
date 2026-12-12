//! What the planner does with the awkward records of a zone: an alias at a name, a record behind
//! Cloudflare's proxy, a value in either spelling. The planner is the same for every provider.

use super::*;
use crate::dns_records::{Need, State};

fn wanted(role: Role, fqdn: &str, kind: Kind, value: &str) -> Expected {
    Expected { role, name: fqdn.to_string(), fqdn: fqdn.to_string(), kind, value: value.to_string(), need: Need::Required, ttl: 3600, state: State::Waiting }
}

fn there(id: &str, kind: &str, name: &str, content: &str, ours: bool, proxied: bool) -> CfRecord {
    CfRecord { id: id.to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 3600, priority: None, proxied, comment: ours.then(|| COMMENT.to_string()) }
}

fn mail_set() -> Vec<Expected> {
    vec![
        wanted(Role::MailExchanger, "example.org", Kind::Mx, "10 mail.example.org"),
        wanted(Role::Address, "mail.example.org", Kind::A, "203.0.113.7"),
        wanted(Role::Alias, "autoconfig.example.org", Kind::Cname, "mail.example.org"),
    ]
}

#[test]
fn a_mail_host_behind_the_proxy_is_not_the_record_we_want_even_with_the_right_address() {
    let all = mail_set();
    let existing = [there("a1", "A", "mail.example.org", "203.0.113.7", false, true)];
    let plan = plan_records(&all, &existing);
    assert!(matches!(&plan[1], Change::Conflict(_, ids) if ids == &["a1".to_string()]), "{:?}", plan[1]);
    // the same record with the cloud grey is what we want
    let grey = [there("a1", "A", "mail.example.org", "203.0.113.7", false, false)];
    assert!(matches!(&plan_records(&all, &grey)[1], Change::Keep(_)));
}

#[test]
fn a_proxied_record_of_ours_is_replaced_by_one_that_is_not() {
    let all = mail_set();
    let existing = [there("a1", "A", "mail.example.org", "203.0.113.7", true, true)];
    assert!(matches!(&plan_records(&all, &existing)[1], Change::Replace(_, ids) if ids == &["a1".to_string()]));
}

#[test]
fn a_page_behind_the_proxy_is_left_as_it_is() {
    // a web page may use the proxy: only the mail names may not
    let page = [wanted(Role::Address, "docs.example.org", Kind::A, "203.0.113.9"), wanted(Role::Address, "docs.example.org", Kind::A, "203.0.113.10")];
    let existing = [there("p1", "A", "docs.example.org", "203.0.113.9", false, true)];
    let plan = plan_records(&page, &existing);
    assert!(matches!(&plan[0], Change::Keep(_)), "{:?}", plan[0]);
    assert!(matches!(&plan[1], Change::Create(_)), "{:?}", plan[1]);
}

#[test]
fn an_alias_at_a_name_stands_in_the_way_of_every_other_record_there() {
    let all = mail_set();
    // the user's alias at the mail host; our address cannot sit beside it
    let existing = [there("c1", "CNAME", "mail.example.org", "other.example.net", false, false)];
    let plan = plan_records_checking_aliases(&all, &existing);
    assert!(matches!(&plan[1], Change::Conflict(_, ids) if ids == &["c1".to_string()]), "{:?}", plan[1]);
    // a TXT line at a name with an alias is in the way too
    let txt = [wanted(Role::Spf, "mail.example.org", Kind::Txt, "v=spf1 mx ~all")];
    assert!(matches!(&plan_records_checking_aliases(&txt, &existing)[0], Change::Conflict(..)));
    // an alias of ours is replaced
    let ours = [there("c1", "CNAME", "mail.example.org", "other.example.net", true, false)];
    assert!(matches!(&plan_records_checking_aliases(&all, &ours)[1], Change::Replace(..)));
}

#[test]
fn an_alias_at_the_apex_is_left_alone_and_the_lines_of_the_apex_are_made_beside_it() {
    // Cloudflare shows a flattened alias at the apex as a CNAME; the others call it ALIAS. It is the user's website.
    for kind in ["CNAME", "ALIAS"] {
        let existing = [there("c0", kind, "example.org", "site.example.net", false, false)];
        let all = [wanted(Role::MailExchanger, "example.org", Kind::Mx, "10 mail.example.org"), wanted(Role::Spf, "example.org", Kind::Txt, "v=spf1 mx ~all")];
        let mut apex = all.clone();
        for w in &mut apex {
            w.name = "@".to_string();
        }
        let plan = plan_records_checking_aliases(&apex, &existing);
        assert!(plan.iter().all(|c| matches!(c, Change::Create(_))), "{kind}: {plan:?}");
    }
}

#[test]
fn an_address_wanted_at_the_name_of_an_apex_alias_is_in_its_way() {
    // a page at the apex has the whole name as its name: an address beside the alias is refused by the service
    let existing = [there("c0", "CNAME", "example.org", "site.example.net", false, false)];
    let page = [wanted(Role::Address, "example.org", Kind::A, "203.0.113.9")];
    assert!(matches!(&plan_records_checking_aliases(&page, &existing)[0], Change::Conflict(_, ids) if ids == &["c0".to_string()]));
}

#[test]
fn a_wanted_alias_is_blocked_by_any_other_record_at_its_name_but_not_by_its_own_value() {
    let all = mail_set();
    let a_here = [there("x1", "A", "autoconfig.example.org", "198.51.100.1", false, false)];
    assert!(matches!(&plan_records_checking_aliases(&all, &a_here)[2], Change::Conflict(..)));
    let same = [there("c2", "CNAME", "autoconfig.example.org", "mail.example.org.", false, false)];
    assert!(matches!(&plan_records_checking_aliases(&all, &same)[2], Change::Keep(_)), "the final dot does not matter");
}

#[test]
fn a_text_value_is_the_same_in_every_spelling() {
    let spf = [wanted(Role::Spf, "example.org", Kind::Txt, "v=spf1 mx ~all")];
    for content in ["v=spf1 mx ~all", "\"v=spf1 mx ~all\"", "\"v=spf1 \" \"mx ~all\""] {
        let existing = [there("t1", "TXT", "example.org", content, false, false)];
        assert!(matches!(&plan_records(&spf, &existing)[0], Change::Keep(_)), "{content}");
    }
}

#[test]
fn cloudflare_leaves_an_alias_to_its_batch_which_is_refused_whole_and_writes_nothing() {
    // `plan_records` is the planner of the Cloudflare client: one batch, one verdict from Cloudflare
    let all = mail_set();
    let existing = [there("c1", "CNAME", "mail.example.org", "other.example.net", false, false)];
    assert!(matches!(&plan_records(&all, &existing)[1], Change::Create(_)));
    assert!(matches!(&plan_records_checking_aliases(&all, &existing)[1], Change::Conflict(..)));
}
