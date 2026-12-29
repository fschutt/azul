//! The window of AzWorkspace without a window, for the runs that try the settings of a machine on real programs: it signs and hands out
//! with the calls of the buttons Save and Agent.
//!
//! - `runner_settings found DIR` makes a network of three machines in `DIR`: `pc` holds the owner key and listens on UDP port `BASE`, `box`
//!   on `BASE + 1`, `agent` sends (`BASE` is the variable of that name, 7611 without it). `AZCI_HOME=DIR/box azci mesh serve --port 7612`
//!   starts one. With `HOSTS=ADDRESS,ADDRESS,ADDRESS` the three are on
//!   machines of their own and each listens on UDP port `BASE`: the folder of a name goes to the machine of its address.
//! - `runner_settings save MACHINE [builds=off] [tests=off] [heavy=on|off] [compute=on] [native=on] [secrets=A,B] [senders=NAME,NAME]`, with the
//!   `AZCI_HOME` of the machine that has the owner key: what is not named is the default.
//! - `runner_settings show`: what each machine follows.
//! - `runner_settings forge FROM TO`: the record in the file `FROM` once more with the key of this machine, which is not the owner. No machine takes it.

use std::{collections::BTreeSet, net::SocketAddr, path::Path, process::ExitCode};

use azci::{
    job::Store,
    mesh::net::{
        client, keys,
        members::{self, Member, Role},
        rights_net::{self, Decided, Follows, Overview},
        util::{hex, unhex, Home},
    },
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["found", dir] => found(Path::new(dir)),
        ["show"] => overview().map(|(_, _, seen)| print(&seen)),
        ["save", machine, changes @ ..] => save(machine, changes),
        ["forge", from, to] => forge(Path::new(from), Path::new(to)),
        _ => Err("usage: runner_settings found DIR | show | forge FROM TO | save MACHINE [builds=off] [tests=off] [heavy=on|off] [compute=on] [native=on] [secrets=A,B] [senders=NAME,NAME]".to_string()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn found(dir: &Path) -> Result<(), String> {
    let base: u16 = match std::env::var("BASE") {
        Ok(text) => text.parse().map_err(|e| format!("BASE={text:?}: {e}"))?,
        Err(_) => 7611,
    };
    let places: Vec<SocketAddr> = match std::env::var("HOSTS") {
        Ok(text) => text.split(',').map(|host| host.parse().map(|ip| SocketAddr::new(ip, base)).map_err(|e| format!("HOSTS={text:?}: {e}"))).collect::<Result<_, _>>()?,
        Err(_) => (base..).take(3).map(|port| SocketAddr::from(([127, 0, 0, 1], port))).collect(),
    };
    if places.len() != 3 {
        return Err(format!("HOSTS names {} addresses, not 3", places.len()));
    }
    let mut homes = Vec::new();
    for name in ["pc", "box", "agent"] {
        let store = Store::open_at(dir.join(name))?;
        let folder = store.root.join("node");
        azci::private::open_root(&folder)?;
        let home = Home::without_keyring(folder);
        let identity = keys::load_or_create(&home)?;
        homes.push((name, home, identity));
    }
    let (_, pc, founder) = &homes[0];
    let owner = keys::create_owner(pc)?;
    let (network, mut view) = members::found(pc, &owner, founder, "pc", "bed")?;
    for (name, _, identity) in &homes[1..] {
        (_, view) = network.add(&owner, &Member::of(identity, name, Role::Member))?;
    }
    let list = network.text().ok_or("the new network has no list")?;
    for (name, home, _) in &homes {
        if *name != "pc" {
            drop(members::accept_first(home, &view.name, &view.owner, &list)?);
        }
        for (place, (other, _, identity)) in places.iter().zip(&homes) {
            if other != name {
                client::remember(home, &identity.id_text(), &[*place])?;
            }
        }
    }
    println!("the network bed: pc on {}, box on {}, agent on {}", places[0], places[1], places[2]);
    Ok(())
}

/// The store and the home of `AZCI_HOME`, and what every machine says now.
fn overview() -> Result<(Store, Home, Overview), String> {
    let (store, home) = (Store::open_default()?, Home::open_quietly()?);
    let seen = rights_net::look(&store, &home)?.ok_or("this machine is in no network")?;
    Ok((store, home, seen))
}

fn save(machine: &str, changes: &[&str]) -> Result<(), String> {
    let (store, home, seen) = overview()?;
    let id = |name: &str| seen.rows.iter().find(|row| row.name == name).map(|row| row.id.clone()).ok_or_else(|| format!("no machine {name} in the network"));
    let to = id(machine)?;
    let was = seen.rows.iter().find(|row| row.id == to).map(|row| Decided { rule: row.rule.clone(), native: row.native }).unwrap_or_default();
    let Decided { mut rule, mut native } = Decided::default();
    for change in changes {
        let (key, value) = change.split_once('=').ok_or_else(|| format!("{change:?} is no NAME=VALUE"))?;
        let on = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("{key} is on or off, not {value:?}")),
        };
        let names = || value.split(',').filter(|name| !name.is_empty());
        match key {
            "builds" => rule.builds = on()?,
            "tests" => rule.tests = on()?,
            "heavy" => rule.heavy = Some(on()?),
            "compute" => rule.compute = on()?,
            "native" => native = on()?,
            "secrets" => rule.secrets = Some(names().map(String::from).collect()),
            "senders" => rule.senders = Some(names().map(id).collect::<Result<BTreeSet<String>, String>>()?),
            _ => return Err(format!("no setting {key:?}")),
        }
    }
    print(&rights_net::save(&store, &home, &to, &was, Decided { rule, native })?);
    Ok(())
}

fn forge(from: &Path, to: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let mut record: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let body = unhex(record["body"].as_str().ok_or("the record has no body")?, 1 << 20)?;
    let signature = keys::sign(&keys::load_or_create(&Home::open_quietly()?)?, keys::DOMAIN_RIGHTS, &body)?;
    record["sig"] = hex(&signature).into();
    std::fs::write(to, record.to_string()).map_err(|e| format!("{}: {e}", to.display()))
}

fn print(seen: &Overview) {
    println!("signed: version {}", seen.epoch);
    for row in &seen.rows {
        let follows = match &row.follows {
            Follows::Version { epoch, since } => format!("follows version {epoch} since {since}"),
            Follows::Stopped(fault) => format!("takes no job: {fault}"),
            Follows::Silent(why) => format!("not reached: {why}"),
        };
        println!("{}: {follows}", row.name);
    }
}
