use azlin_root::Listener;

use super::*;

const fn tcp(number: u16) -> Port {
    Port { protocol: Protocol::Tcp, number }
}

fn listener(port: Port, program: &str) -> Listener {
    Listener { port, program: Seen::Known(program.to_string()) }
}

fn around(listens: Vec<Listener>, firewall: Firewall) -> Around {
    Around { listens: Seen::Known(listens), sign_in: Seen::NotKnown, firewall, others: Seen::NotKnown, updates: Seen::NotKnown, restart: Seen::NotKnown }
}

fn known(around: &Around) -> Vec<Row> {
    match rows(around, 2222) {
        Seen::Known(rows) => rows,
        Seen::NotKnown => panic!("no lines"),
    }
}

#[test]
fn a_port_that_opened_since_is_ticked_too() {
    let mut rows = known(&around(vec![listener(tcp(443), "azproxy")], Firewall::On { open: BTreeSet::new() }));
    note_open(&mut rows, &BTreeSet::from([tcp(80), tcp(443)]));
    let said: Vec<(Port, &str, Stays)> = rows.iter().map(|row| (row.port, row.program.as_str(), row.stays)).collect();
    assert_eq!(said, [(tcp(80), "", Stays::Open), (tcp(443), "azproxy", Stays::Open)]);
}

#[test]
fn each_port_of_the_mail_server_is_a_usual_one() {
    assert_eq!(text(&mail()), "25, 80, 443, 465, 587, 993");
    assert!(mail().into_iter().all(|port| Usual::of(port) != Usual::Other));
}

/// A database that the whole internet can reach is closed unless somebody wants it open.
#[test]
fn websites_and_mail_are_ticked_and_the_rest_is_not() {
    let udp = Port { protocol: Protocol::Udp, number: 443 };
    let listens = vec![listener(tcp(2222), "sshd"), listener(tcp(443), "azproxy"), listener(tcp(443), "azproxy"), listener(udp, "azproxy"), listener(tcp(993), "stalwart"), listener(tcp(5432), "postgres")];
    let rows = known(&around(listens, Firewall::None));
    let said: Vec<(Port, &str, Usual, Stays)> = rows.iter().map(|row| (row.port, row.program.as_str(), row.usual, row.stays)).collect();
    assert_eq!(
        said,
        [
            (tcp(443), "azproxy", Usual::Web, Stays::Open),
            (tcp(993), "stalwart", Usual::Mail, Stays::Open),
            (tcp(5432), "postgres", Usual::Other, Stays::Shut),
            (udp, "azproxy", Usual::Web, Stays::Open),
        ],
        "each port once, and never the one of SSH"
    );
    assert_eq!(ticked(&rows), BTreeSet::from([tcp(443), tcp(993), udp]));
    assert_eq!(text(&ticked(&rows)), "443, 993, 443/udp");
}

/// A name chooses nothing, and what a stranger wrote into it is not shown as it came.
#[test]
fn a_program_that_calls_itself_a_website_stays_shut() {
    let name = format!("nginx\n\u{1b}[2J{}", "x".repeat(200));
    let rows = known(&around(vec![listener(tcp(4444), &name)], Firewall::None));
    assert_eq!((rows[0].usual, rows[0].stays), (Usual::Other, Stays::Shut));
    assert!(rows[0].program.starts_with("nginx[2Jx") && rows[0].program.chars().count() == NAME_MAX);
}

#[test]
fn a_server_that_is_locked_down_shows_what_is_open_now() {
    let open = BTreeSet::from([tcp(2222), tcp(443), tcp(8443)]);
    for firewall in [Firewall::On { open: open.clone() }, Firewall::Off { open: open.clone() }, Firewall::Differs { open }] {
        let rows = known(&around(vec![listener(tcp(443), "azproxy"), listener(tcp(25), "stalwart")], firewall));
        let said: Vec<(Port, &str, Stays)> = rows.iter().map(|row| (row.port, row.program.as_str(), row.stays)).collect();
        assert_eq!(said, [(tcp(25), "stalwart", Stays::Shut), (tcp(443), "azproxy", Stays::Open), (tcp(8443), "", Stays::Open)]);
    }
}

#[test]
fn without_what_listens_there_are_no_lines() {
    assert_eq!(rows(&Around { listens: Seen::NotKnown, ..around(Vec::new(), Firewall::None) }, 22), Seen::NotKnown);
}
