use azlin_orders::{
    frame::{self, Undo},
    Ended, Number, Refusal,
};

use super::{
    bed::{Bed, Sshd, Updating},
    *,
};
use crate::{Firewall, OtherFirewall, Restart, SignIn, Updates};

type Own = Ended<Done, No>;

fn tcp(number: u16) -> Port {
    Port { protocol: Protocol::Tcp, number }
}

fn ports(numbers: &[u16]) -> BTreeSet<Port> {
    numbers.iter().map(|&number| tcp(number)).collect()
}

fn listener(program: &str, number: u16) -> Listener {
    Listener { port: tcp(number), program: Seen::Known(program.to_string()) }
}

fn lock_down(bed: &Bed, open: &[u16]) -> Own {
    bed.owned.own(Order::LockDown { open: ports(open) })
}

fn around(bed: &Bed) -> Around {
    match bed.owned.own(Order::LookAround) {
        Ended::Done(Done::Around(around)) => around,
        other => panic!("{other:?}"),
    }
}

/// The app connects anew and says yes.
fn keep(bed: &Bed, of: Number) {
    bed.owned.bed.later(Duration::from_secs(5));
    assert_eq!(bed.owned.frame(frame::Order::Keep { of }), Ended::Done(frame::Done::Kept));
}

/// Nothing of a lock down is left.
fn is_as_before(bed: &Bed) {
    assert!(!bed.has(ADDITION) && !bed.has(RULES));
    assert!(bed.server.kernel.borrow().is_none());
}

#[test]
fn a_new_server_shows_what_everybody_can_reach() {
    let bed = Bed::new("root-around");
    assert_eq!(
        around(&bed),
        Around {
            // the one that listens for the server itself is not in it
            listens: Seen::Known(vec![listener("sshd", 22), listener("mariadbd", 3306)]),
            sign_in: Seen::Known(SignIn::Password),
            firewall: Firewall::None,
            others: Seen::Known(BTreeSet::new()),
            updates: Seen::Known(Updates::Off),
            restart: Seen::Known(Restart::NotNeeded),
        }
    );
    // each part that cannot be read says so, and the others are still there
    bed.listeners_unreadable();
    bed.owned.bed.put("/etc/shadow", "nonsense\n");
    bed.owned.bed.put("/run/reboot-required", "");
    bed.owned.bed.home.place().make_folder(Path::new("/etc/ufw"), 0o755).unwrap();
    bed.owned.bed.put("/etc/ufw/ufw.conf", "# on\nENABLED=yes\n");
    bed.server.updating.set(Updating::NoDebian);
    let around = around(&bed);
    assert_eq!((around.listens, around.sign_in, around.updates), (Seen::NotKnown, Seen::NotKnown, Seen::NotKnown));
    assert_eq!((around.others, around.restart), (Seen::Known(BTreeSet::from([OtherFirewall::Ufw])), Seen::Known(Restart::Needed)));
}

#[test]
fn a_lock_down_shuts_everything_but_ssh_and_stays_after_the_yes() {
    let bed = Bed::new("root-lock");
    let shut_out = vec![listener("mariadbd", 3306)];
    assert_eq!(lock_down(&bed, &[]), Ended::Done(Done::LockedDown { open: ports(&[22]), shut_out }));
    let rules = bed.server.kernel.borrow().clone().unwrap();
    assert!(rules.contains("policy drop") && rules.contains("tcp dport { 22 } accept") && !rules.contains("udp dport {"));
    assert_eq!(bed.owned.bed.text(RULES), rules);
    assert_eq!((bed.called("systemctl reload ssh.service"), bed.called("systemctl enable --quiet azlin-root-firewall.service")), (1, 1));
    // nothing else is done before the yes
    let of = Number::new(1);
    assert_eq!(bed.owned.own(Order::LookAround), Ended::Refused(Refusal::Waiting { of }));
    keep(&bed, of);
    bed.owned.bed.later(LIMIT * 3);
    assert_eq!(bed.owned.timer(), Ok(Undo::Quiet));
    let around = around(&bed);
    assert_eq!((around.sign_in, around.firewall), (Seen::Known(SignIn::KeyOnly), Firewall::On { open: ports(&[22]) }));
}

#[test]
fn without_a_yes_the_server_is_as_before() {
    let bed = Bed::new("root-back");
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[]) else { panic!() };
    let of = bed.owned.now();
    bed.owned.bed.later(LIMIT);
    assert_eq!(bed.owned.timer(), Ok(Undo::CameBack { of }));
    is_as_before(&bed);
    assert_eq!(bed.called("systemctl reload ssh.service"), 2, "sshd has its old settings again");
    assert_eq!(around(&bed).sign_in, Seen::Known(SignIn::Password));
}

