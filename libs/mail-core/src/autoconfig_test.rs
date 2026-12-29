//! Finding the servers of an address, with documents and DNS answers that tests make up.

use super::*;

const MOZILLA: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="example.org">
    <domain>example.org</domain>
    <displayName>Example Mail</displayName>
    <incomingServer type="imap">
      <hostname>imap.example.org</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <authentication>password-cleartext</authentication>
      <username>%EMAILLOCALPART%</username>
    </incomingServer>
    <incomingServer type="pop3">
      <hostname>pop.example.org</hostname>
      <port>995</port>
      <socketType>SSL</socketType>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.%EMAILDOMAIN%</hostname>
      <port>587</port>
      <socketType>STARTTLS</socketType>
      <username>%EMAILADDRESS%</username>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

fn server(host: &str, port: u16) -> Server {
    Server {
        host: host.to_string(),
        port,
    }
}

#[test]
fn a_mozilla_document_gives_the_imap_and_the_smtp_server_and_the_login_form() {
    let found = parse_config(MOZILLA, "ada@example.org", Source::Autoconfig).unwrap();
    assert_eq!(found.imap, server("imap.example.org", 993));
    assert_eq!(found.imap_security, Security::Tls);
    assert_eq!(found.smtp, server("smtp.example.org", 587), "%EMAILDOMAIN% is the address's");
    assert_eq!(found.login, LoginName::LocalPart);
    assert_eq!(found.source, Source::Autoconfig);
}

/// The answer names no IMAP server: none at all, or a POP3 server alone.
fn without_imap(found: Option<Found>) -> bool {
    found.is_none_or(|found| found.imap.host.is_empty())
}

#[test]
fn a_server_that_would_take_the_password_unencrypted_or_with_a_bad_name_is_no_imap_answer() {
    let plain = MOZILLA.replace("<socketType>SSL</socketType>\n      <authentication>", "<socketType>plain</socketType>\n      <authentication>");
    assert!(without_imap(parse_config(&plain, "ada@example.org", Source::Autoconfig)));
    let injected = MOZILLA.replace("imap.example.org", "imap.example.org/evil?x=1");
    assert!(without_imap(parse_config(&injected, "ada@example.org", Source::Autoconfig)));
    let no_port = MOZILLA.replace("<port>993</port>", "<port>nothing</port>");
    assert!(without_imap(parse_config(&no_port, "ada@example.org", Source::Autoconfig)));
    // The document's POP3 server stands: it is the answer of a domain with POP3 only.
    let popped = parse_config(&plain, "ada@example.org", Source::Autoconfig).unwrap();
    assert_eq!(popped.pop3, Some((server("pop.example.org", 995), Security::Tls)));
    assert_eq!(popped.preferred(), Some(account::Incoming::Pop3));
    assert_eq!(parse_config("not xml at all", "ada@example.org", Source::Autoconfig), None);
    assert_eq!(parse_config("", "ada@example.org", Source::Autoconfig), None);
    // The second IMAP server is taken when the first is refused.
    let two = "<incomingServer type=\"imap\"><hostname>a.example.org</hostname><port>143</port><socketType>plain</socketType></incomingServer>\
               <incomingServer type=\"imap\"><hostname>b.example.org</hostname><port>143</port><socketType>STARTTLS</socketType></incomingServer>\
               <outgoingServer type=\"smtp\"><hostname>s.example.org</hostname><port>465</port><socketType>SSL</socketType></outgoingServer>";
    let found = parse_config(two, "ada@example.org", Source::Autoconfig).unwrap();
    assert_eq!((found.imap, found.imap_security), (server("b.example.org", 143), Security::StartTls));
}

#[test]
fn the_urls_follow_the_domain_and_a_plus_in_the_address_is_encoded() {
    assert_eq!(
        autoconfig_urls("a+b@Example.org"),
        vec![
            String::from("https://autoconfig.example.org/mail/config-v1.1.xml?emailaddress=a%2Bb%40Example.org"),
            String::from("https://example.org/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress=a%2Bb%40Example.org"),
        ]
    );
    assert_eq!(
        isp_database_url("ada@example.org").as_deref(),
        Some("https://autoconfig.thunderbird.net/v1.1/example.org")
    );
    assert!(autoconfig_urls("no-at-sign").is_empty());
    assert!(autoconfig_urls("ada@exa mple.org/x").is_empty(), "a domain that is no name asks nothing");
}

