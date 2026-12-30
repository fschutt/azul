//! Reading and writing a header: the traits, and the macros that make a struct, its keys and its limits out of one list.
//!
//! A header is a map of deterministic CBOR (RFC 8949, section 4.2) with numbers as keys. What is read here has exactly one spelling: a reader
//! writes again what it understood and compares, so `encode(decode(x)) == x` holds for every `x` that is accepted.

use azlin_cbor::{IntMapBuilder, Limits, Value};

use crate::{
    bad::{Bad, NotWritten},
    scan,
    shape::{most_items_of, most_of, Field, Kind, MAX_DEPTH},
};

/// A type that a field of a header can have.
pub trait Worth: Sized {
    const KIND: Kind;

    fn to_value(&self) -> Value;

    /// The value under `field`. What [`Worth::KIND`] says was checked before; what a kind cannot say is checked here.
    ///
    /// # Errors
    ///
    /// The value is none of this type.
    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad>;
}

/// The header of a question or of an answer, or a body that is written in the same way.
pub trait Header: Sized {
    const NAME: &'static str;
    const FIELDS: &'static [Field];

    /// The most bytes that it can have. Whoever reads one compares the length with this first and takes memory afterwards.
    const MOST: u64 = most_of(Self::FIELDS);

    #[doc(hidden)]
    fn fill(&self, map: IntMapBuilder) -> IntMapBuilder;

    #[doc(hidden)]
    fn from_map(map: &Entries<'_>) -> Result<Self, Bad>;

    /// # Errors
    ///
    /// A value is over the limit of its field, so every reader would refuse it. Example: a time after the year 9999, whose type comes out of another
    /// crate and does not know this limit.
    fn encode(&self) -> Result<Vec<u8>, NotWritten> {
        let value = self.fill(IntMapBuilder::new()).build()?;
        let bytes = azlin_cbor::encode(&value, &limits::<Self>())?;
        scan::check(&bytes, Self::FIELDS)?;
        Ok(bytes)
    }

    /// # Errors
    ///
    /// Bytes that are not this header in its one spelling.
    fn decode(bytes: &[u8]) -> Result<Self, Bad> {
        let length = bytes.len() as u64;
        if length > Self::MOST {
            return Err(Bad::TooLong {
                bytes: length,
                most: Self::MOST,
            });
        }
        scan::check(bytes, Self::FIELDS)?;
        let value = azlin_cbor::decode(bytes, &limits::<Self>())?;
        let read = Self::from_map(&Entries::of(&value, Self::NAME)?)?;
        match read.encode() {
            Ok(again) if again == bytes => Ok(read),
            Ok(_) | Err(_) => Err(Bad::Spelling),
        }
    }
}

/// The limits of the codec for one header, all of them out of its shape.
fn limits<H: Header>() -> Limits {
    let bytes = u32::try_from(H::MOST).unwrap_or(u32::MAX);
    let items = u32::try_from(most_items_of(H::FIELDS)).unwrap_or(u32::MAX);
    Limits {
        max_input: bytes,
        max_depth: MAX_DEPTH,
        max_items: items,
        max_total_items: items,
        max_text: bytes,
    }
}

/// The entries of a map that is being read.
#[doc(hidden)]
#[derive(Debug)]
pub struct Entries<'a>(&'a azlin_cbor::Map);

impl<'a> Entries<'a> {
    pub fn of(value: &'a Value, field: &'static str) -> Result<Entries<'a>, Bad> {
        value.as_map().map(Entries).ok_or(Bad::OtherKind { field })
    }

    pub fn must<T: Worth>(&self, key: u64, field: &'static str) -> Result<T, Bad> {
        self.may(key, field)?.ok_or(Bad::Missing { field })
    }

    pub fn may<T: Worth>(&self, key: u64, field: &'static str) -> Result<Option<T>, Bad> {
        self.0
            .get(&Value::Uint(key))
            .map(|value| T::from_value(value, field))
            .transpose()
    }
}

/// The parts of a case that is being read, in their order.
#[doc(hidden)]
#[derive(Debug)]
pub struct Parts<'a>(std::slice::Iter<'a, Value>);

impl<'a> Parts<'a> {
    /// The number of the case, and what follows it.
    pub fn of(value: &'a Value, field: &'static str) -> Result<(u64, Parts<'a>), Bad> {
        let (number, parts) = value
            .as_array()
            .and_then(|array| array.split_first())
            .ok_or(Bad::OtherKind { field })?;
        Ok((
            number.as_uint().ok_or(Bad::OtherKind { field })?,
            Parts(parts.iter()),
        ))
    }

