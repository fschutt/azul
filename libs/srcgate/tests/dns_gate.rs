//! Gate: a public DNS service is asked in the places of a list that only shrinks.
//!
//! Who asks one for the domain of a mail address tells it whom a person writes to and hears from. The way for that is
//! `azlin-dns` (`libs/dns`): this computer's own DNS or no answer. The crates `microdns` and `micromail` have public
//! servers of their own and ask them when nothing else is said, and so do `MicroDns` and `MicroNet` of azlin-workspace-core:
//! those of their calls count as an address. Not seen: what a crate asks by itself (iroh, for the names of its relays).

use azul_srcgate::{
    find::{calls, idents, strings},
    Allow, Budget, Gate, Located, Orphans, Root, Rule,
};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
    Root { dir: "core/src", min_files: 20 },
    Root { dir: "layout/src", min_files: 50 },
    Root { dir: "dll/src", min_files: 50 },
    Root { dir: "iso/crates", min_files: 20 },
];

const ADDRESS: &str = "public-dns-address";
const DEFAULT: &str = "public-dns-by-default";

/// Shrinks only.
const ALLOWED: &[Allow] = &[
    Allow::rule("libs/mail-core/src/dkim.rs", DEFAULT, "Check DNS: does the world see the person's own records? The window names the servers"),
    Allow::rule("libs/workspace-core/src/dns.rs", DEFAULT, "MicroDns: what the world sees of the company's own domains and servers"),
    Allow::rule("libs/workspace-core/src/zone_net.rs", DEFAULT, "MicroNet: the name servers of the company's own domain, and the choice A public resolver"),
    Allow::rule("apps/workspace/src/ws.rs", DEFAULT, "the company's own domains and servers; the pages of a domain and of the reputation name whom they ask"),
    Allow::rule("apps/workspace/src/ws_look.rs", DEFAULT, "the line that names them"),
    Allow::rule("apps/workspace/src/ws_move_fakes.rs", DEFAULT, "a domain on its way to another registrar: does the world see the new name servers?"),
    Allow::rule("libs/workspace-testbeds/src/move_dns_sim.rs", DEFAULT, "a test bed: its servers are named, only the rest is the default"),
    Allow::rule("libs/workspace-core/src/stalwart_plan.rs", ADDRESS, "`ip route get`: a server's own address from its own table, no question to anybody"),
    Allow::rule("layout/src/telemetry/crash_mail.rs", DEFAULT, "a crash report to the maker of the program: his domain, none of the person's"),
    Allow::rule("iso/crates/azctl/src/ctl/cert_setup.rs", ADDRESS, "a server's certificate: does the world see the record? A setting names another one"),
    Allow::rule("iso/crates/azctl/src/ctl/config.rs", ADDRESS, "the DNS of a server without one, a setting"),
    Allow::rule("iso/crates/azctl/src/ctl/net.rs", ADDRESS, "a server's own name, asked from outside"),
    Allow::rule("iso/crates/azinit/src/util/dns.rs", ADDRESS, "a server whose own DNS is missing or fails, a setting"),
    Allow::rule("iso/crates/azinit/src/init/net.rs", ADDRESS, "a server for which neither node.toml nor DHCP names one"),
];

/// The addresses and names of public DNS services.
static PUBLIC: [&str; 21] = [
    "1.1.1.1", "1.0.0.1", "8.8.8.8", "8.8.4.4", "9.9.9.9", "149.112.112.112", "208.67.222.222", "208.67.220.220", "94.140.14.14", "2606:4700:4700::", "2001:4860:4860::",
    "2620:fe::", "cloudflare-dns.com", "one.one.one.one", "dns.google", "dns.quad9.net", "dns.adguard", "doh.opendns.com", "dns.nextdns.io", "dns0.eu", "dns4.eu",
];

