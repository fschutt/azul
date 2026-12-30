use super::*;
use crate::mesh::net::scratch;
#[cfg(unix)]
use std::path::PathBuf;

fn plain(report: &Report) {
    for line in &report.lines {
        assert!(line.is_ascii(), "{line}");
        for banned in ["untested", "not run", "experimental"] {
            assert!(!line.contains(banned), "{line}");
        }
    }
}

fn rule(port: u16, subnets: &[&str]) -> Rule {
    Rule { port, subnets: subnets.iter().map(ToString::to_string).collect() }
}

// ---------------------------------------------------------------------------------------------------------------
// what the system says

#[test]
fn private_networks_are_read_from_ip() {
    let ip = "1: lo    inet 127.0.0.1/8 scope host lo\n\
              2: eth0    inet 192.168.1.5/24 brd 192.168.1.255 scope global eth0\n\
              3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n\
              4: wlan0    inet 10.1.2.3/4 scope global wlan0\n\
              5: ppp0    inet 8.8.4.4/24 scope global ppp0\n\
              6: eth1    inet 172.20.4.9/20 scope global eth1\n\
              7: eth2    inet 192.168.1.77/24 scope global eth2\n";
    assert_eq!(subnets_of_ip(ip), ["192.168.1.0/24", "10.0.0.0/8", "172.20.0.0/20"], "loopback, containers and public addresses are left out, a network wider than its private range is cut to it, one network once");
    let many: String = (0..9).map(|n| format!("{n}: eth{n}    inet 192.168.{n}.5/24 scope global eth{n}\n")).collect();
    assert_eq!(subnets_of_ip(&many).len(), MOST_SUBNETS);
    assert!(subnets_of_ip("").is_empty() && subnets_of_ip("garbage\n2: eth0 inet x/y\n").is_empty());
}

#[test]
fn private_networks_are_read_from_ifconfig() {
    let text = "lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384\n\
                \tinet 127.0.0.1 netmask 0xff000000\n\
                en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\
                \tinet6 fe80::1%en0 prefixlen 64 scopeid 0x6\n\
                \tinet 192.168.1.187 netmask 0xffffff00 broadcast 192.168.1.255\n\
                bridge100: flags=8863<UP> mtu 1500\n\
                \tinet 192.168.2.1 netmask 0xffffff00 broadcast 192.168.2.255\n\
                utun3: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1380\n\
                \tinet 10.9.0.2 --> 10.9.0.1 netmask 0xffffffff\n\
                en1: flags=8863<UP> mtu 1500\n\
                \tinet 10.0.0.7 netmask 255.255.0.0\n";
    assert_eq!(subnets_of_ifconfig(text), ["192.168.1.0/24", "10.0.0.0/16"]);
}

#[test]
fn ufw_rules_are_read_with_their_tag() {
    let text = "Status: active\n\nTo                         Action      From\n--                         ------      ----\n\
                7477/udp                   ALLOW       192.168.1.0/24             # azci-listener\n\
                22/tcp                     ALLOW       Anywhere\n\
                7477/udp (v6)              ALLOW       fe80::/10                  # azci-listener\n\
                7480/udp                   ALLOW IN    10.0.0.0/8\n";
    assert_eq!(
        ufw_rules(text),
        [UfwRule { port: 7477, source: "192.168.1.0/24".to_string(), tagged: true }, UfwRule { port: 7480, source: "10.0.0.0/8".to_string(), tagged: false }]
    );
    assert!(ufw_rules("").is_empty());
}

#[test]
fn the_other_firewalls_are_read_too() {
    assert_eq!((ufw_on("ENABLED=yes\nLOGLEVEL=low\n"), ufw_on("ENABLED=no\n"), ufw_on("x=1\n")), (Some(true), Some(false), None));
    assert_eq!((mac_state("Firewall is enabled. (State = 1)"), mac_state("Firewall is disabled. (State = 0)"), mac_state("x")), (Some(1), Some(0), None));
    let exe = Path::new("/Applications/azci");
    let apps = "ALF: total number of apps = 2 \n\n1 :  /Applications/Safari.app \n\t ( Allow incoming connections ) \n2 :  /Applications/azci \n\t ( Block incoming connections ) \n";
    assert_eq!(mac_app_state(apps, exe), Some(false));
    assert_eq!(mac_app_state(&apps.replace("Block", "Allow"), exe), Some(true));
    assert_eq!(mac_app_state(apps, Path::new("/other")), None);
    let rich = "rule family=\"ipv4\" source address=\"192.168.1.0/24\" service name=\"azci-listener\" accept\nrule service name=\"ssh\" accept\n";
    assert!(rich_has(rich, "192.168.1.0/24") && !rich_has(rich, "10.0.0.0/8"));
    let line = "True|Inbound|Allow|UDP|7477|LocalSubnet|C:\\Tools\\Azci.exe";
    assert!(defender_has(line, 7477, Path::new("c:\\tools\\azci.exe")));
    for wrong in ["False|Inbound|Allow|UDP|7477|LocalSubnet|C:\\Tools\\Azci.exe", "True|Inbound|Allow|TCP|7477|LocalSubnet|C:\\Tools\\Azci.exe", "True|Inbound|Allow|UDP|7478|LocalSubnet|C:\\Tools\\Azci.exe", "True|Inbound|Allow|UDP|7477|Any|C:\\Tools\\Azci.exe", "True|Inbound|Allow|UDP|7477|LocalSubnet|C:\\Other.exe", ""] {
        assert!(!defender_has(wrong, 7477, Path::new("c:\\tools\\azci.exe")), "{wrong}");
    }
}

