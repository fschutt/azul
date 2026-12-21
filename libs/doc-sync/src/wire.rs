//! The bytes of lines and snapshots: varints, and each session and each name written once.
//!
//! The reader is given bytes of other people. It never reserves more than the bytes that are there could
//! fill, and every failure is a [`Bad`].

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    id::{Actor, Id, Person},
    op::Name,
};

/// Why bytes are not what they should be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// They end too early, or go on after the end.
    Length,
    /// A kind this version does not know.
    Unknown(u64),
    /// A value outside its bounds, or two that do not fit each other.
    Form,
}

/// The largest number an id or a length may have: sums of a few of them do not overflow.
pub(crate) const MAX_N: u64 = 1 << 52;
/// The longest name of a field, a place or an attribute, in bytes.
pub(crate) const NAME_MAX: usize = 64;

#[derive(Default)]
pub(crate) struct Writer {
    out: Vec<u8>,
    actors: BTreeMap<Actor, (u64, u64)>,
    names: BTreeMap<Name, u64>,
}

impl Writer {
    pub(crate) fn new() -> Writer {
        Writer::default()
    }

    pub(crate) fn done(self) -> Vec<u8> {
        self.out
    }

    pub(crate) fn num(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.out.push((n & 0x7f) as u8 | 0x80);
            n >>= 7;
        }
        self.out.push((n & 0x7f) as u8);
    }

    pub(crate) fn size(&mut self, n: usize) {
        self.num(n as u64);
    }

    pub(crate) fn signed(&mut self, n: i64) {
        self.num(((n << 1) ^ (n >> 63)) as u64);
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        self.size(bytes.len());
        self.raw(bytes);
    }

    fn actor_at(&mut self, actor: Actor) -> u64 {
        let new = self.actors.len() as u64;
        let (at, _) = *self.actors.entry(actor).or_insert((new, 0));
        self.num(at);
        if at == new {
            self.raw(&actor.person.0);
            self.raw(&actor.session.to_le_bytes());
        }
        at
    }

    pub(crate) fn actor(&mut self, actor: Actor) {
        self.actor_at(actor);
    }

    /// An id: its session, and its number as the step from the session's last one.
    pub(crate) fn id(&mut self, id: Id) {
        self.actor_at(id.actor);
        let last = self.actors.get(&id.actor).map_or(0, |a| a.1);
        self.signed(id.n as i64 - last as i64);
        if let Some(a) = self.actors.get_mut(&id.actor) {
            a.1 = id.n;
        }
    }

    pub(crate) fn name(&mut self, name: &Name) {
        let new = self.names.len() as u64;
        let at = *self.names.entry(name.clone()).or_insert(new);
        self.num(at);
        if at == new {
            self.bytes(name.as_bytes());
        }
    }
}

pub(crate) struct Reader<'a> {
    left: &'a [u8],
    actors: Vec<(Actor, u64)>,
    names: Vec<Name>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { left: bytes, actors: Vec::new(), names: Vec::new() }
    }

    pub(crate) fn left(&self) -> usize {
        self.left.len()
    }

    pub(crate) fn end(&self) -> Result<(), Bad> {
        if self.left.is_empty() { Ok(()) } else { Err(Bad::Length) }
    }

    pub(crate) fn raw(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        let (head, tail) = self.left.split_at_checked(n).ok_or(Bad::Length)?;
        self.left = tail;
        Ok(head)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, Bad> {
        self.raw(1)?.first().copied().ok_or(Bad::Length)
    }

    pub(crate) fn num(&mut self) -> Result<u64, Bad> {
        let mut n = 0u64;
        for shift in 0..10u32 {
            let b = self.byte()?;
            if shift == 9 && b > 1 {
                return Err(Bad::Form);
            }
            n |= u64::from(b & 0x7f) << (shift * 7);
            if b < 0x80 {
                return Ok(n);
            }
        }
        Err(Bad::Form)
    }

    /// A number up to [`MAX_N`].
    pub(crate) fn small(&mut self) -> Result<u64, Bad> {
        let n = self.num()?;
        if n <= MAX_N { Ok(n) } else { Err(Bad::Form) }
    }

    /// How many things follow. Each takes a byte at least, so there cannot be more than bytes left.
    pub(crate) fn count(&mut self) -> Result<usize, Bad> {
        let n = usize::try_from(self.num()?).map_err(|_| Bad::Form)?;
        if n <= self.left.len() { Ok(n) } else { Err(Bad::Length) }
    }

    pub(crate) fn signed(&mut self) -> Result<i64, Bad> {
        let n = self.num()?;
        Ok((n >> 1) as i64 ^ -((n & 1) as i64))
    }

    pub(crate) fn bytes(&mut self) -> Result<&'a [u8], Bad> {
        let n = self.count()?;
        self.raw(n)
    }

    pub(crate) fn text(&mut self) -> Result<&'a str, Bad> {
        std::str::from_utf8(self.bytes()?).map_err(|_| Bad::Form)
    }

    fn actor_at(&mut self) -> Result<usize, Bad> {
        let at = usize::try_from(self.num()?).map_err(|_| Bad::Form)?;
        if at == self.actors.len() {
            let person = Person(self.raw(16)?.try_into().map_err(|_| Bad::Length)?);
            let session = u64::from_le_bytes(self.raw(8)?.try_into().map_err(|_| Bad::Length)?);
            self.actors.push((Actor { person, session }, 0));
        }
        if at < self.actors.len() { Ok(at) } else { Err(Bad::Form) }
    }

    pub(crate) fn actor(&mut self) -> Result<Actor, Bad> {
        let at = self.actor_at()?;
        self.actors.get(at).map(|a| a.0).ok_or(Bad::Form)
    }

    pub(crate) fn id(&mut self) -> Result<Id, Bad> {
        let at = self.actor_at()?;
        let step = self.signed()?;
        let slot = self.actors.get_mut(at).ok_or(Bad::Form)?;
        let n = slot.1.checked_add_signed(step).filter(|n| *n <= MAX_N).ok_or(Bad::Form)?;
        slot.1 = n;
        Ok(Id { actor: slot.0, n })
    }

    pub(crate) fn name(&mut self) -> Result<Name, Bad> {
        let at = usize::try_from(self.num()?).map_err(|_| Bad::Form)?;
        if at == self.names.len() {
            let name = self.text()?;
            if name.is_empty() || name.len() > NAME_MAX {
                return Err(Bad::Form);
            }
            self.names.push(Arc::from(name));
        }
        self.names.get(at).cloned().ok_or(Bad::Form)
    }
}
