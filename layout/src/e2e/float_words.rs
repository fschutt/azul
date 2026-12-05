//! NaN and infinity in e2e JSON.
//!
//! JSON has no way to write a NaN or an infinity, so a scenario could not hand
//! one to the engine, and one the engine produced read back as `null`, the same
//! as a value that is not there. Here a float is spelled as a word instead:
//! an op takes the strings "NaN", "inf", "+inf", "-inf", "infinity" and
//! "-infinity" (any case) wherever it takes a number, and a response writes a
//! non-finite float as "NaN", "inf" or "-inf".

use serde::ser::{self, Serialize};
use serde_json::{Map, Value};

/// What a float field takes, for the error a wrong value gets.
pub(crate) const FLOAT_EXPECTED: &str = "a number, \"NaN\", \"inf\" or \"-inf\"";

/// The float a word names, `None` for any other text.
pub(crate) fn parse_float_word(word: &str) -> Option<f64> {
    match word.to_ascii_lowercase().as_str() {
        "nan" => Some(f64::NAN),
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        // a number written as a string ("1e30") is still that number
        other => other.trim().parse::<f64>().ok(),
    }
}

/// A JSON number or a float word as a float; `None` for anything else.
pub(crate) fn float_from_json(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parse_float_word(s),
        _ => None,
    }
}

/// The word a non-finite float is written as; `None` when it is finite.
fn non_finite_word(f: f64) -> Option<&'static str> {
    if f.is_nan() {
        Some("NaN")
    } else if f == f64::INFINITY {
        Some("inf")
    } else if f == f64::NEG_INFINITY {
        Some("-inf")
    } else {
        None
    }
}

/// An f32 as JSON: the number when finite, otherwise its word.
pub(crate) fn f32_json(f: f32) -> Value {
    non_finite_word(f64::from(f)).map_or_else(|| Value::from(f), Value::from)
}

/// An f64 as JSON: the number when finite, otherwise its word.
pub(crate) fn f64_json(f: f64) -> Value {
    non_finite_word(f).map_or_else(|| Value::from(f), Value::from)
}

/// `deserialize_with` helpers for the float fields of a serde-derived op.
/// The text of a wrong string is quoted the way Rust's `{:?}` quotes it, so
/// the op parser can find which field held it.
#[cfg(feature = "std")]
pub(crate) mod de {
    use core::fmt;

    use serde::de::{self, Deserializer, Visitor};

    use super::{parse_float_word, FLOAT_EXPECTED};

    struct FloatVisitor;

    impl Visitor<'_> for FloatVisitor {
        type Value = f64;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(FLOAT_EXPECTED)
        }

        fn visit_f64<E: de::Error>(self, v: f64) -> Result<f64, E> {
            Ok(v)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<f64, E> {
            Ok(v as f64)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<f64, E> {
            Ok(v as f64)
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<f64, E> {
            parse_float_word(v)
                .ok_or_else(|| E::custom(format!("{v:?} is not a float: write {FLOAT_EXPECTED}")))
        }
    }

    struct OptionFloatVisitor;

    impl<'de> Visitor<'de> for OptionFloatVisitor {
        type Value = Option<f64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "null or {FLOAT_EXPECTED}")
        }

        fn visit_none<E: de::Error>(self) -> Result<Option<f64>, E> {
            Ok(None)
        }

        // A buffered op (an internally tagged enum) hands a JSON null over as
        // a unit, not as a none.
        fn visit_unit<E: de::Error>(self) -> Result<Option<f64>, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Option<f64>, D::Error> {
            d.deserialize_any(FloatVisitor).map(Some)
        }
    }

    /// An `f32` field that also takes the float words.
    pub(crate) fn f32<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
        d.deserialize_any(FloatVisitor).map(|v| v as f32)
    }

    /// An `Option<f32>` field (with `#[serde(default)]`) that also takes the
    /// float words.
    pub(crate) fn opt_f32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
        d.deserialize_option(OptionFloatVisitor).map(|v| v.map(|v| v as f32))
    }
}

/// A value as JSON, the way `serde_json::to_value` makes it, except that a
/// non-finite float becomes its word rather than `null`.
///
/// `serde_json` turns a NaN into `null` inside its own serializer, before any
/// hook could see it, so this is a serializer of its own: it builds the same
/// `Value` tree and only writes floats differently.
pub(crate) fn to_json_value<T: Serialize + ?Sized>(value: &T) -> Result<Value, serde_json::Error> {
    value.serialize(WordSerializer)
}

struct WordSerializer;

/// A sequence, tuple or tuple variant being built; a variant wraps the array
/// in `{variant: [...]}`, as `serde_json` does.
struct SeqOut {
    items: Vec<Value>,
    variant: Option<&'static str>,
}

impl SeqOut {
    fn finish(self) -> Value {
        let array = Value::Array(self.items);
        match self.variant {
            Some(name) => {
                let mut map = Map::new();
                map.insert(name.to_string(), array);
                Value::Object(map)
            }
            None => array,
        }
    }
}