#[test]
fn the_record_says_what_was_applied() {
    let keep1 = scratch("fw-record");
    let home = Home::at(keep1.to_path_buf());
    assert_eq!(Record::read(&home), None);
    let record = Record { backend: Backend::Ufw, level: Level::Blocked, applied: Some(rule(7477, &["192.168.1.0/24", "10.0.0.0/8"])), wanted: Some(rule(7480, &["192.168.1.0/24"])) };
    record.write(&home);
    assert_eq!(Record::read(&home), Some(record.clone()));
    let off = Record { backend: Backend::Defender, level: Level::Open, applied: Some(rule(7477, &[])), wanted: None };
    off.write(&home);
    assert_eq!(Record::read(&home), Some(off));
    std::fs::write(home.firewall_file(), "backend=unknown-firewall\n").unwrap();
    assert_eq!(Record::read(&home), None);
    std::fs::write(home.firewall_file(), "x".repeat(MOST_RECORD_BYTES + 1)).unwrap();
    assert_eq!(Record::read(&home), None, "a file over the cap is not read");
    forget(&home);
    assert!(!home.firewall_file().exists());
}

#[test]
fn the_flag_names_ask_yes_or_no() {
    let mut args: Vec<String> = ["--json", "--firewall", "no", "x"].iter().map(ToString::to_string).collect();
    assert_eq!(take_mode(&mut args), Ok(Mode::No));
    assert_eq!(args, ["--json", "x"]);
    assert_eq!(take_mode(&mut args), Ok(Mode::Ask));
    for (text, mode) in [("ask", Mode::Ask), ("yes", Mode::Yes), ("no", Mode::No)] {
        assert_eq!(Mode::parse(text), Ok(mode));
    }
    assert!(Mode::parse("maybe").unwrap_err().contains("ask, yes or no"));
    let mut open_ended = vec!["--firewall".to_string()];
    assert!(take_mode(&mut open_ended).unwrap_err().contains("needs a value"));
}

#[test]
fn the_line_is_what_a_person_types() {
    let keep2 = scratch("fw-line");
    let home = Home::at(keep2.to_path_buf());
    let exe = Path::new("/opt/my tools/azci");
    let mac = Path::new("/usr/libexec/ApplicationFirewall/socketfilterfw");
    let sys = |os, root| Sys { os, path: None, vars: Vec::new(), root, terminal: false, exe, ufw_conf: Path::new("/none"), socketfilterfw: mac, home: &home };
    let r = rule(7477, &["192.168.1.0/24"]);

    let linux = sys(Os::Linux, false);
    assert_eq!(line_of(&linux, &plan(&linux, Backend::Ufw, None, Some(&r))), "sudo ufw allow from 192.168.1.0/24 to any port 7477 proto udp comment azci-listener");
    assert_eq!(line_of(&sys(Os::Linux, true), &plan(&linux, Backend::Ufw, None, Some(&r))), "ufw allow from 192.168.1.0/24 to any port 7477 proto udp comment azci-listener");
    assert_eq!(
        line_of(&linux, &plan(&linux, Backend::Firewalld, None, Some(&r))),
        "sudo firewall-cmd --permanent --delete-service=azci-listener; sudo firewall-cmd --permanent --new-service=azci-listener && sudo firewall-cmd --permanent --service=azci-listener --add-port=7477/udp && sudo firewall-cmd --permanent '--add-rich-rule=rule family=\"ipv4\" source address=\"192.168.1.0/24\" service name=\"azci-listener\" accept' && sudo firewall-cmd --reload"
    );
    let moved = plan(&linux, Backend::Ufw, Some(&rule(7477, &["192.168.1.0/24", "10.0.0.0/8"])), Some(&rule(7477, &["192.168.1.0/24"])));
    assert_eq!(
        line_of(&linux, &moved),
        "sudo ufw delete allow from 10.0.0.0/8 to any port 7477 proto udp; sudo ufw allow from 192.168.1.0/24 to any port 7477 proto udp comment azci-listener",
        "a network that stays keeps its rule; one that goes is deleted"
    );
    assert_eq!(moved[0].only_tagged, Some((7477, "10.0.0.0/8".to_string())));
    assert_eq!(
        line_of(&sys(Os::Mac, false), &plan(&sys(Os::Mac, false), Backend::AppFirewall, None, Some(&r))),
        "sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add '/opt/my tools/azci' && sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp '/opt/my tools/azci'"
    );
    let win = sys(Os::Windows, false);
    assert_eq!(
        line_of(&win, &plan(&win, Backend::Defender, None, Some(&r))),
        "netsh advfirewall firewall delete rule name=azci-listener; netsh advfirewall firewall add rule name=azci-listener dir=in action=allow protocol=UDP localport=7477 remoteip=LocalSubnet program=\"/opt/my tools/azci\""
    );
    assert_eq!(line_of(&win, &plan(&win, Backend::Defender, Some(&r), None)), "netsh advfirewall firewall delete rule name=azci-listener");
}

/// The folder of azci is a value: PowerShell reads a curly quote as the end of a text in quotes, and Windows allows one in the name of a folder.
#[test]
fn a_windows_prompt_gets_the_command_as_values() {
    let folder = "C:\\it\u{2019}; echo HOSTILE; $(echo HOSTILE)";
    let words: Vec<String> = ["netsh", "advfirewall", "firewall", "add", "rule", "name=azci-listener", &format!("program=\"{folder}\\azci.exe\"")].iter().map(ToString::to_string).collect();
    let keep = scratch("fw-prompt");
    let home = Home::at(keep.to_path_buf());
    let none = Path::new("/none");
    let sys = Sys { os: Os::Windows, path: None, vars: Vec::new(), root: false, terminal: false, exe: none, ufw_conf: none, socketfilterfw: none, home: &home };
    let asked = sys.privileged(&words);
    assert_eq!(asked, BEHIND_THE_PROMPT, "the text for PowerShell is always the same");
    let [program, rest] = for_the_prompt(&words);
    assert_eq!(program, ("AZCI_PROGRAM", "netsh".to_string()));
    assert_eq!(rest, ("AZCI_WORDS", format!("advfirewall firewall add rule name=azci-listener program=\"{folder}\\azci.exe\"")));
    assert!(asked[3].contains("$env:AZCI_PROGRAM") && asked[3].contains("$env:AZCI_WORDS") && asked[3].ends_with("exit $p.ExitCode"));
}

