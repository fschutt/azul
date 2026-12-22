//! From the modules of a code to its text: format, mask, order of the bytes, error correction, segments.

use crate::{
    field::{Gf, Gf16, Gf256},
    grid::Bits,
    version_db::{RSParameters, VersionInfo, VERSION_DATA_BASE},
};

/// The version of a code, 1 to 40: how many modules it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version(pub usize);

impl Version {
    pub fn new(number: usize) -> Option<Self> {
        (1..VERSION_DATA_BASE.len()).contains(&number).then_some(Self(number))
    }

    /// Modules on a side.
    pub const fn modules(self) -> usize {
        self.0 * 4 + 17
    }

    /// The same as a signed number.
    pub fn side(self) -> i32 {
        i32::try_from(self.modules()).unwrap_or(0)
    }

    fn info(self) -> &'static VersionInfo {
        VERSION_DATA_BASE.get(self.0).unwrap_or(&VERSION_DATA_BASE[1])
    }

    /// The rows (and columns) of the small marks.
    pub fn small_marks(self) -> impl Iterator<Item = i32> {
        self.info().apat.iter().take_while(|m| **m != 0).filter_map(|m| i32::try_from(*m).ok())
    }
}

/// The text of a code, also of one that is seen in a mirror.
pub fn text(bits: &Bits) -> Option<String> {
    let data = corrected(bits).or_else(|| corrected(&bits.mirrored()))?;
    String::from_utf8(segments(bits.version, &data)?).ok()
}

/// The error correction level and the mask a code says it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Format {
    level: usize,
    mask: u16,
}

/// The format, written twice around the corner marks.
fn format(bits: &Bits) -> Option<Format> {
    const XS: [usize; 15] = [8, 8, 8, 8, 8, 8, 8, 8, 7, 5, 4, 3, 2, 1, 0];
    const YS: [usize; 15] = [0, 1, 2, 3, 4, 5, 7, 8, 8, 8, 8, 8, 8, 8, 8];
    let size = bits.version.modules();
    let word = |places: &mut dyn Iterator<Item = (usize, usize)>| {
        places.fold(0_u16, |word, (y, x)| word << 1 | u16::from(bits.at(y, x))) ^ 0x5412
    };
    let near = word(&mut (0..15).rev().map(|i| (YS[i], XS[i])));
    let far = word(&mut (0..7).map(|i| (size - 1 - i, 8)).chain((0..8).map(|i| (8, size - 8 + i))));
    let data = corrected_format(near).or_else(|| corrected_format(far))? >> 10;
    Some(Format { level: usize::from(data >> 3), mask: data & 7 })
}

fn corrected_format(mut word: u16) -> Option<u16> {
    let syndromes = |word: u16| {
        let mut s = [Gf16::ZERO; 64];
        for (i, s) in s.iter_mut().take(6).enumerate() {
            for j in (0..15).filter(|j| word >> j & 1 == 1) {
                *s = *s + Gf16::GENERATOR.pow((i + 1) * j);
            }
        }
        s
    };
    let wrong = |s: &[Gf16; 64]| s.iter().any(|s| *s != Gf16::ZERO);
    let s = syndromes(word);
    if wrong(&s) {
        let sigma = berlekamp_massey(&s, 6);
        for i in 0..15 {
            if value_at(&sigma, Gf16::GENERATOR.pow(15 - i)) == Gf16::ZERO {
                word ^= 1 << i;
            }
        }
    }
    (!wrong(&syndromes(word))).then_some(word)
}

/// Whether the mask turns the module at (`y`, `x`) round.
fn is_masked(mask: u16, y: usize, x: usize) -> bool {
    match mask {
        0 => (y + x) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (y + x) % 3 == 0,
        4 => (y / 2 + x / 3) % 2 == 0,
        5 => (y * x) % 2 + (y * x) % 3 == 0,
        6 => ((y * x) % 2 + (y * x) % 3) % 2 == 0,
        _ => ((y * x) % 3 + (y + x) % 2) % 2 == 0,
    }
}