#[test]
fn the_port_that_the_owner_uses_stays_open_and_an_unknown_one_stops_everything() {
    let bed = Bed::new("root-port");
    *bed.owned.bed.machine.way_in.borrow_mut() = Read::Known(BTreeSet::from([2222]));
    let Ended::Done(Done::LockedDown { open, .. }) = lock_down(&bed, &[443]) else { panic!() };
    assert_eq!(open, ports(&[22, 443, 2222]), "and so does another port of sshd");

    let bed = Bed::new("root-port-unknown");
    *bed.owned.bed.machine.way_in.borrow_mut() = Read::NotThere;
    assert_eq!(lock_down(&bed, &[]), Ended::No(No::OwnPort));
    is_as_before(&bed);
}

/// A program without any rights can call itself `sshd`. Only sshd says where sshd listens.
#[test]
fn a_program_that_calls_itself_sshd_is_shut_out() {
    let bed = Bed::new("root-false-sshd");
    bed.server.sshd_ports.borrow_mut().insert(2200);
    bed.listen(&[("sshd", "00000000", 22), ("sshd", "00000000", 4444)]);
    let shut_out = vec![listener("sshd", 4444)];
    assert_eq!(lock_down(&bed, &[]), Ended::Done(Done::LockedDown { open: ports(&[22, 2200]), shut_out }));
}

/// `sshd` can have other settings for another port, or for the accounts that no file of the server names.
#[test]
fn a_password_that_works_at_one_port_only_is_a_password() {
    let bed = Bed::new("root-one-port");
    bed.owned.bed.put(ADDITION, "");
    assert_eq!(around(&bed).sign_in, Seen::Known(SignIn::KeyOnly));
    bed.server.sshd_ports.borrow_mut().insert(2200);
    bed.server.sshd.set(Sshd::PasswordFor("lport=2200"));
    assert_eq!(around(&bed).sign_in, Seen::Known(SignIn::Password));
    bed.server.sshd.set(Sshd::PasswordFor("user=azlin-somebody,"));
    assert_eq!(around(&bed).sign_in, Seen::Known(SignIn::Password));
}

#[test]
fn what_is_not_ready_is_refused_before_anything_changes() {
    let refused = |name: &str, change: &dyn Fn(&Bed), why: No| {
        let bed = Bed::new(name);
        change(&bed);
        assert_eq!(lock_down(&bed, &[]), Ended::No(why), "{name}");
        is_as_before(&bed);
        assert_eq!((bed.called("systemctl"), bed.called("nft -f")), (0, 0), "{name}");
    };
    refused("root-listeners", &|bed| bed.listeners_unreadable(), No::ListenersNotKnown);
    refused("root-broken", &|bed| bed.fail("sshd -t"), No::Sshd(SshdNo::Broken));
    refused("root-no-sshd", &|bed| bed.lacks("sshd"), No::Sshd(SshdNo::NotThere));
    let no_nft = No::Firewall(FirewallNo::NoNft);
    let other_system = |bed: &Bed| {
        bed.lacks("nft");
        bed.server.updating.set(Updating::NoDebian);
    };
    refused("root-no-nft", &other_system, no_nft);
    let no_package = |bed: &Bed| {
        bed.lacks("nft");
        bed.fail("systemd-run");
    };
    refused("root-no-package", &no_package, no_nft);
    refused("root-keys", &|bed| bed.server.sshd.set(Sshd::KeyAndPassword), No::Sshd(SshdNo::NoKeys));
    refused("root-include", &|bed| bed.owned.bed.put("/etc/ssh/sshd_config", "PasswordAuthentication yes\n"), No::Sshd(SshdNo::NoAdditions));
    refused("root-shadow", &|bed| bed.owned.bed.put("/etc/shadow", "a,host=b:$6$x:1\n"), No::Sshd(SshdNo::Accounts));
}

/// The image of Debian 13 for rented servers has no `nft`.
#[test]
fn a_server_without_the_program_for_a_firewall_gets_it_first() {
    let bed = Bed::new("root-gets-nft");
    bed.lacks("nft");
    let Ended::Done(Done::LockedDown { open, .. }) = lock_down(&bed, &[]) else { panic!() };
    assert_eq!(open, ports(&[22]));
    assert_eq!(bed.called("systemd-run"), 2, "the list of packages, and the package");
    keep(&bed, bed.owned.now());
    assert_eq!(around(&bed).firewall, Firewall::On { open });

    // nothing is installed on a server whose sign-in cannot be changed
    let bed = Bed::new("root-gets-none");
    bed.lacks("nft");
    bed.fail("sshd -t");
    assert_eq!(lock_down(&bed, &[]), Ended::No(No::Sshd(SshdNo::Broken)));
    assert_eq!(bed.called("systemd-run"), 0);
}

