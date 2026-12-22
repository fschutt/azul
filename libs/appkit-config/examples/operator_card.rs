//! Makes the card of a storage operator, for one who runs the servers without AzCtl, and for the end-to-end test of
//! azdrive (`scripts/azdrive_operators_e2e.py`).
//!
//! ```text
//! operator_card keygen KEY            a new signing key into the file KEY (readable by you only)
//! operator_card sign KEY BODY > CARD  the card of the JSON file BODY, signed with KEY
//! operator_card show CARD             what a person sees of a card, and its link for a QR code
//! ```
//!
//! BODY names `name`, `token_server`, `hosts`, `contact`, `serial` and `price_keys`; the module `operators` says what
//! each may hold. The key is the operator: whoever has it can move every customer to another address. Keep it offline.

use std::{fs, path::Path, process::ExitCode};

use azul_appkit_config::operators::{sign_card, CardBody, Operator, MAX_CARD_BYTES};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};

fn read(path: &str) -> Result<String, String> {
    let weight = fs::metadata(path)
        .map_err(|e| format!("{path}: {e}"))?
        .len();
    if weight > MAX_CARD_BYTES as u64 {
        return Err(format!("{path}: too long"));
    }
    fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["keygen", key] => {
            if Path::new(key).exists() {
                return Err(format!("{key} is there already"));
            }
            let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).map_err(|e| e.to_string())?;
            let text = format!("{}\n", STANDARD.encode(keys.to_bytes()));
            azul_storage::durable::replace(
                Path::new(key),
                text.as_bytes(),
                azul_storage::durable::Mode::Private,
            )
            .map_err(|e| format!("{key}: {e}"))?;
            Ok(String::new())
        }
        ["sign", key, body] => {
            let seed = STANDARD
                .decode(read(key)?.trim())
                .map_err(|_| format!("{key} is no key"))?;
            let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, &seed)
                .map_err(|e| format!("{key}: {e}"))?;
            let body: CardBody =
                serde_json::from_str(&read(body)?).map_err(|e| format!("{body}: {e}"))?;
            sign_card(&keys, &body, &mut OsRng).map_err(|e| e.to_string())
        }
        ["show", card] => {
            let card = Operator::read(&read(card)?).map_err(|e| e.to_string())?;
            Ok(format!(
                "{}\n{}\nnumber {}\n{}\n{}",
                card.name(),
                card.token_server(),
                card.serial(),
                card.fingerprint(),
                card.link()
            ))
        }
        _ => Err(String::from(
            "operator_card keygen KEY | sign KEY BODY | show CARD",
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("operator_card: {why}");
            ExitCode::FAILURE
        }
    }
}
