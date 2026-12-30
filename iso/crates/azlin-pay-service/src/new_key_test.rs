//! The two halves of a new key fit together, and the secret one is seen by nobody.

use super::*;

/// RED when the site signs with another key than the map names: the storage would refuse everything that somebody paid for.
#[test]
fn the_public_half_belongs_to_the_key_in_the_file() {
    let dir = std::env::temp_dir().join(azlin_proto::random_id("azlin-pay-key"));
    std::fs::create_dir(&dir).expect("a folder");
    let file = dir.join("payments.key");
    let public = create(&file).expect("a key");
    assert_eq!(public_of(&file), Ok(public.clone()));

    let secret = std::fs::read_to_string(&file).expect("it is there");
    let signer = SeedSigner::from_secret(&b64_decode(&secret).expect("base64")).expect("a key");
    let named = PublicKeys::try_from(public.key.clone()).expect("a map can name it");
    let signs = PublicKeys::from_signer(&signer.public().to_bytes()).expect("a key of a map");
    assert_eq!(named, signs);
    assert!(!public.key.contains(&secret));

    // a second run does not take the first key away
    assert!(create(&file).is_err());
    assert_eq!(std::fs::read_to_string(&file).ok(), Some(secret));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).expect("a file").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    // another file is no key, and nothing of it is shown
    let other = dir.join("other");
    std::fs::write(&other, "a secret word").expect("a file");
    let why = public_of(&other).expect_err("no key");
    assert!(!why.contains("secret word"), "{why}");
    std::fs::remove_dir_all(&dir).expect("the folder of this test");
}