/// A map, struct or struct variant being built; a variant wraps the object
/// in `{variant: {...}}`, as `serde_json` does.
struct MapOut {
    map: Map<String, Value>,
    key: Option<String>,
    variant: Option<&'static str>,
}

impl MapOut {
    fn new(variant: Option<&'static str>) -> Self {
        Self { map: Map::new(), key: None, variant }
    }

    fn finish(self) -> Value {
        let object = Value::Object(self.map);
        match self.variant {
            Some(name) => {
                let mut map = Map::new();
                map.insert(name.to_string(), object);
                Value::Object(map)
            }
            None => object,
        }
    }
}

impl ser::Serializer for WordSerializer {
    type Ok = Value;
    type Error = serde_json::Error;
    type SerializeSeq = SeqOut;
    type SerializeTuple = SeqOut;
    type SerializeTupleStruct = SeqOut;
    type SerializeTupleVariant = SeqOut;
    type SerializeMap = MapOut;
    type SerializeStruct = MapOut;
    type SerializeStructVariant = MapOut;

    fn serialize_bool(self, v: bool) -> Result<Value, Self::Error> {
        Ok(Value::Bool(v))
    }
    fn serialize_i8(self, v: i8) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_i16(self, v: i16) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_i32(self, v: i32) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_i64(self, v: i64) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_i128(self, v: i128) -> Result<Value, Self::Error> {
        ser::Serializer::serialize_i128(serde_json::value::Serializer, v)
    }
    fn serialize_u8(self, v: u8) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_u16(self, v: u16) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_u32(self, v: u32) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_u64(self, v: u64) -> Result<Value, Self::Error> {
        Ok(Value::from(v))
    }
    fn serialize_u128(self, v: u128) -> Result<Value, Self::Error> {
        ser::Serializer::serialize_u128(serde_json::value::Serializer, v)
    }
    fn serialize_f32(self, v: f32) -> Result<Value, Self::Error> {
        Ok(f32_json(v))
    }
    fn serialize_f64(self, v: f64) -> Result<Value, Self::Error> {
        Ok(f64_json(v))
    }
    fn serialize_char(self, v: char) -> Result<Value, Self::Error> {
        Ok(Value::String(v.to_string()))
    }
    fn serialize_str(self, v: &str) -> Result<Value, Self::Error> {
        Ok(Value::String(v.to_string()))
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Value, Self::Error> {
        Ok(Value::Array(v.iter().map(|b| Value::from(*b)).collect()))
    }
    fn serialize_none(self) -> Result<Value, Self::Error> {
        Ok(Value::Null)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Value, Self::Error> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<Value, Self::Error> {
        Ok(Value::Null)
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<Value, Self::Error> {
        Ok(Value::Null)
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<Value, Self::Error> {
        Ok(Value::String(variant.to_string()))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Value, Self::Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Value, Self::Error> {
        let mut map = Map::new();
        map.insert(variant.to_string(), value.serialize(Self)?);
        Ok(Value::Object(map))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<SeqOut, Self::Error> {
        Ok(SeqOut { items: Vec::with_capacity(len.unwrap_or(0)), variant: None })
    }
    fn serialize_tuple(self, len: usize) -> Result<SeqOut, Self::Error> {
        ser::Serializer::serialize_seq(self, Some(len))
    }
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<SeqOut, Self::Error> {
        ser::Serializer::serialize_seq(self, Some(len))
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<SeqOut, Self::Error> {
        Ok(SeqOut { items: Vec::with_capacity(len), variant: Some(variant) })
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<MapOut, Self::Error> {
        Ok(MapOut::new(None))
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<MapOut, Self::Error> {
        Ok(MapOut::new(None))
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<MapOut, Self::Error> {
        Ok(MapOut::new(Some(variant)))
    }
}

impl ser::SerializeSeq for SeqOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.items.push(value.serialize(WordSerializer)?);
        Ok(())
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeTuple for SeqOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeTupleStruct for SeqOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeTupleVariant for SeqOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeMap for MapOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        // serde_json writes number and bool keys as their text; a float key
        // that is not finite becomes its word here, which is still a string.
        self.key = Some(match key.serialize(WordSerializer)? {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            other => {
                return Err(<serde_json::Error as ser::Error>::custom(format!(
                    "a map key must be a string, got {other}"
                )))
            }
        });
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key = self.key.take().ok_or_else(|| {
            <serde_json::Error as ser::Error>::custom("a map value came without its key")
        })?;
        self.map.insert(key, value.serialize(WordSerializer)?);
        Ok(())
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeStruct for MapOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.map.insert(key.to_string(), value.serialize(WordSerializer)?);
        Ok(())
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}

impl ser::SerializeStructVariant for MapOut {
    type Ok = Value;
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        ser::SerializeStruct::serialize_field(self, key, value)
    }
    fn end(self) -> Result<Value, Self::Error> {
        Ok(self.finish())
    }
}
