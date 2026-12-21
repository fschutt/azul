//! The hashes below were made by PHP 8.6.1 (`password_hash`, and the phpass loop written in PHP), `htpasswd`, and the test file of
//! phpass itself; none by this crate.

use super::*;

const WORDS: &str = "Grüße, Welt 42";

fn good(hash: &str, password: &str) {
    assert_eq!(password_verify(hash, password.as_bytes()), Ok(true), "{hash}");
    assert_eq!(password_verify(hash, format!("{password}x").as_bytes()), Ok(false), "{hash}");
    assert_eq!(password_verify(hash, b""), Ok(password.is_empty()), "{hash}");
}

#[test]
fn a_bcrypt_hash_of_php_and_of_htpasswd_is_checked() {
    good("$2y$05$QrFXgc.4YW1ZZbBx3Z//tOJf7kVhzEbjCILxeI8U0MU8o/dx9NXxa", WORDS);
    good("$2y$06$tQPsmHBaep1YVnOFALeXLOxgLHNv/9PyFH8r/dT.aB7nvh65VJKXm", "correct horse");
    good("$2y$05$PhsyBMhC34.1PHeJxZKpo.xTZO2aX4oJ5bMYb.k.UKQm1ysbejbUa", "apache pw");
    good("$2b$05$QrFXgc.4YW1ZZbBx3Z//tOJf7kVhzEbjCILxeI8U0MU8o/dx9NXxa", WORDS);
}

#[test]
fn bcrypt_reads_72_bytes_as_php_does() {
    let hash = "$2y$04$U7zHAo4XQjm2cvovcnSvSuG7Tqxm2WiMTmlYb/zgUQYyCtosf7Ai.";
    assert_eq!(password_verify(hash, "a".repeat(100).as_bytes()), Ok(true));
    assert_eq!(password_verify(hash, "a".repeat(72).as_bytes()), Ok(true));
    assert_eq!(password_verify(hash, "a".repeat(71).as_bytes()), Ok(false));
}

#[test]
fn a_password_with_a_nul_byte_never_passes_bcrypt() {
    // CVE-2024-3096: PHP made the hash of the empty password for one that starts with a NUL byte, and then took any such password.
    let empty = "$2y$04$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZO";
    assert_eq!(password_verify(empty, b""), Ok(true));
    assert_eq!(password_verify(empty, b"\0"), Ok(false));
    assert_eq!(password_verify(empty, b"\0anything"), Ok(false));
}

#[test]
fn a_broken_bcrypt_text_is_an_error_and_never_a_match() {
    // CVE-2023-0567: a salt that a `$` cuts short.
    for hash in [
        "$2y$04$Nbg9rd94FBz9KR$vwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZO",
        "$2y$04$$",
        "$2y$04$",
        "$2y$4$",
        "$2y$04$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZ",
        "$2y$04$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZOO",
        "$2y$+4$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZO",
        "$2y$ü$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZOO",
        "$2x$04$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZO",
        "$wp$2y$",
        "",
        "secret",
        "5f4dcc3b5aa765d61d8327deb882cf99",
    ] {
        assert!(password_verify(hash, b"").is_err(), "{hash}");
        assert!(password_verify(hash, hash.as_bytes()).is_err(), "{hash}");
    }
}

#[test]
fn the_cost_of_a_row_is_capped_before_any_work() {
    let costly = [
        "$2y$31$Nbg9rd94FBz9KRovwk4gbuwTsLSL..tukDbGmnTGUsMGll3d7tzZO".to_string(),
        "$argon2id$v=19$m=4194304,t=2,p=1$MlV3RFladkdEVE5rR0syUQ$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o".to_string(),
        "$argon2id$v=19$m=1024,t=4000000,p=1$MlV3RFladkdEVE5rR0syUQ$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o".to_string(),
        format!("$P$z{}", "a".repeat(30)),
    ];
    for hash in &costly {
        assert!(matches!(password_verify(hash, b"x"), Err(CryptoError::CostOutOfRange { .. })), "{hash}");
    }
    assert!(matches!(password_verify(&costly[0], &[b'a'; MAX_PASSWORD_BYTES + 1]), Err(CryptoError::TooLarge { .. })));
}

#[test]
fn an_argon2_hash_of_php_is_checked() {
    good("$argon2id$v=19$m=1024,t=2,p=1$MlV3RFladkdEVE5rR0syUQ$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o", WORDS);
    good("$argon2i$v=19$m=1024,t=3,p=1$YVlHSFpORFIzVS5pZlpIaQ$1heVwaH9bLiLLyDQX8+2jc0cjANa9xunLHCc6gbvNw4", WORDS);
    for hash in [
        "$argon2id$v=16$m=1024,t=2,p=1$MlV3RFladkdEVE5rR0syUQ$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o",
        "$argon2id$v=19$m=1024,t=2$MlV3RFladkdEVE5rR0syUQ$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o",
        "$argon2id$v=19$m=1024,t=2,p=1$MlV3RFladkdEVE5rR0syUQ$",
        "$argon2id$v=19$m=1024,t=2,p=1$$RG16KwqXcaiUslbOc5bl4RvBOdIVFNs6cs6oXlcG65o",
        "$argon2id$",
    ] {
        assert!(password_verify(hash, WORDS.as_bytes()).is_err(), "{hash}");
    }
}

#[test]
fn a_phpass_hash_of_wordpress_and_of_phpbb_is_checked() {
    good("$P$9IQRaTwmfeRo7ud9Fh4E2PdI0S3r.L0", "test12345");
    good("$P$912345678DhNdoczf/4F0NyIxgsMVk/", "test12345");
    good("$H$9abcdefghnpKhnh/YV94gxzocJYsCl1", "test12345");
    good("$P$6Zc1d/9.xPMYiHZiclk9hITmjYosuO0", WORDS);
}

#[test]
fn a_hash_of_wordpress_6_8_is_checked() {
    good("$wp$2y$05$uj7w/6zaNogd2KeTjQ4UyejEEU9WwkPiIjiQQJNmHhwkgG5oPI/x.", WORDS);
}

#[test]
fn the_kind_is_read_from_the_first_characters() {
    assert_eq!(password_hash_kind("$2y$10$abc"), Some(PasswordHashKind::Bcrypt));
    assert_eq!(password_hash_kind("$wp$2y$10$abc"), Some(PasswordHashKind::Bcrypt));
    assert_eq!(password_hash_kind("$argon2id$v=19"), Some(PasswordHashKind::Argon2));
    assert_eq!(password_hash_kind("$H$9"), Some(PasswordHashKind::Phpass));
    assert_eq!(password_hash_kind("$1$abc"), None);
}