#[test]
fn the_rule_is_read_by_the_name_that_it_was_made_with() {
    assert!(READ_THE_RULE.contains(&format!("-DisplayName '{TAG}' ")));
}

// ---------------------------------------------------------------------------------------------------------------
// the machine, with stand-in tools on a PATH of their own (a script for each program; they write what they were asked into a log and
// keep their state in files, so a change is read back as it would be)

#[cfg(unix)]
mod bed {
    use super::*;

    const SUDO: &str = r##"#!/bin/sh
echo "sudo $*" >> "$FAKE_LOG"
if [ -e "$FAKE_DIR/sudo-refuse" ]; then echo "Sorry, try again." >&2; exit 1; fi
if [ "$1" = "-n" ]; then
  if [ -e "$FAKE_DIR/sudo-needs-password" ]; then echo "sudo: a password is required" >&2; exit 1; fi
  shift
fi
FAKE_AS_ROOT=1
export FAKE_AS_ROOT
exec "$@"
"##;

    const UFW: &str = r##"#!/bin/sh
echo "ufw $*" >> "$FAKE_LOG"
R="$FAKE_DIR/ufw.rules"
case "$1" in
status)
  if [ -z "$FAKE_AS_ROOT" ]; then echo "ERROR: You need to be root to run this script" >&2; exit 1; fi
  if [ "$LC_ALL" != C ]; then echo "Status: Aktiv"; exit 0; fi
  echo "Status: active"
  echo
  echo "To                         Action      From"
  echo "--                         ------      ----"
  if [ -e "$R" ]; then
    while read p s t; do
      if [ -n "$t" ]; then echo "$p/udp                      ALLOW       $s          # $t"; else echo "$p/udp                      ALLOW       $s"; fi
    done < "$R"
  fi
  ;;
allow)
  S=$3; P=$7; T=${11}
  found=""
  if [ -e "$R" ]; then
    while read p s t; do if [ "$p" = "$P" ] && [ "$s" = "$S" ]; then found=1; fi; done < "$R"
  fi
  if [ -z "$found" ]; then echo "$P $S $T" >> "$R"; fi
  ;;
delete)
  S=$4; P=$8; new=""
  if [ -e "$R" ]; then
    while read p s t; do
      if [ "$p" = "$P" ] && [ "$s" = "$S" ]; then :; else new="$new$p $s $t
"; fi
    done < "$R"
  fi
  printf "%s" "$new" > "$R"
  ;;
esac
"##;

    const FIREWALL_CMD: &str = r##"#!/bin/sh
echo "firewall-cmd $*" >> "$FAKE_LOG"
D="$FAKE_DIR"
case "$1" in
--state)
  if [ -e "$D/fwd-off" ]; then echo "not running" >&2; exit 252; fi
  echo running
  exit 0;;
--list-rich-rules)
  if [ -e "$D/fwd.rich" ]; then while IFS= read -r l; do printf '%s\n' "$l"; done < "$D/fwd.rich"; fi
  exit 0;;
--info-service=azci-listener)
  if [ -s "$D/fwd.svc" ]; then
    echo "azci-listener"
    while read l; do if [ "$l" != "exists" ]; then echo "  ports: $l"; fi; done < "$D/fwd.svc"
    exit 0
  fi
  echo "INVALID_SERVICE" >&2
  exit 101;;
--reload)
  if [ -z "$FAKE_AS_ROOT" ]; then echo "Authorization failed." >&2; exit 1; fi
  exit 0;;
--permanent)
  if [ -z "$FAKE_AS_ROOT" ]; then echo "Authorization failed." >&2; exit 1; fi
  case "$2" in
  --new-service=azci-listener)
    if [ -s "$D/fwd.svc" ]; then echo "NAME_CONFLICT" >&2; exit 1; fi
    echo exists > "$D/fwd.svc";;
  --service=azci-listener)
    p=${3#--add-port=}
    echo "$p" >> "$D/fwd.svc";;
  --delete-service=azci-listener)
    if [ ! -s "$D/fwd.svc" ]; then echo "INVALID_SERVICE" >&2; exit 101; fi
    : > "$D/fwd.svc";;
  --add-rich-rule=*)
    echo "${2#--add-rich-rule=}" >> "$D/fwd.rich";;
  --remove-rich-rule=*)
    r=${2#--remove-rich-rule=}
    new=""
    if [ -e "$D/fwd.rich" ]; then
      while IFS= read -r l; do if [ "$l" != "$r" ]; then new="$new$l
"; fi; done < "$D/fwd.rich"
    fi
    printf "%s" "$new" > "$D/fwd.rich";;
  esac;;
esac
"##;

    const MAC: &str = r##"#!/bin/sh
echo "socketfilterfw $*" >> "$FAKE_LOG"
D="$FAKE_DIR"
A="$D/mac.apps"
case "$1" in
--getglobalstate)
  read s < "$D/mac.state"
  if [ "$s" = "0" ]; then echo "Firewall is disabled. (State = 0)"; else echo "Firewall is enabled. (State = $s)"; fi;;
--getblockall)
  if [ -e "$D/mac-blockall" ]; then echo "Firewall is set to block all non-essential incoming connections"; else echo "Block all DISABLED!"; fi;;
