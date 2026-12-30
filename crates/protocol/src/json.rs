use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

/// Decode a bounded protocol value with unambiguous names at every level.
/// The caller enforces its byte limit before parsing. Depth is limited to 32.
pub fn strict_json(bytes: &[u8]) -> serde_json::Result<Value> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = Strict(0).deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

// serde_json::Value alone has last-key-wins semantics. A pin must never
// be computed over one interpretation of an ambiguous schema.
#[derive(Clone, Copy)]
struct Strict(u8);

impl Strict {
    fn child<E: de::Error>(self) -> Result<Self, E> {
        // Count containers as we enter them. Empty arrays and maps have no
        // elements whose deserialization could otherwise enforce the limit.
        if self.0 >= 32 {
            return Err(E::custom("excessive nesting"));
        }
        Ok(Self(self.0 + 1))
    }
}

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an unambiguous JSON value")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let child = self.child()?;
        let mut result = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if result.contains_key(&key) {
                return Err(de::Error::custom("duplicate field"));
            }
            result.insert(key, map.next_value_seed(child)?);
        }
        Ok(Value::Object(result))
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let child = self.child()?;
        let mut result = Vec::new();
        while let Some(value) = seq.next_element_seed(child)? {
            result.push(value);
        }
        Ok(Value::Array(result))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("invalid number"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}