    pub fn take<T: Worth>(&mut self, field: &'static str) -> Result<T, Bad> {
        T::from_value(self.0.next().ok_or(Bad::Missing { field })?, field)
    }

    pub fn end(mut self, field: &'static str) -> Result<(), Bad> {
        match self.0.next() {
            None => Ok(()),
            Some(_) => Err(Bad::OtherKind { field }),
        }
    }
}

/// Makes a struct that is a header. `must` is a field that has to be there, `may` one that can be left out (an `Option`).
///
/// ```text
/// header! {
///     /// Ends an upload.
///     PackCancel {
///         /// Which one.
///         1 must upload: UploadId,
///     }
/// }
/// ```
macro_rules! header {
    ($(#[$about:meta])* $name:ident { $($(#[$note:meta])* $key:literal $need:ident $field:ident: $type:ty,)* }) => {
        $(#[$about])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name {
            $($(#[$note])* pub $field: header!(@type $need $type),)*
        }

        impl $crate::head::Header for $name {
            const NAME: &'static str = stringify!($name);
            const FIELDS: &'static [$crate::shape::Field] = &[$($crate::shape::Field {
                key: $key,
                name: stringify!($field),
                need: header!(@need $need),
                kind: <$type as $crate::head::Worth>::KIND,
            },)*];

            fn fill(&self, map: azlin_cbor::IntMapBuilder) -> azlin_cbor::IntMapBuilder {
                $(let map = header!(@put $need map, $key, &self.$field);)*
                map
            }

            #[allow(unused_variables, reason = "a header without fields reads nothing")]
            fn from_map(map: &$crate::head::Entries<'_>) -> Result<Self, $crate::bad::Bad> {
                Ok($name { $($field: map.$need($key, stringify!($field))?,)* })
            }
        }

        const _: () = assert!(
            $crate::shape::is_sound(<$name as $crate::head::Header>::FIELDS),
            "a key or a number stands twice or does not rise, or the header is nested too deeply"
        );

        impl $crate::head::Worth for $name {
            const KIND: $crate::shape::Kind = $crate::shape::Kind::Group(<$name as $crate::head::Header>::FIELDS);

            fn to_value(&self) -> azlin_cbor::Value {
                let entries = $crate::head::Header::fill(self, azlin_cbor::IntMapBuilder::new()).build();
                // Two fields with one key do not compile (`is_sound`), and nothing else can fail here.
                entries.unwrap_or(azlin_cbor::Value::Null)
            }

            fn from_value(value: &azlin_cbor::Value, field: &'static str) -> Result<Self, $crate::bad::Bad> {
                <$name as $crate::head::Header>::from_map(&$crate::head::Entries::of(value, field)?)
            }
        }
    };
    (@type must $type:ty) => { $type };
    (@type may $type:ty) => { Option<$type> };
    (@need must) => { $crate::shape::Need::Must };
    (@need may) => { $crate::shape::Need::May };
    (@put must $map:ident, $key:literal, $value:expr) => { $map.put($key, $crate::head::Worth::to_value($value)) };
    (@put may $map:ident, $key:literal, $value:expr) => {
        match $value {
            Some(value) => $map.put($key, $crate::head::Worth::to_value(value)),
            None => $map,
        }
    };
}