#[test]
fn the_best_srv_record_is_the_lowest_priority_highest_weight() {
    let srv = |priority, weight, port, target: &str| Srv { priority, weight, port, target: String::from(target) };
    let records = vec![srv(20, 5, 993, "slow.example.org"), srv(10, 1, 993, "mail.example.org"), srv(10, 9, 1993, "mail2.example.org")];
    assert_eq!(best(records), Some(server("mail2.example.org", 1993)));
    assert_eq!(best(vec![srv(0, 0, 0, ""), srv(1, 1, 993, "bad host.example.org")]), None, "no target is no service");
}

/// The tries `discover_with` makes, in order, over a made-up world.
struct World {
    documents: Vec<(String, String)>,
    srv: Vec<(String, Vec<Srv>)>,
    /// What the domain's JMAP address answers, by URL.
    probes: Vec<(String, Probe)>,
    asked: Vec<String>,
}

impl World {
    /// How many autoconfig documents the last run fetched (the SRV names it looked up are not counted).
    fn documents_asked(&self) -> usize {
        self.asked.iter().filter(|a| a.starts_with("https://") && a.contains("config-v1.1")).count()
    }

    fn run(&mut self, email: &str, options: Options) -> Option<Found> {
        let documents = self.documents.clone();
        let srv = self.srv.clone();
        let probes = self.probes.clone();
        let asked = std::cell::RefCell::new(Vec::new());
        let found = discover_with(
            email,
            options,
            &mut |url| {
                asked.borrow_mut().push(url.to_string());
                documents.iter().find(|(u, _)| u == url).map(|(_, xml)| xml.clone())
            },
            &mut |name| {
                asked.borrow_mut().push(name.to_string());
                srv.iter().find(|(n, _)| n == name).map(|(_, r)| r.clone()).unwrap_or_default()
            },
            &mut |url| probes.iter().find(|(u, _)| u == url).map(|(_, p)| p.clone()).unwrap_or_default(),
        );
        self.asked = asked.into_inner();
        found
    }
}

fn world() -> World {
    World {
        documents: Vec::new(),
        srv: Vec::new(),
        probes: Vec::new(),
        asked: Vec::new(),
    }
}

#[test]
fn the_domains_own_file_comes_first_then_its_well_known_path() {
    let mut w = world();
    w.documents.push((String::from("https://example.org/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress=ada%40example.org"), MOZILLA.to_string()));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!(found.source, Source::Autoconfig);
    assert_eq!(w.documents_asked(), 2, "the first path said nothing: {:?}", w.asked);
    w.documents.push((String::from("https://autoconfig.example.org/mail/config-v1.1.xml?emailaddress=ada%40example.org"), MOZILLA.replace("imap.example.org", "first.example.org")));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!(found.imap.host, "first.example.org");
    assert_eq!(w.documents_asked(), 1, "found at once: no other document is asked");
}

#[test]
fn srv_records_come_next_imaps_before_imap_and_a_missing_submission_falls_back_to_the_guess() {
    let mut w = world();
    w.srv.push((String::from("_imaps._tcp.example.org"), vec![Srv { priority: 0, weight: 1, port: 993, target: String::from("mail.example.org") }]));
    w.srv.push((String::from("_submission._tcp.example.org"), vec![Srv { priority: 0, weight: 1, port: 587, target: String::from("send.example.org") }]));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!((found.imap.clone(), found.imap_security, found.source), (server("mail.example.org", 993), Security::Tls, Source::Srv));
    assert_eq!(found.smtp, server("send.example.org", 587));
    let mut w = world();
    w.srv.push((String::from("_imap._tcp.example.org"), vec![Srv { priority: 0, weight: 1, port: 143, target: String::from("mail.example.org") }]));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!((found.imap_security, found.smtp), (Security::StartTls, server("smtp.example.org", 465)), "143 is STARTTLS; no submission: the guess");
}

