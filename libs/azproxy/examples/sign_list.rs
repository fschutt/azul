//! Signs a proxy list for a trial of a network on one computer, without ssh: `sign_list DIR NETWORK SERIAL NAME,PUBLIC,LINK,ADDRESS,PORT...`,
//! with the BRIDGE_PUBLIC and the LINK_ID that `azproxy keygen` prints on each server.
//! The key of the trial is made in DIR the first time. DIR/owner.txt is for `azproxy trust`, DIR/list.txt for `azproxy apply`.

use std::{fs, path::Path};

use azproxy::{
    proxylist::{sign, LinkId, Member, ProxyList},
    records::{fingerprint, public_text},
};
use azul_crypto::{registry::SUITE_STRONG_1024, rng::OsRng, sig::SigningKeys, Rng};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, network, serial, members @ ..] = args.as_slice() else { return Err("sign_list DIR NETWORK SERIAL NAME,PUBLIC,LINK,ADDRESS,PORT...".to_string()) };
    let dir = Path::new(dir);
    let words = |error: std::io::Error| error.to_string();
    fs::create_dir_all(dir).map_err(words)?;
    let file = dir.join("trial.key");
    if !file.is_file() {
        let mut seeds = [0u8; 64];
        OsRng.fill(&mut seeds).map_err(|error| format!("{error:?}"))?;
        // a key is for its owner alone, one of a trial too
        azdrive_cli::tools::perm::write_file(&file, &seeds, 0o600, true).map_err(|failure| failure.message)?;
    }
    let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, &fs::read(&file).map_err(words)?).map_err(|error| format!("{error:?}"))?;
    fs::write(dir.join("owner.txt"), public_text(&keys.verify_keys())).map_err(words)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|error| error.to_string())?.as_secs();
    let mut list = ProxyList { network: network.clone(), serial: serial.parse().map_err(|_| "the serial is a number".to_string())?, issued: now, members: Vec::new() };
    for member in members {
        let parts: Vec<&str> = member.split(',').collect();
        let [name, public, link, address, port] = parts.as_slice() else { return Err(format!("{member}: NAME,PUBLIC,LINK,ADDRESS,PORT")) };
        let public = azlin_sdt::text::unhex_vec(public).ok_or("PUBLIC is hexadecimal")?;
        list.members.push(Member { name: (*name).to_string(), id: fingerprint(&public), link: LinkId::parse(link).ok_or("LINK is 96 hexadecimal digits")?, addresses: vec![address.parse().map_err(|_| "ADDRESS is an IP address")?], place: None, port: Some(port.parse().map_err(|_| "PORT is a number")?) });
    }
    list.members.sort_by(|a, b| a.name.cmp(&b.name));
    fs::write(dir.join("list.txt"), sign(&list, &keys, now, &mut OsRng).map_err(|refusal| refusal.text)?).map_err(words)
}