/// Makes an enum whose cases have parts. It is written as an array: the number of the case, then the parts.
macro_rules! choice {
    ($(#[$about:meta])* $name:ident {
        $($(#[$note:meta])* $number:literal $case:ident $({ $($part:ident: $type:ty),+ $(,)? })?,)+
    }) => {
        $(#[$about])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum $name {
            $($(#[$note])* $case $({ $($part: $type,)+ })?,)+
        }

        impl $name {
            /// The number of the case, as a message has it.
            #[must_use]
            pub const fn number(&self) -> u64 {
                match self {
                    $($name::$case { .. } => $number,)+
                }
            }
        }

        impl $crate::head::Worth for $name {
            const KIND: $crate::shape::Kind = $crate::shape::Kind::Choice(&[$($crate::shape::Case {
                number: $number,
                name: stringify!($case),
                parts: &[$($($crate::shape::Part {
                    name: stringify!($part),
                    kind: <$type as $crate::head::Worth>::KIND,
                },)+)?],
            },)+]);

            fn to_value(&self) -> azlin_cbor::Value {
                match self {
                    $($name::$case $({ $($part),+ })? => azlin_cbor::Value::Array(vec![
                        azlin_cbor::Value::Uint($number),
                        $($($crate::head::Worth::to_value($part),)+)?
                    ]),)+
                }
            }

            fn from_value(value: &azlin_cbor::Value, field: &'static str) -> Result<Self, $crate::bad::Bad> {
                #[allow(unused_mut, reason = "a choice whose cases have no parts takes none")]
                let (number, mut parts) = $crate::head::Parts::of(value, field)?;
                let read = match number {
                    $($number => $name::$case $({ $($part: parts.take(stringify!($part))?,)+ })?,)+
                    _ => return Err($crate::bad::Bad::UnknownWord { field }),
                };
                parts.end(field)?;
                Ok(read)
            }
        }
    };
}

/// Makes an enum of plain words. It is written as the number of the word.
macro_rules! words {
    ($(#[$about:meta])* $name:ident { $($(#[$note:meta])* $number:literal $word:ident,)+ }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$note])* $word,)+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$word,)+];
        }

        impl $crate::head::Worth for $name {
            const KIND: $crate::shape::Kind = $crate::shape::Kind::Word(&[$(($number, stringify!($word)),)+]);

            fn to_value(&self) -> azlin_cbor::Value {
                azlin_cbor::Value::Uint(match self {
                    $($name::$word => $number,)+
                })
            }

            fn from_value(value: &azlin_cbor::Value, field: &'static str) -> Result<Self, $crate::bad::Bad> {
                match value.as_uint() {
                    $(Some($number) => Ok($name::$word),)+
                    Some(_) => Err($crate::bad::Bad::UnknownWord { field }),
                    None => Err($crate::bad::Bad::OtherKind { field }),
                }
            }
        }
    };
}

/// The shape of a struct that another crate has: its fields, which all have to be there.
macro_rules! group {
    ($($key:literal $field:ident: $type:ty,)+) => {
        $crate::shape::Kind::Group(&[$($crate::shape::Field {
            key: $key,
            name: stringify!($field),
            need: $crate::shape::Need::Must,
            kind: <$type as $crate::head::Worth>::KIND,
        },)+])
    };
}

/// The shape of an enum that another crate has.
macro_rules! cases {
    ($($number:literal $case:ident { $($part:ident: $type:ty),+ $(,)? },)+) => {
        $crate::shape::Kind::Choice(&[$($crate::shape::Case {
            number: $number,
            name: stringify!($case),
            parts: &[$($crate::shape::Part {
                name: stringify!($part),
                kind: <$type as $crate::head::Worth>::KIND,
            },)+],
        },)+])
    };
}

/// Makes a header out of a type that another crate has, so there is one type and not two. Behind each field stands how its value comes out of the type,
/// and at the end how the type is made of the fields. What is over a limit comes out as it is, and [`Header::encode`] refuses it.
///
/// ```text
/// foreign_header! {
///     "TimeAnswer" for TimeAnswer as time {
///         1 place: TreePlace = Value::Uint(time.place.0),
///     } => TimeAnswer { place: LeafIndex(place.get()) }
/// }
/// ```
macro_rules! foreign_header {
    ($(#[$about:meta])* $name:literal for $foreign:ty as $value:ident {
        $($key:literal $field:ident: $type:ty = $out:expr,)+
    } => $made:expr) => {
        $(#[$about])*
        impl $crate::head::Header for $foreign {
            const NAME: &'static str = $name;
            const FIELDS: &'static [$crate::shape::Field] = &[$($crate::shape::Field {
                key: $key,
                name: stringify!($field),
                need: $crate::shape::Need::Must,
                kind: <$type as $crate::head::Worth>::KIND,
            },)+];

            fn fill(&self, map: azlin_cbor::IntMapBuilder) -> azlin_cbor::IntMapBuilder {
                let $value = self;
                $(let map = map.put($key, $out);)+
                map
            }

            fn from_map(map: &$crate::head::Entries<'_>) -> Result<Self, $crate::bad::Bad> {
                $(let $field: $type = map.must($key, stringify!($field))?;)+
                Ok($made)
            }
        }

        const _: () = assert!(
            $crate::shape::is_sound(<$foreign as $crate::head::Header>::FIELDS),
            "a key or a number stands twice or does not rise, or the header is nested too deeply"
        );

        impl $crate::head::Worth for $foreign {
            const KIND: $crate::shape::Kind = $crate::shape::Kind::Group(<$foreign as $crate::head::Header>::FIELDS);

            fn to_value(&self) -> azlin_cbor::Value {
                let entries = $crate::head::Header::fill(self, azlin_cbor::IntMapBuilder::new()).build();
                entries.unwrap_or(azlin_cbor::Value::Null)
            }

            fn from_value(value: &azlin_cbor::Value, field: &'static str) -> Result<Self, $crate::bad::Bad> {
                <$foreign as $crate::head::Header>::from_map(&$crate::head::Entries::of(value, field)?)
            }
        }
    };
}
