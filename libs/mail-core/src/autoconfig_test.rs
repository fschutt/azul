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

/// A DNS answer with these SRV records (names written in full, as a test may).
fn packet(records: &[(u16, u16, u16, &str)]) -> Vec<u8> {
    fn name(out: &mut Vec<u8>, text: &str) {
        for label in text.split('.').filter(|l| !l.is_empty()) {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
    }
    let mut out = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, records.len() as u8, 0, 0, 0, 0];
    name(&mut out, "_imaps._tcp.example.org");
    out.extend_from_slice(&[0, 33, 0, 1]);
    for (priority, weight, port, target) in records {
        out.extend_from_slice(&[0xC0, 12, 0, 33, 0, 1, 0, 0, 1, 0x2C]);
        let mut data = Vec::new();
        for n in [priority, weight, port] {
            data.extend_from_slice(&n.to_be_bytes());
        }
        name(&mut data, target);
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(&data);
    }
    out
}

#[test]
fn srv_answers_are_read_through_their_compressed_names_and_the_best_is_the_lowest_priority_highest_weight() {
    let records = parse_srv_answers(&packet(&[(20, 5, 993, "slow.example.org"), (10, 1, 993, "mail.example.org"), (10, 9, 1993, "mail2.example.org")]));
    assert_eq!(records.len(), 3);
    assert_eq!(records[1], Srv { priority: 10, weight: 1, port: 993, target: String::from("mail.example.org") });
    assert_eq!(best(records), Some(server("mail2.example.org", 1993)));
    assert_eq!(best(parse_srv_answers(&packet(&[(0, 0, 0, "."), (1, 1, 993, "bad host.example.org")]))), None, "'.' is no service");
    assert!(parse_srv_answers(&[1, 2, 3]).is_empty(), "a short packet holds nothing");
    let mut cut = packet(&[(1, 1, 993, "mail.example.org")]);
    cut.truncate(cut.len() - 5);
    assert!(parse_srv_answers(&cut).is_empty(), "a cut record is not read");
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