#[test]
fn the_providers_known_by_heart_come_before_mozillas_database_which_is_asked_only_on_request_and_last() {
    let mut w = world();
    let found = w.run("ada@gmail.com", Options { isp_database: true }).unwrap();
    assert_eq!((found.source, found.imap.host.as_str()), (Source::Provider, "imap.gmail.com"));
    assert!(!w.asked.iter().any(|a| a.contains("thunderbird")), "{:?}", w.asked);
    // An unknown domain: nothing when the setting is off, and not a request to Mozilla.
    let mut w = world();
    w.documents.push((String::from("https://autoconfig.thunderbird.net/v1.1/example.org"), MOZILLA.to_string()));
    assert_eq!(w.run("ada@example.org", Options::default()), None);
    assert!(!w.asked.iter().any(|a| a.contains("thunderbird")), "off: the database is not asked: {:?}", w.asked);
    let found = w.run("ada@example.org", Options { isp_database: true }).unwrap();
    assert_eq!(found.source, Source::IspDatabase);
    assert!(w.asked.last().is_some_and(|a| a.contains("thunderbird")), "it is the last thing asked: {:?}", w.asked);
}

#[test]
fn a_host_name_has_labels_of_letters_digits_and_hyphens_only() {
    for good in ["imap.example.org", "a-b.c1.example", "localhost"] {
        assert!(is_host_name(good), "{good}");
    }
    for bad in ["", "a b.example", "-a.example", "a-.example", "a..example", "example.org/x", "ex_ample.org", &"a".repeat(64)] {
        assert!(!is_host_name(bad), "{bad}");
    }
}

// ---- a host that only DNS names ----

fn record(name: &str, port: u16, target: &str) -> (String, Vec<Srv>) {
    (format!("{name}.example.org"), vec![Srv { priority: 0, weight: 0, port, target: target.to_string() }])
}

/// The form of a person who typed the address alone, after discovery came back.
fn form_after(w: &mut World, incoming: account::Incoming) -> account::AccountForm {
    let mut form = account::AccountForm { email: String::from("ada@example.org"), incoming, ..account::AccountForm::default() };
    form.set_discovered("ada@example.org", w.run("ada@example.org", Options::default()).unwrap());
    form
}

/// Somebody in the same network answers DNS. Every sign-in needs an account, and an account needs the yes: until then no program has a place to send the
/// password to.
#[test]
fn no_account_signs_in_at_a_host_of_another_domain_that_only_dns_names_before_a_yes() {
    use account::{FormError, Incoming};
    let evil = "imap.evil.example";
    for (incoming, records) in [
        (Incoming::Imap, vec![record("_imaps._tcp", 993, evil)]),
        (Incoming::Imap, vec![record("_imap._tcp", 143, evil)]),
        (Incoming::Pop3, vec![record("_pop3s._tcp", 995, evil)]),
        (Incoming::Pop3, vec![record("_pop3._tcp", 110, evil)]),
        (Incoming::Jmap, vec![record("_jmap._tcp", 443, evil)]),
        (Incoming::Jmap, vec![record("_jmap._tcp", 8443, evil), record("_imaps._tcp", 993, "mail.example.org")]),
        // the mail is read at the domain, and only the outgoing server is somebody else's
        (Incoming::Imap, vec![record("_imaps._tcp", 993, "mail.example.org"), record("_submissions._tcp", 465, evil)]),
        (Incoming::Imap, vec![record("_imaps._tcp", 993, "mail.example.org"), record("_submission._tcp", 587, evil)]),
        // capital letters are the same host
        (Incoming::Imap, vec![record("_imaps._tcp", 993, "IMAP.Evil.Example")]),
    ] {
        let what = format!("{incoming:?} {records:?}");
        let mut form = form_after(&mut World { srv: records, ..world() }, incoming);
        assert_eq!(form.hosts_to_ask(), [evil], "{what}");
        assert_eq!(form.to_account(), Err(FormError::OtherHosts(vec![evil.to_string()])), "{what}");
        assert!(form.to_account().unwrap_err().to_string().contains(evil), "the sentence names the host");
        form.approved.push(evil.to_string());
        let account = form.to_account().unwrap();
        assert!(account.imap.host == evil || account.smtp.host == evil, "{what}");
        // the next answer is asked about again
        form.set_discovered("ada@example.org", form.discovered.clone().unwrap().1);
        assert!(form.to_account().is_err(), "{what}");
    }
}

#[test]
fn names_that_only_look_like_the_domain_lie_outside_of_it() {
    for host in ["notexample.org", "example.org.evil.example", "imap-example.org", "org"] {
        let form = form_after(&mut World { srv: vec![record("_imaps._tcp", 993, host)], ..world() }, account::Incoming::Imap);
        assert_eq!(form.hosts_to_ask(), [host]);
    }
}

