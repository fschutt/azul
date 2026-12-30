//! What the tests of this crate share.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, SigningKeys, VerifyKeys},
};

use crate::{
    door::{Begun, Caller, Door, Place},
    kept::Kept,
    list::{List, Server, Signed},
    Id, Me, Member, Members, NetworkKind, SUITE,
};

/// The time of the tests, in seconds since 1970.
pub const NOW: u64 = 1_800_000_000;
/// The kind of the networks of the tests that are about something else.
pub const KIND: NetworkKind = NetworkKind::Proxy;

pub fn keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(SUITE, &mut OsRng).unwrap()
}

/// A server that knows everybody as a member, or whom `members` names.
pub fn me() -> Arc<Me> {
    me_with(|_, _| Member::Yes)
}

pub fn me_with(members: impl Fn(&str, &Id) -> Member + Send + Sync + 'static) -> Arc<Me> {
    me_of(KIND, keys().1, members)
}

/// The server with these keys in networks of this kind.
pub fn me_of(kind: NetworkKind, keys: SigningKeys, members: impl Fn(&str, &Id) -> Member + Send + Sync + 'static) -> Arc<Me> {
    Arc::new(Me::new(keys, Arc::new(azlin_tls::strict_provider()), Members::new(kind, members)).unwrap())
}

pub const fn member_if(is_in: bool) -> Member {
    if is_in { Member::Yes } else { Member::No }
}

/// An id that belongs to no keys.
pub fn id(number: u8) -> Id {
    Id::parse(&format!("{number:02x}").repeat(48)).unwrap()
}

pub fn server(name: &str, id: Id) -> Server {
    Server { name: name.to_string(), id, addresses: vec!["203.0.113.10:443".parse::<SocketAddr>().unwrap()], note: String::new() }
}

/// The list of the network "main" with these servers.
pub fn list(serial: u64, servers: &[Server]) -> List {
    let mut list = List { serial, issued: NOW, origin: [7; 16], ..List::new(KIND, "main") };
    for server in servers {
        list.put(server.clone());
    }
    list
}

pub fn signed(list: List, owner: &SigningKeys) -> Signed {
    Signed::sign(list, owner, &mut OsRng).unwrap()
}

/// The door of a server that has begun with this list.
pub fn door(kept: &Arc<Kept>) -> Door {
    Door::new(vec![Begun::with(kept, 0, 0)])
}

/// A place at a door of its own.
pub fn place() -> Place {
    Door::new(Vec::new()).enter(Caller::NotKnown).unwrap()
}

/// A folder of one test, gone with it.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(test: &str) -> Folder {
        // Each test has a thread of its own, so two with one name do not take away the folder of each other.
        let path = std::env::temp_dir().join(format!("azlin-mesh-{test}-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&path).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        Folder(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
