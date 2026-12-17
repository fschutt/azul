use azpasswordcore::file::Unlock;

use super::*;
use crate::scratch::Scratch;

#[test]
fn the_vault_opens_with_the_password_and_holds_the_secrets() {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-vault-test")
        .join(std::process::id().to_string()));
    let secrets = [
        ("TOKEN".to_string(), Zeroizing::new("the token".to_string())),
        ("KEY (env prod)".to_string(), Zeroizing::new("two\nlines".to_string())),
    ];
    let path = write(&folder, &secrets, "a master password").expect("written");
    let bytes = fs::read(&path).expect("read");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!bytes.windows(9).any(|w| w == b"the token"));
    let (_, vault) = file::unlock(&bytes, Unlock::Password("a master password"), &Limits::standard())
        .expect("unlocked");
    assert_eq!(vault.name, NAME);
    let mut items: Vec<(&str, &str)> = vault
        .items
        .iter()
        .map(|i| (i.title.as_str(), i.password.as_str()))
        .collect();
    items.sort_unstable();
    assert_eq!(items, [("KEY (env prod)", "two\nlines"), ("TOKEN", "the token")]);
}