/// Whether the module belongs to the code's own marks and not to its data.
fn is_reserved(version: Version, y: usize, x: usize) -> bool {
    let size = version.modules();
    // The corner marks with the format, and the lines of alternating modules.
    if (y < 9 && (x < 9 || x + 8 >= size)) || (y + 8 >= size && x < 9) || y == 6 || x == 6 {
        return true;
    }
    // The version, beside two of the corner marks.
    if version.0 >= 7 && ((y < 6 && x + 11 >= size) || (y + 11 >= size && x < 6)) {
        return true;
    }
    // The small marks: none where a corner mark is.
    let marks = version.info().apat;
    let last = marks.iter().take_while(|m| **m != 0).count().saturating_sub(1);
    let on = |v: usize| marks.iter().take_while(|m| **m != 0).position(|m| m.abs_diff(v) < 3);
    match (on(y), on(x)) {
        (Some(y), Some(x)) => (y == last && x == last) || (0 < y && y < last) || (0 < x && x < last),
        _ => false,
    }
}

/// The bytes of the data modules, from the lower right corner up and down in stripes of two.
fn bytes(bits: &Bits, mask: u16) -> Vec<u8> {
    let size = bits.version.modules();
    let mut bytes = Vec::with_capacity(bits.version.info().data_bytes);
    let (mut byte, mut filled) = (0_u8, 0);
    // The stripes: the column of alternating modules is in none.
    let stripes = (7..size).rev().step_by(2).chain((1..6).rev().step_by(2));
    for (stripe, right) in stripes.enumerate() {
        for step in 0..size {
            let y = if stripe % 2 == 0 { size - 1 - step } else { step };
            for x in [right, right - 1] {
                if is_reserved(bits.version, y, x) {
                    continue;
                }
                byte = byte << 1 | u8::from(bits.at(y, x) != is_masked(mask, y, x));
                filled += 1;
                if filled == 8 {
                    bytes.push(byte);
                    (byte, filled) = (0, 0);
                }
            }
        }
    }
    bytes
}

/// The data of the code, its blocks put in order and corrected.
fn corrected(bits: &Bits) -> Option<Vec<u8>> {
    let format = format(bits)?;
    let bytes = bytes(bits, format.mask);
    let info = bits.version.info();
    let short = info.ecc.get(format.level)?;
    // The long blocks have one byte of data more; there are as many as it takes to fill the code.
    let long = RSParameters { bs: short.bs + 1, dw: short.dw + 1, ns: short.ns };
    let longs = info.data_bytes.checked_sub(short.bs * short.ns)? / long.bs;
    let blocks = short.ns + longs;
    let correction_from = short.dw * blocks + longs;
    let mut data = Vec::with_capacity(info.data_bytes);
    for i in 0..blocks {
        let shape = if i < short.ns { short } else { &long };
        let mut block = Vec::with_capacity(shape.bs);
        for j in 0..short.dw {
            block.push(*bytes.get(j * blocks + i)?);
        }
        if i >= short.ns {
            block.push(*bytes.get(short.dw * blocks + (i - short.ns))?);
        }
        for j in 0..shape.bs - shape.dw {
            block.push(*bytes.get(correction_from + j * blocks + i)?);
        }
        correct(&mut block, shape.bs - shape.dw)?;
        block.truncate(shape.dw);
        data.extend(block);
    }
    Some(data)
}

/// Corrects a block whose last `parity` bytes are its error correction (Reed and Solomon). `None`: too much is wrong.
fn correct(block: &mut [u8], parity: usize) -> Option<()> {
    let Some(s) = syndromes(block, parity) else {
        return Some(());
    };
    let sigma = berlekamp_massey(&s, parity);
    let mut slope = [Gf256::ZERO; 64];
    for i in (1..64).step_by(2) {
        slope[i - 1] = sigma[i];
    }
    let mut omega = [Gf256::ZERO; 64];
    for i in 0..parity.saturating_sub(1) {
        for j in 0..parity - 1 - i {
            omega[i + j] = omega[i + j] + sigma[i] * s[j + 1];
        }
    }
    for (i, byte) in block.iter_mut().rev().enumerate() {
        let at = Gf256::GENERATOR.pow(255 - i);
        if value_at(&sigma, at) == Gf256::ZERO {
            let slope = value_at(&slope, at);
            if slope == Gf256::ZERO {
                return None;
            }
            *byte = (Gf(*byte) + value_at(&omega, at) / slope).0;
        }
    }
    syndromes(block, parity).is_none().then_some(())
}

/// The block's values at the first `parity` powers of 2; `None` when all are 0, which is a block without an error.
fn syndromes(block: &[u8], parity: usize) -> Option<[Gf256; 64]> {
    let mut s = [Gf256::ZERO; 64];
    for (i, s) in s.iter_mut().take(parity).enumerate() {
        let at = Gf256::GENERATOR.pow(i);
        *s = block.iter().fold(Gf256::ZERO, |sum, byte| sum * at + Gf(*byte));
    }
    s.iter().any(|s| *s != Gf256::ZERO).then_some(s)
}