--listapps)
  n=0
  if [ -e "$A" ]; then while read p k; do n=$((n+1)); done < "$A"; fi
  echo "ALF: total number of apps = $n"
  echo
  i=0
  if [ -e "$A" ]; then
    while read p k; do
      i=$((i+1))
      echo "$i :  $p "
      if [ "$k" = "allow" ]; then echo "	 ( Allow incoming connections ) "; else echo "	 ( Block incoming connections ) "; fi
    done < "$A"
  fi;;
--add|--unblockapp|--remove)
  if [ -z "$FAKE_AS_ROOT" ]; then echo "You need to be root" >&2; exit 1; fi
  P="$2"
  new=""
  found=""
  if [ -e "$A" ]; then
    while read p k; do
      if [ "$p" = "$P" ]; then
        found=1
        case "$1" in
        --add) new="$new$p $k
";;
        --unblockapp) new="$new$p allow
";;
        --remove) :;;
        esac
      else
        new="$new$p $k
"
      fi
    done < "$A"
  fi
  if [ -z "$found" ] && [ "$1" = "--add" ]; then new="$new$P block
"; fi
  printf "%s" "$new" > "$A";;
esac
"##;

    const NETSH: &str = r##"#!/bin/sh
echo "netsh $*" >> "$FAKE_LOG"
W="$FAKE_DIR/win.rule"
if [ -z "$FAKE_AS_ROOT" ]; then echo "The requested operation requires elevation (Run as administrator)." >&2; exit 1; fi
case "$3" in
add)
  port=${9#localport=}
  prog=${11#program=}
  prog=${prog#\"}
  prog=${prog%\"}
  echo "True|Inbound|Allow|UDP|$port|LocalSubnet|$prog" > "$W";;
delete)
  if [ -s "$W" ]; then : > "$W"; else echo "No rules match the specified criteria." >&2; exit 1; fi;;
esac
"##;

    const POWERSHELL: &str = r##"#!/bin/sh
echo "powershell $*" >> "$FAKE_LOG"
D="$FAKE_DIR"
S="$3"
case "$S" in
*Get-NetFirewallProfile*)
  if [ -e "$D/win.profiles" ]; then while read l; do echo "$l"; done < "$D/win.profiles"; fi;;
*Get-NetFirewallRule*)
  if [ -e "$D/win.rule" ]; then while read l; do echo "$l"; done < "$D/win.rule"; fi;;
*Start-Process*)
  echo "asked for: $AZCI_PROGRAM $AZCI_WORDS" >> "$FAKE_LOG"
  FAKE_AS_ROOT=1
  export FAKE_AS_ROOT
  exec "$AZCI_PROGRAM" $AZCI_WORDS;;
esac
"##;

    const IP: &str = r##"#!/bin/sh
if [ -e "$FAKE_DIR/ip.out" ]; then while IFS= read -r l; do printf '%s\n' "$l"; done < "$FAKE_DIR/ip.out"; fi
"##;

    const IFCONFIG: &str = r##"#!/bin/sh
if [ -e "$FAKE_DIR/ifconfig.out" ]; then while IFS= read -r l; do printf '%s\n' "$l"; done < "$FAKE_DIR/ifconfig.out"; fi
"##;

    fn script(path: &Path, text: &str) {
        crate::scratch::write_exe(&path, &text).unwrap();
    }

    pub struct Bed {
        pub dir: crate::scratch::Scratch,
        pub home: Home,
        pub exe: PathBuf,
        pub conf: PathBuf,
        pub mac: PathBuf,
    }

    const LAN: &str = "1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 192.168.1.5/24 brd 192.168.1.255 scope global eth0\n";

    impl Bed {
        /// A machine with every stand-in tool, ufw on, and one address on a private network.
        pub fn new(name: &str) -> Bed {
            let dir = scratch(name);
            let tools = dir.join("tools");
            std::fs::create_dir_all(&tools).unwrap();
            std::fs::create_dir_all(dir.join("state")).unwrap();
            for (tool, text) in [("sudo", SUDO), ("ufw", UFW), ("firewall-cmd", FIREWALL_CMD), ("netsh", NETSH), ("powershell", POWERSHELL), ("ip", IP), ("ifconfig", IFCONFIG)] {
                script(&tools.join(tool), text);
            }
            let mac = dir.join("socketfilterfw");
            script(&mac, MAC);
            let bed = Bed { home: Home::at(dir.join("mesh")), exe: PathBuf::from("/opt/azci/bin/azci"), conf: dir.join("ufw.conf"), mac, dir };
            std::fs::write(&bed.conf, "ENABLED=yes\n").unwrap();
            bed.set("ip.out", LAN);
            bed
        }

        /// The tools of this machine as the system `os` has them, and the rights and the terminal of the person.
        pub fn sys(&self, os: Os, root: bool, terminal: bool) -> Sys<'_> {
            let mut vars = vec![("FAKE_LOG".to_string(), self.dir.join("log").display().to_string()), ("FAKE_DIR".to_string(), self.dir.join("state").display().to_string())];
            if root {
                vars.push(("FAKE_AS_ROOT".to_string(), "1".to_string()));
            }
            Sys { os, path: Some(self.dir.join("tools").into_os_string()), vars, root, terminal, exe: &self.exe, ufw_conf: &self.conf, socketfilterfw: &self.mac, home: &self.home }
        }

        pub fn set(&self, name: &str, text: &str) {
            std::fs::write(self.dir.join("state").join(name), text).unwrap();
        }

        pub fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.dir.join("state").join(name)).unwrap_or_default()
        }

        /// The commands that change a firewall or ask for rights, as the tools logged them.
        pub fn changes(&self) -> Vec<String> {
            let text = std::fs::read_to_string(self.dir.join("log")).unwrap_or_default();
            let changing = ["sudo", "ufw allow", "ufw delete", "firewall-cmd --permanent", "firewall-cmd --reload", "socketfilterfw --add", "socketfilterfw --remove", "socketfilterfw --unblockapp", "netsh ", "asked for: "];
            text.lines().filter(|l| changing.iter().any(|c| l.starts_with(c))).map(str::to_string).collect()
        }
    }
}