#[test]
fn a_lock_down_that_does_not_hold_is_back_before_the_answer() {
    let stops = |name: &str, change: &dyn Fn(&Bed), why: No| {
        let bed = Bed::new(name);
        change(&bed);
        assert_eq!(lock_down(&bed, &[]), Ended::Stopped { why, left: Left::AsBefore }, "{name}");
        is_as_before(&bed);
    };
    stops("root-still", &|bed| bed.server.sshd.set(Sshd::StillPassword), No::Sshd(SshdNo::StillPassword));
    stops("root-refuses", &|bed| bed.server.sshd.set(Sshd::RefusesAddition), No::Sshd(SshdNo::Refused));
    stops("root-nft", &|bed| bed.fail("nft -c"), No::Firewall(FirewallNo::Refused));
    stops("root-list", &|bed| bed.fail("nft list"), No::Firewall(FirewallNo::Refused));
    stops("root-start", &|bed| bed.fail("systemctl enable"), No::Firewall(FirewallNo::NotAtStart));
}

#[test]
fn a_server_that_cannot_go_back_says_so() {
    let bed = Bed::new("root-stuck");
    bed.fail("systemctl reload");
    let of = Number::new(1);
    assert_eq!(lock_down(&bed, &[]), Ended::Stopped { why: No::Sshd(SshdNo::NotReloaded), left: Left::NotKnown });
    assert_eq!(bed.owned.look().undo, Undo::Fails { of });
    // it is tried again each minute
    bed.server.fails.borrow_mut().clear();
    assert_eq!(bed.owned.timer(), Ok(Undo::CameBack { of }));
    is_as_before(&bed);
}

#[test]
fn a_port_opens_with_its_service_and_closes_with_it() {
    let bed = Bed::new("root-ports");
    let open = |number| bed.owned.own(Order::OpenPort { port: tcp(number) });
    let close = |number| bed.owned.own(Order::ClosePort { port: tcp(number) });
    assert_eq!(open(443), Ended::No(No::NotLockedDown));
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[]) else { panic!() };
    keep(&bed, bed.owned.now());
    assert_eq!(open(443), Ended::No(No::NobodyListens));
    assert_eq!(open(6379), Ended::No(No::NobodyListens), "this one listens for the server itself only");
    bed.listen(&[("sshd", "00000000", 22), ("azproxy", "00000000", 443)]);
    assert_eq!(open(443), Ended::Done(Done::PortOpen { others: Seen::Known(BTreeSet::new()) }));
    assert_eq!(around(&bed).firewall, Firewall::On { open: ports(&[22, 443]) });
    assert_eq!(close(22), Ended::No(No::IsSsh));
    assert_eq!(close(443), Ended::Done(Done::PortClosed));
    assert_eq!(around(&bed).firewall, Firewall::On { open: ports(&[22]) });

    // the port is open, also when nobody can say what another firewall does
    for folder in ["/etc/ufw", "/etc/ufw/ufw.conf"] {
        bed.owned.bed.home.place().make_folder(Path::new(folder), 0o755).unwrap();
    }
    assert_eq!(open(443), Ended::Done(Done::PortOpen { others: Seen::NotKnown }));
    assert_eq!(around(&bed).firewall, Firewall::On { open: ports(&[22, 443]) });
    assert_eq!(close(443), Ended::Done(Done::PortClosed));

    // the kernel takes no more rules: the file says again what holds
    let before = bed.owned.bed.text(RULES);
    bed.fail("nft -c");
    assert_eq!(open(443), Ended::Stopped { why: No::Firewall(FirewallNo::Refused), left: Left::NotKnown });
    assert_eq!(bed.owned.bed.text(RULES), before);
}

/// The program is killed after it wrote the new rules and before the kernel got them.
#[test]
fn a_port_that_the_kernel_still_has_open_is_not_called_closed() {
    let bed = Bed::new("root-cut-off");
    bed.listen(&[("sshd", "00000000", 22), ("azproxy", "00000000", 443)]);
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[443]) else { panic!() };
    keep(&bed, bed.owned.now());
    let before = bed.server.kernel.borrow().clone();
    assert_eq!(bed.owned.own(Order::ClosePort { port: tcp(443) }), Ended::Done(Done::PortClosed));
    *bed.server.kernel.borrow_mut() = before;
    assert_eq!(around(&bed).firewall, Firewall::Differs { open: ports(&[22]) });
    // the same order once more brings both together
    assert_eq!(bed.owned.own(Order::ClosePort { port: tcp(443) }), Ended::Done(Done::PortClosed));
    assert_eq!(around(&bed).firewall, Firewall::On { open: ports(&[22]) });
}

