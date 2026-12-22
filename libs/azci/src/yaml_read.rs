//! The read of a YAML file of a workflow or an action, with a budget of nodes.
//!
//! serde_yaml expands every alias into its own copy while it builds a value, and it limits the number of jumps and the depth but
//! leaves the size of what a jump copies open: an anchor on a list of 100,000 scalars and 40,000 aliases to it (about 320 KB of text) stands
//! for four billion values. [`read`] counts the nodes that the text stands for, every use of an alias included, with a visitor that
//! keeps zero values, stops at [`MOST_NODES`] and then builds the value. A file that is over the budget is refused with that number.

use std::cell::Cell;

use serde::de::{DeserializeSeed, Deserializer, EnumAccess, Error, MapAccess, SeqAccess, VariantAccess, Visitor};
use serde_yaml::Value as Yaml;

/// A workflow or an action of this many nodes (scalars, lists and mappings, an alias counted at every use) is over any real file.
pub const MOST_NODES: usize = 200_000;

/// The visitor that counts: each value it meets is one node, and the walk ends with an error when the count passes `most`.
#[derive(Clone, Copy)]
struct Counter<'a> {
    seen: &'a Cell<usize>,
    most: usize,
}

impl Counter<'_> {
    fn take<E: Error>(&self) -> Result<(), E> {
        self.seen.set(self.seen.get() + 1);
        if self.seen.get() > self.most {
            return Err(E::custom("over the budget of nodes"));
        }
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Counter<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Counter<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("any YAML value")
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        self.take()
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        self.take()
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        self.take()
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        self.take()
    }

    fn visit_str<E: Error>(self, _: &str) -> Result<(), E> {
        self.take()
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.take()
    }

    fn visit_none<E: Error>(self) -> Result<(), E> {
        self.take()
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.take::<D::Error>()?;
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        self.take::<A::Error>()?;
        while seq.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.take::<A::Error>()?;
        while map.next_key_seed(self)?.is_some() {
            map.next_value_seed(self)?;
        }
        Ok(())
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<(), A::Error> {
        self.take::<A::Error>()?;
        let (_, variant) = data.variant_seed(self)?;
        variant.newtype_variant_seed(self)
    }
}

/// The nodes that `text` stands for, or the number `most + 1` when it stands for more. A text that is invalid YAML counts what was
/// read of it: the build of the value reports that error.
pub fn count_nodes(text: &str, most: usize) -> usize {
    let seen = Cell::new(0);
    let counter = Counter { seen: &seen, most };
    let _ = counter.deserialize(serde_yaml::Deserializer::from_str(text));
    seen.get()
}

/// Whether a text of the document holds a character that azci puts around the name of a secret (`ci_secrets.rs`): `"\\x01"` in a quoted text is
/// one, and whoever writes it would name any secret of the job.
fn holds_mark(yaml: &Yaml) -> bool {
    match yaml {
        Yaml::String(text) => crate::ci_secrets::holds_mark(text),
        Yaml::Sequence(items) => items.iter().any(holds_mark),
        Yaml::Mapping(map) => map.iter().any(|(name, value)| holds_mark(name) || holds_mark(value)),
        Yaml::Tagged(tagged) => holds_mark(&tagged.value),
        _ => false,
    }
}

/// Reads one YAML document: the nodes are counted first, and a text over [`MOST_NODES`] is refused with that number.
pub fn read(text: &str) -> Result<Yaml, String> {
    read_within(text, MOST_NODES)
}

/// [`read`] with the budget named.
pub fn read_within(text: &str, most: usize) -> Result<Yaml, String> {
    if count_nodes(text, most) > most {
        return Err(format!("the text stands for more than {most} YAML nodes, every use of an alias counted"));
    }
    let yaml = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    if holds_mark(&yaml) {
        return Err("a text in it holds the control character U+0001 or U+0002".to_string());
    }
    Ok(yaml)
}

#[cfg(test)]
#[path = "yaml_read_test.rs"]
mod tests;