#[cfg(unix)]
use bed::Bed;

#[cfg(unix)]
const UFW_ALLOW: &str = "ufw allow from 192.168.1.0/24 to any port 7477 proto udp comment azci-listener";

#[cfg(unix)]
fn never(_: &str) -> bool {
    panic!("a person was asked");
}

#[cfg(unix)]
#[test]
fn ufw_is_asked_once_runs_with_sudo_and_reads_the_rule_back() {
    let bed = Bed::new("fw-ufw-open");
    let sys = bed.sys(Os::Linux, false, true);
    let mut asked: Vec<String> = Vec::new();
    let mut yes = |q: &str| {
        asked.push(q.to_string());
        true
    };
    let done = open(&sys, 7477, Mode::Ask, &mut yes);
    plain(&done);
    assert_eq!((done.level, done.backend), (Level::Open, Some(Backend::Ufw)));
    assert_eq!(done.lines, ["firewall: open for 192.168.1.0/24 on 7477/udp (ufw rule azci-listener)"]);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0],
        format!("ufw is on and does not let the machines of your network reach UDP port 7477, where the listener serves.\nazci can open it with this command:\n  sudo {UFW_ALLOW}\nsudo asks for your password. Do it? [Y/n] ")
    );
    assert_eq!(bed.changes(), [format!("sudo {UFW_ALLOW}"), UFW_ALLOW.to_string(), "sudo ufw status".to_string()]);
    assert_eq!(bed.read("ufw.rules"), "7477 192.168.1.0/24 azci-listener\n");
    assert_eq!(Record::read(&bed.home), Some(Record { backend: Backend::Ufw, level: Level::Open, applied: Some(rule(7477, &["192.168.1.0/24"])), wanted: None }));

    // a second call finds the record and the same rule: no question, no command
    let again = open(&sys, 7477, Mode::Ask, &mut never);
    assert_eq!(again.level, Level::Open);
    assert_eq!(again.lines, ["firewall: open for 192.168.1.0/24 on 7477/udp (ufw rule azci-listener); as azci set it, the firewall cannot be read without rights"]);
    assert_eq!(bed.changes().len(), 3);
    assert_eq!(check(&sys, 7477).lines, again.lines);

    // a port that is not the one azci opened is blocked, and the line says how it moves
    let other = check(&sys, 7480);
    assert_eq!(other.level, Level::Blocked);
    assert_eq!(
        other.lines,
        ["firewall: blocked, run: sudo ufw delete allow from 192.168.1.0/24 to any port 7477 proto udp; sudo ufw allow from 192.168.1.0/24 to any port 7480 proto udp comment azci-listener"]
    );
    assert_eq!(bed.changes().len(), 3, "a check changes no firewall");
}

#[cfg(unix)]
#[test]
fn a_firewall_that_is_off_gets_no_rule() {
    let bed = Bed::new("fw-off");
    bed.set("fwd-off", "1");
    std::fs::write(&bed.conf, "ENABLED=no\n").unwrap();
    let sys = bed.sys(Os::Linux, false, true);
    let done = open(&sys, 7477, Mode::Yes, &mut never);
    plain(&done);
    assert_eq!((done.level, done.backend, done.rule.clone()), (Level::Off, None, None));
    assert_eq!(done.lines, ["firewall: ufw and firewalld are off here, so azci opens no rule; with another firewall, allow UDP port 7477 from your network"]);
    assert!(bed.changes().is_empty());
    assert_eq!(Record::read(&bed.home), None);
    assert_eq!(check(&sys, 7477), done);
    // no ufw.conf to read: ufw says its state when it is asked
    let no_conf = bed.dir.join("missing.conf");
    let mut other = bed.sys(Os::Linux, false, true);
    other.ufw_conf = &no_conf;
    let not_known = open(&other, 7477, Mode::Yes, &mut never);
    assert_eq!((not_known.level, not_known.backend), (Level::NotKnown, None), "ufw does not say it to a person who is not root");
    assert!(not_known.lines[0].contains("need to be root") && not_known.lines[0].contains("allow UDP port 7477"), "{:?}", not_known.lines);
    assert_eq!(check(&other, 7477), not_known);
}

#[cfg(unix)]
#[test]
fn with_no_terminal_or_with_no_the_command_is_printed_and_no_command_runs() {
    let bed = Bed::new("fw-print");
    let sys = bed.sys(Os::Linux, false, false);
    let done = open(&sys, 7477, Mode::Ask, &mut never);
    plain(&done);
    assert_eq!(done.level, Level::Blocked);
    assert_eq!(done.lines, [format!("firewall: blocked, run: sudo {UFW_ALLOW}")]);
    assert!(bed.changes().is_empty());
    assert_eq!(Record::read(&bed.home).map(|r| (r.level, r.applied, r.wanted)), Some((Level::Blocked, None, Some(rule(7477, &["192.168.1.0/24"])))));
    assert_eq!(check(&sys, 7477).lines, done.lines, "status says it until it is fixed");

    let terminal = bed.sys(Os::Linux, false, true);
    let said_no = open(&terminal, 7477, Mode::No, &mut never);
    assert_eq!(said_no.lines, done.lines);
    assert!(bed.changes().is_empty());
}

#[cfg(unix)]
#[test]
fn a_person_who_says_no_leaves_the_firewall_alone() {
    let bed = Bed::new("fw-refused");
    let sys = bed.sys(Os::Linux, false, true);
    let mut asked = 0;
    let mut no = |_: &str| {
        asked += 1;
        false
    };
    let done = open(&sys, 7477, Mode::Ask, &mut no);
    assert_eq!(done.level, Level::Blocked);
    assert_eq!(done.lines, [format!("firewall: blocked, run: sudo {UFW_ALLOW}")]);
    assert_eq!(asked, 1);
    assert!(bed.changes().is_empty() && bed.read("ufw.rules").is_empty());
}

