//! What a stranger makes of good bytes.

use azul_crypto::Rng;

use crate::{below, Dice, Fault};

/// Bytes that are not the good ones.
pub struct Damaged {
    /// What was done, for the message of a test that fails.
    pub how: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// Every place of the first 64 and of the last 16, and every seventh between them. The heads, the numbers and the
/// lengths of our forms stand at the front, and what makes them hold together stands at the end.
fn places(length: usize) -> impl Iterator<Item = usize> {
    let end = length.saturating_sub(16);
    (0..length).filter(move |at| *at < 64 || *at >= end || at % 7 == 0)
}

/// Copies of `good` that are not equal to it: cut, with one bit changed, with four bytes at their largest (a length
/// may stand there), with more behind them, and bytes that have no form at all.
pub fn damaged(good: &[u8], dice: &mut Dice) -> Result<Vec<Damaged>, Fault> {
    let mut out = Vec::new();
    let mut add = |how: String, bytes: Vec<u8>| {
        if bytes != good {
            out.push(Damaged { how, bytes });
        }
    };
    for at in places(good.len()) {
        add(
            format!("cut after {at} bytes"),
            good.iter().take(at).copied().collect(),
        );
        for bit in [0x01, 0x80] {
            let mut bytes = good.to_vec();
            if let Some(byte) = bytes.get_mut(at) {
                *byte ^= bit;
            }
            add(format!("bit {bit:#04x} of byte {at} changed"), bytes);
        }
        let mut bytes = good.to_vec();
        for byte in bytes.iter_mut().skip(at).take(4) {
            *byte = 0xff;
        }
        add(
            format!("the four bytes from {at} on at their largest"),
            bytes,
        );
    }
    add(String::from("one byte more"), [good, &[0]].concat());
    add(String::from("the same twice"), good.repeat(2));
    for number in 0..32 {
        let length = usize::try_from(below(dice, 300)?).map_err(Fault::at("a small number"))?;
        let mut bytes = vec![0; length];
        dice.fill(&mut bytes).map_err(Fault::at("random bytes"))?;
        add(format!("random bytes number {number}"), bytes);
    }
    Ok(out)
}
