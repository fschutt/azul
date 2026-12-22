//! The address of the DMARC line: the plan makes it, the same way for a domain with and without a
//! certificate, and it has no password.

use super::*;
use crate::limits::Limits;

fn spec() -> Spec {
    Spec::new("Example.org", Release::default(), &Limits::default()).unwrap()
}

fn lines(plan: &str) -> Vec<serde_json::Value> {
    plan.lines().map(|l| serde_json::from_str(l).expect("one JSON object per line")).collect()
}

#[test]
fn the_plan_makes_the_postmaster_a_group_of_the_domain_without_a_password() {
    for with_certificate in [true, false] {
        let plan = lines(&config_plan(&spec(), with_certificate));
        let accounts: Vec<&serde_json::Value> = plan.iter().filter(|l| l["object"] == "Account").collect();
        assert_eq!(accounts.len(), 1, "{with_certificate}");
        let line = accounts[0];
        assert_eq!((line["@type"].as_str(), line["matchOn"].clone()), (Some("upsert"), serde_json::json!(["name", "domainId"])));
        let (_, account) = line["value"].as_object().unwrap().iter().next().unwrap();
        assert_eq!(account["@type"], "Group");
        assert_eq!(account["name"], POSTMASTER);
        assert_eq!(account["domainId"], "#dom", "the domain of the same plan");
        assert!(account.get("credentials").is_none(), "an address that takes mail needs no login");
    }
}

#[test]
fn the_postmaster_comes_after_the_domain_so_that_its_reference_is_known() {
    let plan = lines(&config_plan(&spec(), true));
    let domain = plan.iter().position(|l| l["object"] == "Domain").expect("the domain");
    let account = plan.iter().position(|l| l["object"] == "Account").expect("the account");
    assert!(domain < account);
}

#[test]
fn the_address_of_the_dmarc_line_is_the_one_the_plan_makes() {
    let spec = spec();
    let records = crate::dns_records::mail_records(&crate::dns_records::MailSpec {
        domain: spec.domain.clone(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: Vec::new(),
        dmarc: crate::dns_records::DmarcPolicy::None,
    });
    let dmarc = records.iter().find(|r| r.name == "_dmarc").expect("a DMARC line");
    assert!(dmarc.value.contains(&format!("rua=mailto:{POSTMASTER}@{}", spec.domain)), "{}", dmarc.value);
}

#[test]
fn the_plan_holds_no_secret_for_the_postmaster() {
    let text = config_plan(&spec(), true);
    assert!(!text.to_ascii_lowercase().contains("secret"), "{text}");
    assert!(!text.contains(PASSWORD_PLACEHOLDER));
}