#[test]
fn two_hosts_are_asked_about_together_and_a_yes_to_one_is_none_for_the_other() {
    let mut w = World { srv: vec![record("_imaps._tcp", 993, "imap.hoster.example"), record("_submissions._tcp", 465, "smtp.hoster.example")], ..world() };
    let mut form = form_after(&mut w, account::Incoming::Imap);
    assert_eq!(form.hosts_to_ask(), ["imap.hoster.example", "smtp.hoster.example"]);
    form.approved.push(String::from("imap.hoster.example"));
    assert_eq!(form.hosts_to_ask(), ["smtp.hoster.example"]);
    assert!(form.to_account().is_err());
}

#[test]
fn a_host_that_somebody_else_vouches_for_needs_no_question() {
    use account::Incoming;
    // the domain itself, and a name below it: the server has to show a certificate for that name
    for host in ["mail.example.org", "example.org", "Mail.Example.ORG"] {
        let form = form_after(&mut World { srv: vec![record("_imaps._tcp", 993, host)], ..world() }, Incoming::Imap);
        assert!(form.hosts_to_ask().is_empty() && form.to_account().is_ok(), "{host}");
    }
    // the document of the domain came over https; an SRV record for JMAP beside it is asked about when JMAP is chosen
    let document = (String::from("https://autoconfig.example.org/mail/config-v1.1.xml?emailaddress=ada%40example.org"), MOZILLA.replace("imap.example.org", "imap.hoster.example"));
    let mut w = World { documents: vec![document], srv: vec![record("_jmap._tcp", 443, "jmap.evil.example")], ..world() };
    assert_eq!(form_after(&mut w, Incoming::Imap).to_account().unwrap().imap.host, "imap.hoster.example");
    assert_eq!(form_after(&mut w, Incoming::Jmap).hosts_to_ask(), ["jmap.evil.example"]);
    // the person typed the host, or another address
    let mut w = World { srv: vec![record("_imaps._tcp", 993, "imap.hoster.example")], ..world() };
    let mut form = form_after(&mut w, Incoming::Imap);
    form.imap_host = String::from("imap.hoster.example");
    assert_eq!(form.to_account().unwrap().imap.host, "imap.hoster.example");
    let mut form = form_after(&mut w, Incoming::Imap);
    form.email = String::from("ben@example.net");
    assert_eq!(form.to_account().unwrap().imap.host, "imap.example.net");
}

/// An account of an Azlin drive has no incoming server, but it can send through the server that was found.
#[test]
fn the_outgoing_server_of_a_drive_is_asked_about_too() {
    let mut w = World { srv: vec![record("_imaps._tcp", 993, "imap.evil.example"), record("_submissions._tcp", 465, "smtp.evil.example")], ..world() };
    let mut form = form_after(&mut w, account::Incoming::Imap);
    form.azlin = true;
    form.token_url = String::from("https://token.example");
    form.drive_id = String::from("d_42");
    assert_eq!(form.hosts_to_ask(), ["smtp.evil.example"]);
    assert!(form.to_account().is_err());
}

// ---- POP3 and JMAP ----

fn pop3_only(host: &str) -> String {
    format!(
        "<incomingServer type=\"pop3\"><hostname>{host}</hostname><port>995</port><socketType>SSL</socketType></incomingServer>\
         <outgoingServer type=\"smtp\"><hostname>smtp.example.org</hostname><port>587</port><socketType>STARTTLS</socketType></outgoingServer>"
    )
}

#[test]
fn a_document_has_the_pop3_server_next_to_the_imap_one_and_a_domain_with_pop3_only_is_an_answer() {
    let found = parse_config(MOZILLA, "ada@example.org", Source::Autoconfig).unwrap();
    assert_eq!(found.pop3, Some((server("pop.example.org", 995), Security::Tls)));
    assert_eq!(found.preferred(), Some(account::Incoming::Imap));
    let only = parse_config(&pop3_only("pop.example.net"), "ada@example.org", Source::Autoconfig).unwrap();
    assert!(only.imap.host.is_empty());
    assert_eq!(only.pop3, Some((server("pop.example.net", 995), Security::Tls)));
    assert_eq!(only.preferred(), Some(account::Incoming::Pop3));
    // A POP3 server that would take the password unencrypted is no answer.
    let plain = pop3_only("pop.example.net").replace("SSL", "plain");
    assert_eq!(parse_config(&plain, "ada@example.org", Source::Autoconfig), None);
}