/// The value of a polynomial, its constant first.
fn value_at<const B: u32, const P: u16>(polynomial: &[Gf<B, P>; 64], x: Gf<B, P>) -> Gf<B, P> {
    polynomial.iter().rev().fold(Gf::ZERO, |sum, c| sum * x + *c)
}

/// The shortest recurrence that makes the first `n` syndromes: its zeros say where the errors are (Berlekamp, Massey).
fn berlekamp_massey<const B: u32, const P: u16>(s: &[Gf<B, P>; 64], n: usize) -> [Gf<B, P>; 64] {
    let mut current = [Gf::ZERO; 64];
    current[0] = Gf::ONE;
    let (mut before, mut off_before) = (current, Gf::ONE);
    let (mut length, mut since) = (0_usize, 1_usize);
    for n in 0..n.min(64) {
        let off = (0..=length.min(n)).fold(Gf::ZERO, |sum, i| sum + current[i] * s[n - i]);
        if off == Gf::ZERO {
            since += 1;
            continue;
        }
        let old = current;
        let by = off / off_before;
        for (to, from) in current.iter_mut().skip(since).zip(&before) {
            *to = *to + *from * by;
        }
        if length * 2 <= n {
            length = n + 1 - length;
            (before, off_before, since) = (old, off, 1);
        } else {
            since += 1;
        }
    }
    current
}

/// The bits of the data, read one number after the other.
struct Stream<'a> {
    data: &'a [u8],
    at: usize,
}

impl Stream<'_> {
    const fn left(&self) -> usize {
        self.data.len() * 8 - self.at
    }

    /// The next `count` bits as a number (16 at most are asked for); `None` when there are not so many.
    fn take(&mut self, count: usize) -> Option<usize> {
        if self.left() < count {
            return None;
        }
        let mut number = 0;
        for _ in 0..count {
            let byte = self.data.get(self.at / 8)?;
            number = number << 1 | usize::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(number)
    }
}

/// What the segments of the data say, as bytes. `None` for a segment that is cut short or of an unknown kind.
fn segments(version: Version, data: &[u8]) -> Option<Vec<u8>> {
    let mut stream = Stream { data, at: 0 };
    let mut out = Vec::new();
    // How wide the length of a segment is depends on the version.
    let wide = |small, middle, large| match version.0 {
        0..=9 => small,
        10..=26 => middle,
        _ => large,
    };
    while stream.left() >= 4 {
        match stream.take(4)? {
            0 => break,
            1 => {
                let mut count = stream.take(wide(10, 12, 14))?;
                while count > 0 {
                    let digits = count.min(3);
                    let number = stream.take(digits * 3 + 1)?;
                    digits_of(number, digits, 10, |d| b'0' + d, &mut out);
                    count -= digits;
                }
            }
            2 => {
                const LETTERS: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
                let mut count = stream.take(wide(9, 11, 13))?;
                while count > 0 {
                    let letters = count.min(2);
                    let number = stream.take(letters * 5 + 1)?;
                    digits_of(number, letters, 45, |d| LETTERS.get(usize::from(d)).copied().unwrap_or(b' '), &mut out);
                    count -= letters;
                }
            }
            4 => {
                for _ in 0..stream.take(wide(8, 16, 16))? {
                    out.push(u8::try_from(stream.take(8)?).ok()?);
                }
            }
            // The character set of what follows: it is read as UTF-8 whatever it says. One, two or three bytes.
            7 => {
                let first = stream.take(8)?;
                let more = if first & 0xc0 == 0x80 { 8 } else if first & 0xe0 == 0xc0 { 16 } else { 0 };
                stream.take(more)?;
            }
            // 8, Kanji in Shift JIS, is no UTF-8 text.
            _ => return None,
        }
    }
    Some(out)
}

/// The `count` digits of `number` in base `base`, the highest first.
fn digits_of(number: usize, count: usize, base: usize, name: impl Fn(u8) -> u8, out: &mut Vec<u8>) {
    let highest = u32::try_from(count).unwrap_or(1).saturating_sub(1);
    for place in (0..=highest).rev() {
        let digit = number / base.pow(place) % base;
        out.push(name(u8::try_from(digit).unwrap_or(0)));
    }
}

#[cfg(test)]
#[path = "decode_test.rs"]
mod decode_test;
