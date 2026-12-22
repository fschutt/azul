// Tests of the list of the hosts that answer (site_hosts.rs).
use super::*;

fn hosts() -> SiteHosts {
    SiteHosts::parse("[own]\ndomains = [\"azlin.io\"]\nup = [\"mail.azlin.io\"]\n[outside]\nexamples = []\n").unwrap()
}

fn copy(web: Option<&str>) -> AppCopy {
    AppCopy { web: web.map(str::to_string), ..AppCopy::default() }
}

#[test]
fn a_host_answers_when_it_is_in_the_list_whatever_stands_after_it() {
    let hosts = hosts();
    for address in ["https://mail.azlin.io", "https://mail.azlin.io/", "https://MAIL.azlin.io/a?b#c", "https://mail.azlin.io:443/x"] {
        assert!(hosts.answers(address), "{address}");
    }
    for address in ["https://docs.azlin.io", "https://mail.azlin.io.example.com", "https://azlin.io", "", "https://"] {
        assert!(!hosts.answers(address), "{address}");
    }
}

#[test]
fn an_app_keeps_the_address_of_its_web_version_only_when_the_host_answers() {
    let mut apps = IndexMap::new();
    apps.insert("AzMail".to_string(), copy(Some("https://mail.azlin.io")));
    apps.insert("AzWriter".to_string(), copy(Some("https://docs.azlin.io")));
    apps.insert("AzClock".to_string(), copy(None));
    let shown = hosts().shown(&apps);
    assert_eq!(shown["AzMail"].web.as_deref(), Some("https://mail.azlin.io"));
    assert_eq!(shown["AzWriter"].web, None);
    assert_eq!(shown["AzClock"].web, None);
    assert_eq!(apps["AzWriter"].web.as_deref(), Some("https://docs.azlin.io"), "the data itself is not changed");
}

#[test]
fn an_offer_is_shown_when_the_file_says_so_and_a_misspelt_one_is_refused() {
    let with = |text: &str| SiteHosts::parse(&format!("[own]\nup = []\n{text}"));
    assert!(!with("").unwrap().offers.cloud_ci, "an offer nobody names is not made");
    assert!(with("[offers]\ncloud_ci = true\n").unwrap().offers.cloud_ci);
    assert!(with("[offers]\ncloud_cl = true\n").is_err());
}

#[test]
fn the_file_of_the_site_is_valid_and_every_host_in_it_is_one_of_ours() {
    let SiteHosts { up, .. } = SiteHosts::embedded().unwrap();
    assert!(up.contains(&"ci.azlin.io".to_string()));
    for host in &up {
        assert!(host.ends_with(".azlin.io") && !host.contains('/'), "{host}");
    }
}
