//! What goes over a connection.
//!
//! `[kind][version][document, 16 bytes][what]...`. The first word of a connection and the questions of a guest go as
//! they are (the connection itself is encrypted, and what they hold is signed or sealed); everything else is
//! sealed under the newest key of the document, so that somebody who was put out reads nothing of it.

use azlin_space_kit::documents::State;

/// The kind of these messages, beside those of AzChat and AzMeet.
pub const KIND: u8 = 15;
const VERSION: u8 = 1;
const HEAD: usize = 19;

/// A message as it comes in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame<'a> {
    /// Who is there, signed.
    Hello(&'a [u8]),
    /// A momentary or a lasting one, sealed.
    Sealed(&'a [u8]),
    /// A guest asks the device the document lies on.
    Question(u32, &'a [u8]),
    Answer(u32, &'a [u8]),
    /// The document is not open to whoever is at the other end (any more).
    Over,
}

impl Frame<'_> {
    pub(crate) fn encode(&self, doc: &[u8; 16]) -> Vec<u8> {
        let (what, id, rest): (u8, Option<u32>, &[u8]) = match self {
            Frame::Hello(b) => (0, None, b),
            Frame::Sealed(b) => (1, None, b),
            Frame::Question(id, b) => (2, Some(*id), b),
            Frame::Answer(id, b) => (3, Some(*id), b),
            Frame::Over => (4, None, &[]),
        };
        let mut out = Vec::with_capacity(HEAD + 4 + rest.len());
        out.extend_from_slice(&[KIND, VERSION]);
        out.extend_from_slice(doc);
        out.push(what);
        if let Some(id) = id {
            out.extend_from_slice(&id.to_le_bytes());
        }
        out.extend_from_slice(rest);
        out
    }
}

/// The message in `bytes`, and which document it is about.
pub(crate) fn decode(bytes: &[u8]) -> Option<([u8; 16], Frame<'_>)> {
    let (head, rest) = bytes.split_first_chunk::<HEAD>()?;
    let [KIND, VERSION, doc @ .., what] = head else { return None };
    let numbered = || rest.split_first_chunk::<4>().map(|(id, rest)| (u32::from_le_bytes(*id), rest));
    let frame = match what {
        0 => Frame::Hello(rest),
        1 => Frame::Sealed(rest),
        2 => numbered().map(|(id, rest)| Frame::Question(id, rest))?,
        3 => numbered().map(|(id, rest)| Frame::Answer(id, rest))?,
        4 if rest.is_empty() => Frame::Over,
        _ => return None,
    };
    Some((*doc, frame))
}

/// The part of the document somebody sees, in whatever the app counts (lines, pixels of the page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub from: u32,
    pub to: u32,
}

/// A momentary message: only the newest counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Moment {
    /// Goes up with each.
    pub count: u64,
    /// The last line of the log, and the state of the signed lists, that the sender knows: whoever knows less looks.
    pub lines: u64,
    pub people: u64,
    pub chain: u64,
    pub typing: bool,
    pub pointer: Option<(i32, i32)>,
    pub view: Option<(u32, u32)>,
    /// The name, now and then.
    pub name: Option<String>,
    /// What azlin-doc-sync says of the caret.
    pub here: Vec<u8>,
}

impl Moment {
    pub(crate) fn state(&self) -> State {
        State { people: self.people, chain: self.chain }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        for n in [self.count, self.lines, self.people, self.chain] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        let flags = [self.typing, self.pointer.is_some(), self.view.is_some(), self.name.is_some()];
        out.push(flags.iter().zip(0..).fold(0u8, |all, (on, bit)| all | u8::from(*on) << bit));
        if let Some((x, y)) = self.pointer {
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
        }
        if let Some((from, to)) = self.view {
            out.extend_from_slice(&from.to_le_bytes());
            out.extend_from_slice(&to.to_le_bytes());
        }
        if let Some(name) = &self.name {
            let name = name.as_bytes();
            let name = name.get(..255).unwrap_or(name);
            out.push(u8::try_from(name.len()).unwrap_or(0));
            out.extend_from_slice(name);
        }
        out.extend_from_slice(&self.here);
    }

    fn decode(bytes: &[u8]) -> Option<Moment> {
        fn four<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8; 4]> {
            let (head, tail) = rest.split_first_chunk::<4>()?;
            *rest = tail;
            Some(head)
        }
        fn eight(rest: &mut &[u8]) -> Option<u64> {
            let (head, tail) = rest.split_first_chunk::<8>()?;
            *rest = tail;
            Some(u64::from_le_bytes(*head))
        }
        let mut rest = bytes;
        let (count, lines) = (eight(&mut rest)?, eight(&mut rest)?);
        let (people, chain) = (eight(&mut rest)?, eight(&mut rest)?);
        let (flags, tail) = rest.split_first()?;
        rest = tail;
        let on = |bit: u8| flags & (1 << bit) != 0;
        let pointer = match on(1) {
            true => Some((i32::from_le_bytes(*four(&mut rest)?), i32::from_le_bytes(*four(&mut rest)?))),
            false => None,
        };
        let view = match on(2) {
            true => Some((u32::from_le_bytes(*four(&mut rest)?), u32::from_le_bytes(*four(&mut rest)?))),
            false => None,
        };
        let name = match on(3) {
            true => {
                let (len, tail) = rest.split_first()?;
                let (name, tail) = tail.split_at_checked(usize::from(*len))?;
                rest = tail;
                Some(std::str::from_utf8(name).ok()?.to_string())
            }
            false => None,
        };
        (*flags < 16).then_some(())?;
        Some(Moment { count, lines, people, chain, typing: on(0), pointer, view, name, here: rest.to_vec() })
    }
}

/// What a sealed message holds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Inner {
    Moment(Moment),
    /// A message of azlin-doc-sync: steps, or a question for steps.
    Step(Vec<u8>),
}

impl Inner {
    pub(crate) fn encode(&self) -> Vec<u8> {
        match self {
            Inner::Moment(moment) => {
                let mut out = vec![1];
                moment.encode(&mut out);
                out
            }
            Inner::Step(bytes) => [&[2][..], bytes].concat(),
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Inner> {
        match bytes.split_first()? {
            (1, rest) => Moment::decode(rest).map(Inner::Moment),
            (2, rest) => Some(Inner::Step(rest.to_vec())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_comes_back_as_it_was_and_a_cut_one_is_none() {
        let doc = [7; 16];
        for frame in [Frame::Hello(b"who"), Frame::Sealed(b""), Frame::Question(9, b"q"), Frame::Answer(u32::MAX, b"a"), Frame::Over] {
            let bytes = frame.encode(&doc);
            assert_eq!(decode(&bytes), Some((doc, frame)));
        }
        assert_eq!(decode(&Frame::Question(9, b"").encode(&doc)[..HEAD + 3]), None);
        assert_eq!(decode(&[KIND, VERSION]), None);
        let moment = Moment {
            count: 3,
            lines: 4,
            people: 5,
            chain: 6,
            typing: true,
            pointer: Some((-1, 7)),
            view: Some((0, 40)),
            name: Some("Zoë".into()),
            here: vec![1, 2, 3],
        };
        let bytes = Inner::Moment(moment.clone()).encode();
        assert_eq!(Inner::decode(&bytes), Some(Inner::Moment(moment)));
        for cut in 0..bytes.len() - 3 {
            assert!(!matches!(Inner::decode(&bytes[..cut]), Some(Inner::Moment(m)) if m.name.is_some()), "{cut}");
        }
    }
}