/// The same built from numbers: `Ipv4Addr::new(8, 8, 8, 8)`, `IpAddr::from([1, 1, 1, 1])`.
fn from_numbers(t: &[Located]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (at, start) in t.iter().enumerate().filter(|(_, x)| x.tok.is_ident("new") || x.tok.is_ident("from")) {
        let of = |back: usize| at.checked_sub(back).and_then(|i| t.get(i)).and_then(|x| x.tok.ident());
        if !of(3).is_some_and(|name| name.ends_with("Addr") || name.ends_with("AddrV4")) {
            continue;
        }
        let inside = t[at + 1..].iter().take_while(|x| x.tok.ident().is_some() || ['(', '[', ','].iter().any(|c| x.tok.is_punct(*c)));
        let numbers: Vec<&str> = inside.filter_map(|x| x.tok.ident()).take(4).collect();
        if PUBLIC.contains(&numbers.join(".").as_str()) {
            lines.push(start.line);
        }
    }
    lines
}

fn address(t: &[Located]) -> Vec<usize> {
    let mut lines = from_numbers(t);
    lines.extend(strings(t, |text| {
        let text = text.to_ascii_lowercase();
        PUBLIC.iter().any(|p| {
            text.match_indices(p).any(|(at, _)| {
                // `11.1.1.1` and `1.1.1.10` are others.
                let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
                !(p.ends_with(|c: char| c.is_ascii_digit()) && (digit(text[..at].chars().next_back()) || digit(text[at + p.len()..].chars().next())))
            })
        })
    }));
    lines
}

/// The calls of `microdns` and `micromail` that ask public servers when they are told nothing else.
fn by_default(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = ["ResolverConfig::system", "ResolverConfig::public", "ResolverConfig::default", "Resolver::system", "Resolver::public", "Resolver::default", "DnsConfig::default", "Mailer::new", "MicroDns::default", "MicroNet::default"]
        .iter()
        .flat_map(|path| calls(t, path))
        .collect();
    let names = ["DEFAULT_DNS_SERVERS", "lookup_dns_records", "lookup_mx_records", "lookup_ip_addresses", "resolve_mx", "resolve_mx_server_ips"];
    lines.extend(names.iter().flat_map(|name| idents(t, name)));
    lines
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "a public DNS service is asked in the places of the list only",
        roots: ROOTS,
        rules: vec![
            Rule::new(
                ADDRESS,
                address,
                &[
                    "let s = \"1.1.1.1\";",
                    "let s = [\"8.8.4.4:53\"];",
                    "let s = \"https://cloudflare-dns.com/x\";",
                    "let s = \"tls://9.9.9.9#dns.quad9.net\";",
                    "let s = \"[2606:4700:4700::1111]:53\";",
                    "let s = Ipv4Addr::new(8, 8, 8, 8);",
                    "let s = std::net::IpAddr::from([9, 9, 9, 9]);",
                    "let s = SocketAddr::from(([1, 1, 1, 1], 53));",
                ],
                &["let s = \"11.1.1.1\";", "let s = \"192.168.1.1\";", "let s = \"8.8.8.80\";", "let s = \"dns.example.org\";", "let s = Ipv4Addr::new(10, 1, 1, 1);", "let p = padding(8, 8, 8, 8);"],
            ),
            Rule::new(
                DEFAULT,
                by_default,
                &[
                    "let r = microdns::Resolver::system();",
                    "let c = DnsConfig { timeout: 2, ..microdns::DnsConfig::default() };",
                    "let p = microdns::lookup_dns_records(name, 33, None);",
                    "let s = microdns::DEFAULT_DNS_SERVERS;",
                    "let m = micromail::Mailer::new(config);",
                    "let m = micromail::resolve_mx(domain);",
                    "let d = MicroDns::default();",
                ],
                &["let r = Resolver::new(ResolverConfig::new(servers));", "let d = Dns::of_this_computer(None);", "let m = micromail::sign_message(b, &c);"],
            ),
        ],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn a_public_dns_service_is_asked_in_the_places_of_the_list_only() {
    gate(ALLOWED).run();
}

#[test]
fn without_the_list_its_places_are_findings() {
    let wrong = gate(&[]).check(&azul_srcgate::workspace()).unwrap_err();
    for place in ALLOWED {
        assert!(wrong.iter().any(|w| w.starts_with(place.file)), "{}: {wrong:#?}", place.file);
    }
}