#[cfg(unix)]
#[test]
fn yes_runs_without_a_question_and_a_password_that_is_not_there_is_named() {
    let bed = Bed::new("fw-yes");
    let script = bed.sys(Os::Linux, false, false);
    let done = open(&script, 7477, Mode::Yes, &mut never);
    plain(&done);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert_eq!(bed.changes()[0], format!("sudo -n {UFW_ALLOW}"), "no terminal: sudo is asked not to wait for a password");

    let locked = Bed::new("fw-yes-locked");
    locked.set("sudo-needs-password", "1");
    let done = open(&locked.sys(Os::Linux, false, false), 7477, Mode::Yes, &mut never);
    plain(&done);
    assert_eq!(done.level, Level::Blocked);
    assert_eq!(done.lines[0], format!("firewall: blocked, run: sudo {UFW_ALLOW}"));
    assert!(done.lines[1].starts_with("firewall: the change failed:") && done.lines[1].contains("sudo: a password is required"), "{:?}", done.lines);
    assert!(locked.read("ufw.rules").is_empty());
}

#[cfg(unix)]
#[test]
fn a_refused_password_blocks_and_says_so() {
    let bed = Bed::new("fw-password");
    bed.set("sudo-refuse", "1");
    let done = open(&bed.sys(Os::Linux, false, true), 7477, Mode::Yes, &mut never);
    assert_eq!(done.level, Level::Blocked);
    assert!(done.lines[1].contains("Sorry, try again."), "{:?}", done.lines);
    assert_eq!(Record::read(&bed.home).map(|r| r.level), Some(Level::Blocked));
}