/// The program was replaced by a version that writes the same rules in other words.
#[test]
fn a_firewall_from_an_older_version_still_takes_orders() {
    let bed = Bed::new("root-older-rules");
    bed.listen(&[("sshd", "00000000", 22), ("azproxy", "00000000", 443)]);
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[]) else { panic!() };
    keep(&bed, bed.owned.now());
    let text = firewall::of_another_version(&Rules { ssh: BTreeSet::from([22]), open: BTreeSet::new() });
    bed.owned.bed.put(RULES, &text);
    *bed.server.kernel.borrow_mut() = Some(text.clone());
    assert_eq!(around(&bed).firewall, Firewall::Differs { open: ports(&[22]) });
    // a lock down that nobody confirms brings the older file back, and the kernel takes it
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[443]) else { panic!() };
    let of = bed.owned.now();
    bed.owned.bed.later(LIMIT);
    assert_eq!(bed.owned.timer(), Ok(Undo::CameBack { of }));
    assert_eq!((bed.owned.bed.text(RULES), bed.server.kernel.borrow().clone()), (text.clone(), Some(text.clone())));
    // the `nft` of this server does not take what this version writes: the older file is there again, to the byte
    bed.fail("nft -c");
    let refused = bed.owned.own(Order::OpenPort { port: tcp(443) });
    assert_eq!(refused, Ended::Stopped { why: No::Firewall(FirewallNo::Refused), left: Left::NotKnown });
    assert_eq!(bed.owned.bed.text(RULES), text);
    bed.server.fails.borrow_mut().clear();
    // the next change writes it anew
    assert_eq!(bed.owned.own(Order::OpenPort { port: tcp(443) }), Ended::Done(Done::PortOpen { others: Seen::Known(BTreeSet::new()) }));
    assert_eq!(around(&bed).firewall, Firewall::On { open: ports(&[22, 443]) });
}

#[test]
fn rules_that_somebody_changed_or_cleared_are_seen() {
    let bed = Bed::new("root-hand");
    let Ended::Done(Done::LockedDown { .. }) = lock_down(&bed, &[]) else { panic!() };
    keep(&bed, bed.owned.now());
    *bed.server.kernel.borrow_mut() = None;
    assert_eq!(around(&bed).firewall, Firewall::Off { open: ports(&[22]) });
    let text = bed.owned.bed.text(RULES);
    bed.owned.bed.put(RULES, &text.replace("{ 22 } accept", "{ 22, 3306 } accept"));
    assert_eq!(around(&bed).firewall, Firewall::NotKnown);
    assert_eq!(bed.owned.own(Order::OpenPort { port: tcp(22) }), Ended::No(No::Firewall(FirewallNo::ChangedByHand)));
    assert_eq!(lock_down(&bed, &[]), Ended::No(No::Firewall(FirewallNo::ChangedByHand)));
}

#[test]
fn security_updates_are_on_only_when_the_system_says_so() {
    let on = |bed: &Bed| bed.owned.own(Order::SecurityUpdates);
    let bed = Bed::new("root-updates");
    assert_eq!(on(&bed), Ended::Done(Done::UpdatesOn));
    assert_eq!(around(&bed).updates, Seen::Known(Updates::On));
    assert_eq!(bed.called("systemd-run"), 2, "the list of packages, and the package");

    let bed = Bed::new("root-updates-other");
    bed.server.updating.set(Updating::NoDebian);
    assert_eq!(on(&bed), Ended::No(No::Updates(UpdatesNo::OtherSystem)));

    // the settings cannot be written, because a folder has their name. Whether something changed depends on the package
    for (name, before, answer) in [
        ("root-updates-folder", Updating::NotInstalled, Ended::Stopped { why: No::Updates(UpdatesNo::NotWritten), left: Left::Changed }),
        ("root-updates-folder-only", Updating::Installed, Ended::No(No::Updates(UpdatesNo::NotWritten))),
    ] {
        let bed = Bed::new(name);
        bed.server.updating.set(before);
        bed.owned.bed.home.place().make_folder(Path::new("/etc/apt/apt.conf.d/90azlin-updates"), 0o755).unwrap();
        assert_eq!(on(&bed), answer, "{name}");
    }

    let bed = Bed::new("root-updates-off");
    bed.fail("systemctl is-active --quiet apt-daily-upgrade.timer");
    assert_eq!(on(&bed), Ended::Stopped { why: No::Updates(UpdatesNo::NotOn), left: Left::Changed });
}