fn jmap_answer() -> Probe {
    Probe {
        status: 401,
        authenticate: true,
        ..Probe::default()
    }
}

#[test]
fn a_domain_that_asks_for_a_sign_in_at_its_jmap_address_speaks_jmap_and_that_is_the_preferred_protocol() {
    let mut w = world();
    w.probes.push((String::from("https://example.org/.well-known/jmap"), jmap_answer()));
    w.documents.push((String::from("https://autoconfig.example.org/mail/config-v1.1.xml?emailaddress=ada%40example.org"), MOZILLA.to_string()));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!(found.jmap, Some(String::new()));
    assert_eq!(found.imap.host, "imap.example.org", "the other servers are there too");
    assert_eq!(found.preferred(), Some(account::Incoming::Jmap));
    // A domain with JMAP and nothing else.
    let mut w = world();
    w.probes.push((String::from("https://example.org/.well-known/jmap"), jmap_answer()));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!((found.source, found.jmap.clone()), (Source::Jmap, Some(String::new())));
    assert!(found.imap.host.is_empty() && found.smtp.host.is_empty() && found.pop3.is_none());
    assert_eq!(found.preferred(), Some(account::Incoming::Jmap));
}

#[test]
fn a_session_shown_without_a_sign_in_and_a_redirect_to_one_are_jmap_too_and_a_page_that_is_none_is_not() {
    let mut w = world();
    let session = Probe {
        status: 200,
        body: String::from("{\"capabilities\":{\"urn:ietf:params:jmap:core\":{}}}"),
        ..Probe::default()
    };
    w.probes.push((String::from("https://example.org/.well-known/jmap"), session));
    assert!(w.run("ada@example.org", Options::default()).is_some_and(|f| f.jmap.is_some()));
    let mut w = world();
    w.probes.push((
        String::from("https://example.org/.well-known/jmap"),
        Probe { status: 307, location: Some(String::from("/jmap/session")), ..Probe::default() },
    ));
    w.probes.push((String::from("https://example.org/jmap/session"), jmap_answer()));
    assert!(w.run("ada@example.org", Options::default()).is_some_and(|f| f.jmap.is_some()));
    // A web page that answers 200 with HTML, a 401 of a login page without WWW-Authenticate, a 404.
    for answer in [
        Probe { status: 200, body: String::from("<html>welcome</html>"), ..Probe::default() },
        Probe { status: 401, authenticate: false, ..Probe::default() },
        Probe { status: 404, ..Probe::default() },
    ] {
        let mut w = world();
        w.probes.push((String::from("https://example.org/.well-known/jmap"), answer));
        assert_eq!(w.run("ada@example.org", Options::default()), None);
    }
}

#[test]
fn the_srv_record_of_jmap_names_the_host_and_a_known_provider_is_not_asked_at_all() {
    let mut w = world();
    w.srv.push((String::from("_jmap._tcp.example.org"), vec![Srv { priority: 0, weight: 1, port: 8443, target: String::from("jmap.example.net") }]));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!(found.jmap.as_deref(), Some("https://jmap.example.net:8443/.well-known/jmap"));
    // Fastmail is known by heart, and its JMAP is in the table: no probe of its domain.
    let mut w = world();
    w.probes.push((String::from("https://fastmail.com/.well-known/jmap"), jmap_answer()));
    let found = w.run("ada@fastmail.com", Options::default()).unwrap();
    assert_eq!(found.source, Source::Provider);
    assert_eq!(found.jmap, Some(String::new()));
    assert_eq!(found.pop3.as_ref().map(|p| p.0.host.as_str()), Some("pop.fastmail.com"));
}

#[test]
fn srv_records_for_pop3_alone_are_an_answer_with_the_pop3_server() {
    let mut w = world();
    w.srv.push((String::from("_pop3s._tcp.example.org"), vec![Srv { priority: 0, weight: 1, port: 995, target: String::from("pop.example.org") }]));
    let found = w.run("ada@example.org", Options::default()).unwrap();
    assert_eq!(found.pop3, Some((server("pop.example.org", 995), Security::Tls)));
    assert!(found.imap.host.is_empty());
    assert_eq!(found.preferred(), Some(account::Incoming::Pop3));
}