#[cfg(unix)]
#[test]
fn a_person_who_is_root_needs_no_sudo() {
    let bed = Bed::new("fw-root");
    let sys = bed.sys(Os::Linux, true, true);
    let mut asked: Vec<String> = Vec::new();
    let mut yes = |q: &str| {
        asked.push(q.to_string());
        true
    };
    let done = open(&sys, 7477, Mode::Ask, &mut yes);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert_eq!(done.lines, ["firewall: open for 192.168.1.0/24 on 7477/udp (ufw rule azci-listener)"], "root reads ufw itself, so there is no note about reading");
    assert!(asked[0].contains(&format!("  {UFW_ALLOW}\n")) && asked[0].ends_with("Do it? [Y/n] ") && !asked[0].contains("sudo"), "{}", asked[0]);
    assert_eq!(bed.changes(), [UFW_ALLOW]);
    let again = open(&sys, 7477, Mode::Ask, &mut never);
    assert_eq!(again.lines, done.lines);
    assert_eq!(bed.changes().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_machine_with_no_private_network_gets_no_rule() {
    let bed = Bed::new("fw-no-lan");
    bed.set("ip.out", "1: lo    inet 127.0.0.1/8 scope host lo\n2: ppp0    inet 8.8.4.4/24 scope global ppp0\n");
    let done = open(&bed.sys(Os::Linux, false, true), 7477, Mode::Yes, &mut never);
    plain(&done);
    assert_eq!(done.level, Level::Blocked);
    assert!(done.lines[0].starts_with("firewall: ufw is on and this machine has no address in a private network"), "{:?}", done.lines);
    assert!(bed.changes().is_empty());
}

#[cfg(unix)]
#[test]
fn a_new_port_replaces_the_rule_azci_made() {
    let bed = Bed::new("fw-port");
    let sys = bed.sys(Os::Linux, false, true);
    let mut yes = |_: &str| true;
    assert_eq!(open(&sys, 7477, Mode::Ask, &mut yes).level, Level::Open);
    let moved = open(&sys, 7480, Mode::Ask, &mut yes);
    assert_eq!(moved.level, Level::Open, "{:?}", moved.lines);
    assert_eq!(moved.lines, ["firewall: open for 192.168.1.0/24 on 7480/udp (ufw rule azci-listener)"]);
    assert_eq!(bed.read("ufw.rules"), "7480 192.168.1.0/24 azci-listener\n", "the old port is closed, the new one is open");
    assert!(bed.changes().iter().any(|c| c == "ufw delete allow from 192.168.1.0/24 to any port 7477 proto udp"));
    assert_eq!(Record::read(&bed.home).and_then(|r| r.applied), Some(rule(7480, &["192.168.1.0/24"])));
}

#[cfg(unix)]
#[test]
fn a_rule_without_the_tag_is_never_removed() {
    let bed = Bed::new("fw-untagged");
    // a person made this rule by hand
    bed.set("ufw.rules", "7477 192.168.1.0/24\n");
    let sys = bed.sys(Os::Linux, false, true);
    let mut yes = |_: &str| true;
    let first = open(&sys, 7477, Mode::Ask, &mut yes);
    assert_eq!(first.level, Level::Open, "the port is open for that network already: {:?}", first.lines);
    let moved = open(&sys, 7480, Mode::Ask, &mut yes);
    assert_eq!(moved.level, Level::Open, "{:?}", moved.lines);
    assert!(!bed.changes().iter().any(|c| c.contains("ufw delete")), "{:?}", bed.changes());
    assert_eq!(bed.read("ufw.rules"), "7477 192.168.1.0/24\n7480 192.168.1.0/24 azci-listener\n");
    // closing removes the rule azci made and leaves the one of the person
    let closed = close(&sys, Mode::Ask, &mut yes);
    plain(&closed);
    assert_eq!(closed.level, Level::Removed, "{:?}", closed.lines);
    assert_eq!(bed.read("ufw.rules").trim_end(), "7477 192.168.1.0/24");
    // the rule of the person was never azci's: closing for the port it recorded before leaves it as well
    assert!(!bed.changes().iter().any(|c| c.contains("delete allow from 192.168.1.0/24 to any port 7477")));
}

#[cfg(unix)]
#[test]
fn closing_removes_the_rule_and_the_record_and_says_when_there_is_none() {
    let bed = Bed::new("fw-close");
    let sys = bed.sys(Os::Linux, false, true);
    assert_eq!(close(&sys, Mode::Ask, &mut never).lines, ["firewall: no azci-listener rule is recorded on this machine"]);
    assert!(bed.changes().is_empty());

    let mut yes = |_: &str| true;
    open(&sys, 7477, Mode::Ask, &mut yes);
    let mut no = |_: &str| false;
    let kept = close(&sys, Mode::Ask, &mut no);
    plain(&kept);
    assert_eq!(kept.level, Level::Blocked);
    assert_eq!(kept.lines, ["firewall: the rule azci-listener stays open on 7477/udp; remove it with: sudo ufw delete allow from 192.168.1.0/24 to any port 7477 proto udp"]);
    assert_eq!(bed.read("ufw.rules"), "7477 192.168.1.0/24 azci-listener\n");
    assert!(Record::read(&bed.home).is_some());

    let closed = close(&sys, Mode::Ask, &mut yes);
    plain(&closed);
    assert_eq!(closed.level, Level::Removed);
    assert_eq!(closed.lines, ["firewall: removed the rule azci-listener (ufw)"]);
    assert!(bed.read("ufw.rules").is_empty());
    assert_eq!(Record::read(&bed.home), None);
    let count = bed.changes().len();
    assert_eq!(close(&sys, Mode::Ask, &mut never).lines, ["firewall: no azci-listener rule is recorded on this machine"]);
    assert_eq!(bed.changes().len(), count);
}

#[cfg(unix)]
#[test]
fn firewalld_gets_a_service_and_a_rich_rule_and_loses_them_again() {
    let bed = Bed::new("fw-firewalld");
    std::fs::write(&bed.conf, "ENABLED=no\n").unwrap();
    let print = open(&bed.sys(Os::Linux, false, false), 7477, Mode::Ask, &mut never);
    assert_eq!((print.level, print.backend), (Level::Blocked, Some(Backend::Firewalld)));
    assert_eq!(
        print.lines,
        ["firewall: blocked, run: sudo firewall-cmd --permanent --delete-service=azci-listener; sudo firewall-cmd --permanent --new-service=azci-listener && sudo firewall-cmd --permanent --service=azci-listener --add-port=7477/udp && sudo firewall-cmd --permanent '--add-rich-rule=rule family=\"ipv4\" source address=\"192.168.1.0/24\" service name=\"azci-listener\" accept' && sudo firewall-cmd --reload"]
    );

    let sys = bed.sys(Os::Linux, false, true);
    let mut yes = |_: &str| true;
    let done = open(&sys, 7477, Mode::Ask, &mut yes);
    plain(&done);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert_eq!(done.lines, ["firewall: open for 192.168.1.0/24 on 7477/udp (firewalld service azci-listener)"]);
    assert_eq!(bed.read("fwd.svc"), "exists\n7477/udp\n");
    assert_eq!(bed.read("fwd.rich"), "rule family=\"ipv4\" source address=\"192.168.1.0/24\" service name=\"azci-listener\" accept\n");
    let count = bed.changes().len();
    assert_eq!(open(&sys, 7477, Mode::Ask, &mut never).lines, done.lines, "firewalld can be read without rights: it is open, no question is asked");
    assert_eq!(bed.changes().len(), count);

    let moved = open(&sys, 7480, Mode::Ask, &mut yes);
    assert_eq!(moved.level, Level::Open, "{:?}", moved.lines);
    assert_eq!(bed.read("fwd.svc"), "exists\n7480/udp\n");
    assert_eq!(bed.read("fwd.rich").lines().count(), 1);

    let closed = close(&sys, Mode::Ask, &mut yes);
    assert_eq!(closed.level, Level::Removed, "{:?}", closed.lines);
    assert_eq!(closed.lines, ["firewall: removed the rule azci-listener (firewalld)"]);
    assert!(bed.read("fwd.svc").is_empty() && bed.read("fwd.rich").is_empty());
    assert_eq!(Record::read(&bed.home), None);
}

#[cfg(unix)]
#[test]
fn firewalld_that_does_not_run_gets_no_rule() {
    let bed = Bed::new("fw-firewalld-off");
    std::fs::write(&bed.conf, "ENABLED=no\n").unwrap();
    bed.set("fwd-off", "1");
    assert_eq!(open(&bed.sys(Os::Linux, false, true), 7477, Mode::Yes, &mut never).level, Level::Off);
    assert!(bed.changes().is_empty());
}

/// The rule of before is not forgotten when the system does not say whether its firewall is on.
#[cfg(unix)]
#[test]
fn an_answer_that_nobody_can_read_is_not_a_firewall_that_is_off() {
    let bed = Bed::new("fw-not-known");
    for (os, file, text) in [(Os::Mac, "mac.state", "no idea\n"), (Os::Windows, "win.profiles", "")] {
        bed.set(file, text);
        assert_eq!(check(&bed.sys(os, false, true), 7477).level, Level::NotKnown, "{os:?}");
    }
    let record = Record { backend: Backend::Ufw, level: Level::Open, applied: Some(Rule { port: 7477, subnets: Vec::new() }), wanted: None };
    record.write(&bed.home);
    assert_eq!(open(&bed.sys(Os::Mac, false, true), 7477, Mode::Yes, &mut never).level, Level::NotKnown);
    assert_eq!(Record::read(&bed.home), Some(record));
}

#[cfg(unix)]
#[test]
fn the_macos_application_firewall_lets_the_program_in() {
    let bed = Bed::new("fw-mac");
    let sys = bed.sys(Os::Mac, false, true);
    let tool = bed.mac.display().to_string();

    bed.set("mac.state", "0\n");
    let off = open(&sys, 7477, Mode::Yes, &mut never);
    assert_eq!((off.level, off.lines), (Level::Off, vec!["firewall: the macOS application firewall is off, so azci opens no rule".to_string()]));
    assert!(bed.changes().is_empty());

    bed.set("mac.state", "1\n");
    bed.set("mac-blockall", "1");
    let blocked = open(&sys, 7477, Mode::Yes, &mut never);
    plain(&blocked);
    assert_eq!(blocked.level, Level::Blocked);
    assert!(blocked.lines[0].starts_with("firewall: the macOS firewall blocks all incoming connections") && blocked.lines[0].contains("does not change that setting"), "{:?}", blocked.lines);
    assert!(bed.changes().is_empty());
    std::fs::remove_file(bed.dir.join("state/mac-blockall")).unwrap();

    let mut asked: Vec<String> = Vec::new();
    let mut yes = |q: &str| {
        asked.push(q.to_string());
        true
    };
    let done = open(&sys, 7477, Mode::Ask, &mut yes);
    plain(&done);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert!(done.lines[0].starts_with("firewall: open for incoming connections to the program azci"), "{:?}", done.lines);
    assert!(asked[0].starts_with("the macOS application firewall is on and does not let"), "{}", asked[0]);
    assert_eq!(bed.read("mac.apps"), "/opt/azci/bin/azci allow\n");
    assert!(bed.changes().contains(&format!("sudo {tool} --add /opt/azci/bin/azci")) && bed.changes().contains(&format!("sudo {tool} --unblockapp /opt/azci/bin/azci")), "{:?}", bed.changes());
    let count = bed.changes().len();
    assert_eq!(open(&sys, 7477, Mode::Ask, &mut never).level, Level::Open);
    assert_eq!(bed.changes().len(), count, "the entry is listed and allowed: no question is asked");

    let mut yes_again = |_: &str| true;
    let closed = close(&sys, Mode::Ask, &mut yes_again);
    assert_eq!((closed.level, closed.lines), (Level::Removed, vec!["firewall: removed the rule azci-listener (the macOS application firewall)".to_string()]));
    assert!(bed.read("mac.apps").is_empty());
}

#[cfg(unix)]
#[test]
fn windows_defender_gets_a_rule_for_the_program_and_the_local_subnet() {
    let bed = Bed::new("fw-windows");
    let sys = bed.sys(Os::Windows, false, true);

    bed.set("win.profiles", "Domain|False\nPrivate|False\nPublic|False\n");
    let off = open(&sys, 7477, Mode::Yes, &mut never);
    assert_eq!((off.level, off.lines), (Level::Off, vec!["firewall: Windows Defender Firewall is off, so azci opens no rule".to_string()]));

    bed.set("win.profiles", "Domain|False\nPrivate|True\nPublic|True\n");
    let mut asked: Vec<String> = Vec::new();
    let mut yes = |q: &str| {
        asked.push(q.to_string());
        true
    };
    let done = open(&sys, 7477, Mode::Ask, &mut yes);
    plain(&done);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert_eq!(done.lines, ["firewall: open for the local subnet on 7477/udp (Windows Defender Firewall rule azci-listener)"]);
    assert!(
        asked[0].contains("  netsh advfirewall firewall add rule name=azci-listener dir=in action=allow protocol=UDP localport=7477 remoteip=LocalSubnet program=\"/opt/azci/bin/azci\"\n")
            && asked[0].ends_with("Windows asks you to allow the change. Do it? [Y/n] "),
        "{}",
        asked[0]
    );
    assert_eq!(bed.read("win.rule"), "True|Inbound|Allow|UDP|7477|LocalSubnet|/opt/azci/bin/azci\n");
    let changes = bed.changes();
    assert_eq!(changes[0], "asked for: netsh advfirewall firewall delete rule name=azci-listener", "{changes:?}");
    assert!(changes.iter().any(|c| c.starts_with("netsh advfirewall firewall add rule name=azci-listener dir=in action=allow protocol=UDP localport=7477 remoteip=LocalSubnet")), "{changes:?}");
    let count = changes.len();
    assert_eq!(open(&sys, 7477, Mode::Ask, &mut never).level, Level::Open);
    assert_eq!(bed.changes().len(), count);

    let mut yes_again = |_: &str| true;
    let closed = close(&sys, Mode::Ask, &mut yes_again);
    assert_eq!(closed.level, Level::Removed, "{:?}", closed.lines);
    assert!(bed.read("win.rule").is_empty());
}

#[cfg(unix)]
#[test]
fn an_administrator_on_windows_runs_netsh_itself() {
    let bed = Bed::new("fw-windows-admin");
    bed.set("win.profiles", "Public|True\n");
    let done = open(&bed.sys(Os::Windows, true, true), 7477, Mode::Yes, &mut never);
    assert_eq!(done.level, Level::Open, "{:?}", done.lines);
    assert!(bed.changes().iter().all(|c| c.starts_with("netsh ")), "{:?}", bed.changes());
}

#[cfg(unix)]
#[test]
fn the_report_is_json_for_scripts() {
    let bed = Bed::new("fw-json");
    let done = open(&bed.sys(Os::Linux, false, false), 7477, Mode::Ask, &mut never);
    let json = done.json();
    assert_eq!((json["state"].as_str(), json["backend"].as_str(), json["port"].as_u64()), (Some("blocked"), Some("ufw"), Some(7477)));
    assert_eq!(json["scope"][0].as_str(), Some("192.168.1.0/24"));
    assert_eq!(json["line"].as_str(), Some(done.lines[0].as_str()));
}
