use azul_storage::testing::TempDir;

use super::*;
use crate::{
    scripted::{output, Scripted},
    server_program::parse_release,
};

const NOW: u64 = 1_800_000_000;

fn release(proxy: &str) -> Release {
    parse_release(
        &format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.0\nserial 7\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux azproxy-server-x86_64-linux {proxy} 9\nfile runner-x86_64-linux azproxy-runner-x86_64-linux {} 9\n", "b".repeat(64)),
        NOW,
    )
    .unwrap()
}

fn said(text: &str) -> Seen {
    parse_look(&Output { stdout: text.to_string(), ..Output::default() })
}

#[test]
fn a_program_is_known_by_what_runs_and_not_by_its_version() {
    let text = |sha: &str| format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={sha}\nAZPROXY_VERSION=azproxy 0.3.0\n");
    let new = release(&"a".repeat(64));
    let same = said(&text(&"a".repeat(64)));
    assert_eq!((same.standing(Part::Proxy, &new), same.standing(Part::Runner, &new), same.outdated(&new)), (Standing::Current, Standing::Absent, false));
    let other = said(&text(&"c".repeat(64)));
    assert_eq!((other.standing(Part::Proxy, &new), other.outdated(&new)), (Standing::Outdated, true));
    assert_eq!(said(&text("nonsense")).standing(Part::Proxy, &new), Standing::Unknown);
}

#[test]
fn the_answer_of_a_server_is_read_with_its_lists_sites_and_kept_program() {
    let seen = said("ARCH=aarch64\nAZPROXY_ACTIVE=failed\nAZPROXY_SHA=x\nAZPROXY_VERSION=azproxy 0.2.0\nAZPROXY_KEPT=azproxy 0.1.0\nAZCI_VERSION=0.1.0+gabc\nSITE=wp.example.org\nSITE=../etc\nLIST=mesh 4\nLIST=bad/name 9\nLIST=wp x\n");
    assert_eq!(seen.triple, "aarch64-unknown-linux-musl");
    assert!(!seen.azproxy.as_ref().unwrap().active && seen.can_roll_back());
    assert_eq!(seen.azci.unwrap().version, "0.1.0+gabc");
    assert_eq!((seen.lists, seen.sites), (vec![("mesh".to_string(), 4)], vec!["wp.example.org".to_string()]));
}

#[test]
fn a_look_changes_nothing_on_the_server() {
    for instance in [Instance::default(), Instance::new(Some("shop")).unwrap().in_mode(Mode::User)] {
        let text = look_script(&instance).unwrap() + &find_script() + &adopt_script(&instance);
        for word in [" rm ", "mv ", "install -", "restart", "chown", "tee ", "useradd"] {
            assert!(!text.contains(word), "{word}: {text}");
        }
    }
    assert!(!look_script(&Instance::default().in_mode(Mode::User)).unwrap().contains("AZRUN"), "a service of the user has no runner");
}

#[test]
fn the_proxies_of_a_server_are_found_with_their_instance_and_mode() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let ssh = Scripted::new(7).answering(vec![output(0, "PROXY=system -\nPROXY=user shop\nPROXY=user BAD NAME\nAZCI=0.1.0+gabc\n", "")]);
    let address = Address { login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), host_key: ssh.key.fingerprint.clone() };
    let found = find(&ssh, &home, &address).unwrap();
    assert_eq!(found.proxies, [Instance::default(), Instance::new(Some("shop")).unwrap().in_mode(Mode::User)]);
    assert_eq!(found.azci.as_deref(), Some("0.1.0+gabc"));
}

#[test]
fn a_proxy_that_is_there_gets_its_record_name_and_networks_from_the_server() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let public = azlin_sdt::keys::BridgeKey::generate(azlin_sdt::Suite::DEFAULT, &mut azul_crypto::rng::OsRng).unwrap().public().to_vec();
    let id = crate::records::fingerprint(&public);
    let answer = format!(
        "VERSION=azproxy 0.2.0\nbind=127.0.0.1\nport=8080\nhttps-bind=0.0.0.0\nredirect-port=80\nBRIDGE_PUBLIC={}\n\nLISTED=azproxy-proxy-list 1\nLISTED=network mesh\nLISTED=serial 4\nLISTED=issued {NOW}\nLISTED=proxy vps1 id {id} addr 203.0.113.10\nLISTED=proxy vps2 id {} addr 203.0.113.11\n",
        azlin_sdt::text::hex(&public),
        "0".repeat(32)
    );
    let ssh = Scripted::new(7).answering(vec![output(0, &answer, "")]);
    let address = Address { login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), host_key: ssh.key.fingerprint.clone() };
    let adopted = adopt(&ssh, &home, &address, &Instance::default(), Some("web")).unwrap();
    assert_eq!((adopted.record.name.as_str(), adopted.record.port, adopted.owner), ("vps1", 8080, Owner::Nobody));
    assert_eq!(home.record("vps1").unwrap().bridge_public, public);
    assert_eq!(adopted.networks.len(), 1);
    assert_eq!(adopted.networks[0].members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["vps1", "vps2"]);
    // another host key is refused before anything is read
    let wrong = Address { host_key: "SHA256:other".to_string(), login: "root@example.com".to_string(), ..address };
    assert_eq!(adopt(&Scripted::on("example.com", 22, 9), &home, &wrong, &Instance::default(), None).unwrap_err().code, "host-key-mismatch");
}
