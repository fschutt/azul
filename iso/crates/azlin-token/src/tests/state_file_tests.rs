//! ENV27 leftover: the native token server's `token.json` (the token master, the private issuer
//! keys) was written with the default file permissions. It is written owner-only, whole, and an
//! older one others could read is tightened at the next start.

use std::os::unix::fs::PermissionsExt;

use azlin_proto::master::MasterKey;

use crate::{tighten_state_file, write_state_file, Config};

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "azlin-token-{tag}-{}-{}",
        std::process::id(),
        azlin_proto::hex(&azlin_proto::random_vec(6))
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn env27_token_json_is_written_owner_only_and_a_readable_one_is_tightened() {
    let dir = temp_dir("state");
    let masters = [MasterKey::new(0, [3; 32])];
    let p = dir.join("token.json");
    Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert!(p.exists(), "written");
    assert_eq!(mode(&p), 0o600, "a new token.json is the owner's alone");
    assert!(
        !dir.join("token.json.tmp").exists(),
        "no temporary file left"
    );
    // a token.json from before, readable by everyone: the next start makes it 0600
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    let again = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(mode(&p), 0o600, "tightened");
    assert_eq!(again.masters().len(), 1, "and still read");
    assert_eq!(tighten_state_file(&p), Ok(None), "nothing more to tighten");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(
        tighten_state_file(&p),
        Ok(Some(0o640)),
        "a group's read counts too"
    );
    // a temporary file a cut run left, readable by all, gives way to an owner-only file
    let tmp = dir.join("token.json.tmp");
    std::fs::write(&tmp, b"half").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o666)).unwrap();
    write_state_file(&p, b"{}").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"{}");
    assert_eq!(mode(&p), 0o600);
    assert_eq!(tighten_state_file(&dir.join("absent.json")), Ok(None));
    let _ = std::fs::remove_dir_all(&dir);
}
