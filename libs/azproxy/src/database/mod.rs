//! A database on the owner's own server, for the app of a site: `azproxy database`.
//!
//! The server gets the MariaDB of its own system's packages, so its security updates come with the ones of the system. It listens on the
//! loopback address and nowhere else. Every site gets a database and a user of its own, who reaches nothing but this database; the password
//! is made here, goes to the servers that need it and is shown to nobody. The other servers of a network reach the database over the sealed
//! link between the servers ([`crate::peers::pipe`]): no port is opened.
//!
//! - [`owner`]: what the owner's computer does, over ssh: say what would change, set up, look, back up, restore, update, remove.
//! - [`look`]: what a server says about itself, and the plan made from it.
//! - [`here`]: what `azproxy` on a server says about the database of a site (`azproxy database here`).
//! - [`copies`]: the backups of a database on the other servers of the network.
//! - [`command`]: `azproxy database`.
//! - `steps.sh`: what needs root on the server. `nightly.sh` and `proof.sh`: the backup of every night, and the proof that it can be read.
//!
//! **One server has the database.** The others hold copies of its backups, and nothing reads from a copy or takes over by itself: two
//! servers that both take writes would end with two halves of a shop.

pub mod command;
pub mod copies;
pub mod here;
#[cfg(feature = "install")]
pub mod look;
#[cfg(feature = "install")]
pub mod owner;

/// The folder of the databases on a server: what was set up, the backups, how the last one ended.
pub static BASE: &str = "/var/lib/azproxy-database";
/// The secret of a site that holds the password of its database here. It has a name of its own: under `DB_PASSWORD` lies the password of a
/// database elsewhere, which the site needs until it has changed over and for the way back. It begins with `DB_`, so no app gets it.
pub static SECRET: &str = "DB_OWN_PASSWORD";
/// The port of the database on the loopback address.
pub const PORT: u16 = 3306;

/// The name of a backup: its time (UTC). Checked before it is a word of a script or a part of a path.
#[must_use]
pub fn valid_backup(name: &str) -> bool {
    let shape = b"0000-00-00T000000Z.sql.gz";
    name.len() == shape.len() && name.bytes().zip(shape).all(|(have, want)| if *want == b'0' { have.is_ascii_digit() } else { have == *want })
}

/// One line of the list of the backups: its name, its size and its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Backup {
    /// A line `NAME BYTES SHA256`; `None` for any other.
    #[must_use]
    pub fn parse(line: &str) -> Option<Backup> {
        let mut words = line.split(' ');
        let (name, bytes, sha256) = (words.next()?, words.next()?.parse().ok()?, words.next()?);
        let good = words.next().is_none() && valid_backup(name) && sha256.len() == 64 && sha256.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        good.then(|| Backup { name: name.to_string(), bytes, sha256: sha256.to_string() })
    }

    /// The line [`Backup::parse`] reads.
    #[must_use]
    pub fn line(&self) -> String {
        format!("{} {} {}", self.name, self.bytes, self.sha256)
    }

    /// The backups of a list, the newest first. A line that is none is left out.
    #[must_use]
    pub fn list(text: &str) -> Vec<Backup> {
        let mut found: Vec<Backup> = text.lines().filter_map(Backup::parse).take(1000).collect();
        found.sort_by(|a, b| b.name.cmp(&a.name));
        found
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
