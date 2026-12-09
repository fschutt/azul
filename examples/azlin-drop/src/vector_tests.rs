//! The known-answer vector of suite 5: fixed inputs and the whole sealed file.

use crate::{
    entropy::{Entropy, Seeded},
    handover::to_hex,
    keys::DropSecret,
    plain::{self, DropMeta, Folder},
    seal,
};

#[test]
fn print_the_suite_5_vector() {
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"azlin-drop kat 1 key")).unwrap();
    let ctx = b"drop:00112233445566778899aabbccddeeff";
    let message = b"From: a@example.com\r\nSubject: kat\r\n\r\nhello\r\n";
    let meta = DropMeta::new(1_791_619_200, Folder::Inbox, &[String::from("$seen")]);
    let plaintext = plain::encode(&meta, message).unwrap();
    let mut draws = Seeded::new(b"azlin-drop kat 1 seal");
    let (mut eph, mut kem, mut nonce) = ([0u8; 32], [0u8; 32], [0u8; 24]);
    draws.fill(&mut eph).unwrap();
    draws.fill(&mut kem).unwrap();
    draws.fill(&mut nonce).unwrap();
    let sealed = seal::seal(&public, ctx, &plaintext, &mut Seeded::new(b"azlin-drop kat 1 seal")).unwrap();
    println!("KAT secret={}", to_hex(secret.expose()));
    println!("KAT public={}", to_hex(public.bundle()));
    println!("KAT key_id={}", public.key_id_hex());
    println!("KAT ctx={}", String::from_utf8_lossy(ctx));
    println!("KAT plaintext={}", to_hex(&plaintext));
    println!("KAT eph={}", to_hex(&eph));
    println!("KAT kem={}", to_hex(&kem));
    println!("KAT nonce={}", to_hex(&nonce));
    println!("KAT sealed={}", to_hex(&sealed));
    println!("KAT sealed_len={}", sealed.len());
}
