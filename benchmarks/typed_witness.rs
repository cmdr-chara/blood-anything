// Witness-driven tests for bodies that only run through hand-written trait
// implementations. The Rust side uses the crates' public entry points, or
// verbatim copies of private functions.
use serde_core::de::{self, Deserialize, Deserializer, IntoDeserializer, Visitor};
use serde_core::ser::{Error as _, Serialize, Serializer};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};

fn code(v: &Value) -> u64 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(s) => 3 + s.len() as u64,
        Value::Array(a) => 50 + a.len() as u64,
        Value::Object(_) => 90,
    }
}

struct Probe;
impl<'de> Visitor<'de> for Probe {
    type Value = u64;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a probe")
    }
    fn visit_none<E: de::Error>(self) -> Result<u64, E> {
        Ok(1000)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<u64, D::Error> {
        let v = Value::deserialize(d)?;
        if v == json!("refuse") {
            return Err(de::Error::custom("refused"));
        }
        Ok(2000 + code(&v))
    }
    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<u64, D::Error> {
        Ok(3000 + code(&Value::deserialize(d)?))
    }
    fn visit_enum<A: de::EnumAccess<'de>>(self, a: A) -> Result<u64, A::Error> {
        let (n, _) = a.variant_seed(Length)?;
        Ok(4000 + n)
    }
}
struct Length;
impl<'de> de::DeserializeSeed<'de> for Length {
    type Value = u64;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<u64, D::Error> {
        let s = String::deserialize(d)?;
        if s == "refuse" {
            return Err(de::Error::custom("refused"));
        }
        Ok(s.len() as u64)
    }
}

macro_rules! entry {
    ($name:ident, $d:ident => $call:expr) => {
        #[derive(PartialEq, Eq, Hash)]
        struct $name(u64);
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>($d: D) -> Result<Self, D::Error> {
                $call.map($name)
            }
        }
    };
}
entry!(Opt, d => d.deserialize_option(Probe));
entry!(New, d => d.deserialize_newtype_struct("New", Probe));
entry!(Enum, d => d.deserialize_enum("Enum", &[], Probe));

struct Item {
    text: &'static str,
    bad: bool,
}
impl Serialize for Item {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.bad {
            return Err(S::Error::custom("bad item"));
        }
        s.serialize_str(self.text)
    }
}
impl PartialEq for Item {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}
struct Wrap(Item);
impl Serialize for Wrap {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct("Wrap", &self.0)
    }
}
struct Keyed(Wrap);
impl Serialize for Keyed {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde_core::ser::SerializeMap;
        let mut m = s.serialize_map(Some(1))?;
        m.serialize_entry(&self.0, &true)?;
        m.end()
    }
}

struct Feed {
    left: u64,
    fail: u64,
}
impl<'de> de::SeqAccess<'de> for Feed {
    type Error = de::value::Error;
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        if self.left == self.fail {
            return Err(de::Error::custom("feed"));
        }
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(self.left.into_deserializer()).map(Some)
    }
}
struct Seq(Feed);
impl<'de> Deserializer<'de> for Seq {
    type Error = de::value::Error;
    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        v.visit_seq(self.0)
    }
    serde_core::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

struct SeqConsumeSeed;
impl<'de> de::DeserializeSeed<'de> for SeqConsumeSeed {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, _d: D) -> Result<(), D::Error> {
        Ok(())
    }
}
struct SeqFailSeed;
impl<'de> de::DeserializeSeed<'de> for SeqFailSeed {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, _d: D) -> Result<(), D::Error> {
        Err(de::Error::custom("seed failed"))
    }
}
#[derive(Clone, Copy)]
struct SeqProbe {
    mode: u8,
}
impl<'de> Visitor<'de> for SeqProbe {
    type Value = u64;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a sequence probe")
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<u64, A::Error> {
        let before = seq.size_hint().unwrap_or(99) as u64;
        match self.mode {
            0 => {
                let mut count = 0u64;
                while seq.next_element_seed(SeqConsumeSeed)?.is_some() {
                    count += 1;
                }
                let after = seq.size_hint().unwrap_or(99) as u64;
                Ok(100000 + before * 1000 + count * 100 + after)
            }
            1 => {
                let first = seq.next_element_seed(SeqConsumeSeed)?;
                let middle = seq.size_hint().unwrap_or(99) as u64;
                Ok(200000 + before * 1000 + if first.is_some() { 100 } else { 0 } + middle)
            }
            5 => {
                let first = seq.next_element_seed(SeqFailSeed);
                if matches!(first, Ok(None)) {
                    return Ok(500000 + before);
                }
                let mut rest = 0u64;
                while seq.next_element_seed(SeqConsumeSeed)?.is_some() {
                    rest += 1;
                }
                Ok(500000 + before * 1000 + 100 + rest)
            }
            6 => {
                if seq.next_element_seed(SeqConsumeSeed)?.is_some() {
                    Err(de::Error::custom("visitor stopped"))
                } else {
                    Ok(600000 + before)
                }
            }
            _ => unreachable!(),
        }
    }
}

const JSON: &str = r#"
fn probe_code(v: Value) -> u64 {
    match v { .Null => 0, .Bool { field0: _ } => 1, .Number { field0: _ } => 2, .String { field0: s } => 3 + s.len(), .Array { field0: a } => 50 + a.len(), .Object { field0: _ } => 90 }
}
fn probe_refusal() -> Error { error__Error_syntax(ErrorCode.Message { field0: "refused" }, 0, 0) }
fn probe_some(n: u64, refused: bool) -> std.Result<u64, Error> {
    if refused { return std.Result<u64, Error>.Err(probe_refusal()) }
    std.Result<u64, Error>.Ok(2000 + n)
}
fn probe_refused(v: Value) -> bool { match v { .String { field0: s } => s == "refuse", _ => false } }
fn witness_length(text: str) -> std.Result<u64, Error> {
    if text == "refuse" { return std.Result<u64, Error>.Err(probe_refusal()) }
    std.Result<u64, Error>.Ok(text.len())
}
fn witness_value_length(v: Value) -> std.Result<u64, Error> {
    match v { .String { field0: s } => witness_length(s), _ => std.Result<u64, Error>.Err(probe_refusal()) }
}
@derive(Copy)
pub struct WitnessLength { }
impl BaTrait_serde_de_DeserializeSeed<u64> for WitnessLength {
    fn deserialize_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<u64, Error> {
        witness_length(baCowStrRead(arg1.value))
    }
    fn deserialize_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<u64, Error> {
        witness_length(baCowStrRead(arg1.key))
    }
    fn deserialize_serde__de__value__StrDeserializer_____error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StrDeserializer<Error>) -> std.Result<u64, Error> {
        witness_length(arg1.value)
    }
    fn deserialize_serde__de__value__StringDeserializer_error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StringDeserializer<Error>) -> std.Result<u64, Error> {
        witness_length(arg1.value)
    }
    fn deserialize__value__Value(move arg0: Self, arg1: Value) -> std.Result<u64, Error> {
        witness_value_length(arg1)
    }
    fn deserialize_value__Value(move arg0: Self, move arg1: Value) -> std.Result<u64, Error> {
        witness_value_length(arg1)
    }
}
fn seq_probe_error(move text: str) -> Error { error__Error_syntax(ErrorCode.Message { field0: text }, 0, 0) }
@derive(Copy)
pub struct SeqConsumeSeed { }
impl BaTrait_serde_de_DeserializeSeed<()> for SeqConsumeSeed {
    fn deserialize__value__Value(move arg0: Self, arg1: Value) -> std.Result<(), Error> { .Ok(()) }
    fn deserialize_value__Value(move arg0: Self, move arg1: Value) -> std.Result<(), Error> { .Ok(()) }
    fn deserialize_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<(), Error> { .Ok(()) }
    fn deserialize_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<(), Error> { .Ok(()) }
    fn deserialize_serde__de__value__StrDeserializer_____error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StrDeserializer<Error>) -> std.Result<(), Error> { .Ok(()) }
    fn deserialize_serde__de__value__StringDeserializer_error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StringDeserializer<Error>) -> std.Result<(), Error> { .Ok(()) }
}
@derive(Copy)
pub struct SeqFailSeed { }
impl BaTrait_serde_de_DeserializeSeed<()> for SeqFailSeed {
    fn deserialize__value__Value(move arg0: Self, arg1: Value) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
    fn deserialize_value__Value(move arg0: Self, move arg1: Value) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
    fn deserialize_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
    fn deserialize_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
    fn deserialize_serde__de__value__StrDeserializer_____error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StrDeserializer<Error>) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
    fn deserialize_serde__de__value__StringDeserializer_error__Error_(move arg0: Self, move arg1: Ext_serde__de__value__StringDeserializer<Error>) -> std.Result<(), Error> { .Err(seq_probe_error("seed failed")) }
}
fn seq_consume_count_owned(mut seq: SeqDeserializer) -> std.Result<u64, Error> {
    let count = 0u64
    while true {
        match (try value__de__SeqDeserializer_next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(step) => match step { .Some(_) => { count += 1 }, .None => break },
            .Err(e) => return .Err(e.value)
        }
    }
    .Ok(count)
}
fn seq_consume_count_ref(mut seq: SeqRefDeserializer) -> std.Result<u64, Error> {
    let count = 0u64
    while true {
        match (try value__de__SeqRefDeserializer__de__next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(step) => match step { .Some(_) => { count += 1 }, .None => break },
            .Err(e) => return .Err(e.value)
        }
    }
    .Ok(count)
}
fn seq_probe_owned(mode: u8, mut seq: SeqDeserializer) -> std.Result<u64, Error> {
    let before = value__de__SeqDeserializer_size_hint(seq).unwrap_or(99)
    if mode == 0 {
        let count = match seq_consume_count_owned(mut seq) { .Ok(v) => v, .Err(e) => return .Err(e) }
        let after = value__de__SeqDeserializer_size_hint(seq).unwrap_or(99)
        return .Ok(100000 + before * 1000 + count * 100 + after)
    }
    if mode == 1 {
        let first = match (try value__de__SeqDeserializer_next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(v) => v,
            .Err(e) => return .Err(e.value)
        }
        let middle = value__de__SeqDeserializer_size_hint(seq).unwrap_or(99)
        return .Ok(200000 + before * 1000 + (match first { .Some(_) => 100, .None => 0 }) + middle)
    }
    if mode == 5 {
        let first = (try value__de__SeqDeserializer_next_element_seed<(), SeqFailSeed>(mut seq, SeqFailSeed { }))
        match first {
            .Ok(step) => match step { .Some(_) => (), .None => return .Ok(500000 + before) },
            .Err(_) => ()
        }
        let rest = match seq_consume_count_owned(mut seq) { .Ok(v) => v, .Err(e) => return .Err(e) }
        return .Ok(500000 + before * 1000 + 100 + rest)
    }
    if mode == 6 {
        let first = match (try value__de__SeqDeserializer_next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(v) => v,
            .Err(e) => return .Err(e.value)
        }
        match first {
            .Some(_) => return .Err(seq_probe_error("visitor stopped")),
            .None => return .Ok(600000 + before)
        }
    }
    .Err(seq_probe_error("bad probe mode"))
}
fn seq_probe_ref(mode: u8, mut seq: SeqRefDeserializer) -> std.Result<u64, Error> {
    let before = value__de__SeqRefDeserializer__de__size_hint(seq).unwrap_or(99)
    if mode == 0 {
        let count = match seq_consume_count_ref(mut seq) { .Ok(v) => v, .Err(e) => return .Err(e) }
        let after = value__de__SeqRefDeserializer__de__size_hint(seq).unwrap_or(99)
        return .Ok(100000 + before * 1000 + count * 100 + after)
    }
    if mode == 1 {
        let first = match (try value__de__SeqRefDeserializer__de__next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(v) => v,
            .Err(e) => return .Err(e.value)
        }
        let middle = value__de__SeqRefDeserializer__de__size_hint(seq).unwrap_or(99)
        return .Ok(200000 + before * 1000 + (match first { .Some(_) => 100, .None => 0 }) + middle)
    }
    if mode == 5 {
        let first = (try value__de__SeqRefDeserializer__de__next_element_seed<(), SeqFailSeed>(mut seq, SeqFailSeed { }))
        match first {
            .Ok(step) => match step { .Some(_) => (), .None => return .Ok(500000 + before) },
            .Err(_) => ()
        }
        let rest = match seq_consume_count_ref(mut seq) { .Ok(v) => v, .Err(e) => return .Err(e) }
        return .Ok(500000 + before * 1000 + 100 + rest)
    }
    if mode == 6 {
        let first = match (try value__de__SeqRefDeserializer__de__next_element_seed<(), SeqConsumeSeed>(mut seq, SeqConsumeSeed { })) {
            .Ok(v) => v,
            .Err(e) => return .Err(e.value)
        }
        match first {
            .Some(_) => return .Err(seq_probe_error("visitor stopped")),
            .None => return .Ok(600000 + before)
        }
    }
    .Err(seq_probe_error("bad probe mode"))
}
@derive(Copy)
pub struct SeqProbe { mode: u8 }
impl BaTrait_serde_de_Visitor<u64> for SeqProbe {
    fn expecting(arg0: Self) -> str { "a sequence probe" }
    fn visit_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<u64, Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a sequence probe")) }
    fn visit_borrowed_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<u64, Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a sequence probe")) }
    fn visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_(arg0: Self, arg1: Ext_serde__de__value__CowStrDeserializer<Error>) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected enum")) }
    fn visit_bool_error__Error(move arg0: Self, move arg1: bool) -> std.Result<u64, Error> { if arg1 { .Err(seq_probe_error("invalid type: boolean `true`, expected a sequence probe")) } else { .Err(seq_probe_error("invalid type: boolean `false`, expected a sequence probe")) } }
    fn visit_seq_value__de__SeqDeserializer(move arg0: Self, mut arg1: SeqDeserializer) -> std.Result<u64, Error> { seq_probe_owned(arg0.mode, mut arg1) }
    fn visit_seq_value__de__SeqRefDeserializer____(move arg0: Self, mut arg1: SeqRefDeserializer) -> std.Result<u64, Error> { seq_probe_ref(arg0.mode, mut arg1) }
    fn visit_map_value__de__MapDeserializer(move arg0: Self, mut arg1: MapDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected map")) }
    fn visit_map_value__de__MapRefDeserializer____(move arg0: Self, mut arg1: MapRefDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected map")) }
    fn visit_borrowed_str_error__Error(move arg0: Self, arg1: str) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected str")) }
    fn visit_str_error__Error(move arg0: Self, arg1: str) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected str")) }
    fn visit_f64_error__Error(move arg0: Self, move arg1: f64) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected f64")) }
    fn visit_i64_error__Error(move arg0: Self, move arg1: i64) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected i64")) }
    fn visit_i128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected i128")) }
    fn visit_u128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected u128")) }
    fn visit_string_error__Error(move arg0: Self, move arg1: str) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected string")) }
    fn visit_u64_error__Error(move arg0: Self, move arg1: u64) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected u64")) }
    fn visit_unit_error__Error(move arg0: Self) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected unit")) }
    fn visit_none_error__Error(move arg0: Self) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected none")) }
    fn visit_some__value__Value(move arg0: Self, arg1: Value) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected some")) }
    fn visit_some_value__Value(move arg0: Self, move arg1: Value) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected some")) }
    fn visit_some_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected some")) }
    fn visit_newtype_struct__value__Value(move arg0: Self, arg1: Value) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected newtype")) }
    fn visit_newtype_struct_value__Value(move arg0: Self, move arg1: Value) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected newtype")) }
    fn visit_newtype_struct_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected newtype")) }
    fn visit_enum_value__de__EnumDeserializer(move arg0: Self, move arg1: EnumDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected enum")) }
    fn visit_enum_value__de__EnumRefDeserializer____(move arg0: Self, move arg1: EnumRefDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected enum")) }
    fn visit_enum_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<u64, Error> { .Err(seq_probe_error("unexpected enum")) }
}
@derive(Copy)
pub struct WitnessProbe { }
impl BaTrait_serde_de_Visitor<u64> for WitnessProbe {
    fn expecting(arg0: Self) -> str { "a probe" }
    fn visit_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<u64, Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a probe")) }
    fn visit_borrowed_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<u64, Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a probe")) }
    fn visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_(arg0: Self, arg1: Ext_serde__de__value__CowStrDeserializer<Error>) -> std.Result<u64, Error> {
        .Ok(4000 + baCowStrRead(arg1.value).len())
    }
    fn visit_bool_error__Error(move arg0: Self, move arg1: bool) -> std.Result<u64, Error> { if arg1 { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: boolean `true`, expected a probe" }, 0, 0)) } else { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: boolean `false`, expected a probe" }, 0, 0)) } }
    fn visit_seq_value__de__SeqDeserializer(move arg0: Self, mut arg1: SeqDeserializer) -> std.Result<u64, Error> { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: sequence, expected a probe" }, 0, 0)) }
    fn visit_seq_value__de__SeqRefDeserializer____(move arg0: Self, mut arg1: SeqRefDeserializer) -> std.Result<u64, Error> { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: sequence, expected a probe" }, 0, 0)) }
    fn visit_map_value__de__MapDeserializer(move arg0: Self, mut d: MapDeserializer) -> std.Result<u64, Error> {
        match (try value__de__MapDeserializer_next_key_seed<u64, WitnessLength>(mut d, WitnessLength { })) {
            .Ok(key) => match key {
                .Some(k) => match (try value__de__MapDeserializer_next_value_seed<u64, WitnessLength>(mut d, WitnessLength { })) {
                    .Ok(v) => std.Result<u64, Error>.Ok(k + v),
                    .Err(e) => std.Result<u64, Error>.Err(e.value)
                },
                .None => std.Result<u64, Error>.Ok(0)
            },
            .Err(e) => std.Result<u64, Error>.Err(e.value)
        }
    }
    fn visit_map_value__de__MapRefDeserializer____(move arg0: Self, mut d: MapRefDeserializer) -> std.Result<u64, Error> {
        match (try value__de__MapRefDeserializer__de__next_key_seed<u64, WitnessLength>(mut d, WitnessLength { })) {
            .Ok(key) => match key {
                .Some(k) => match (try value__de__MapRefDeserializer__de__next_value_seed<u64, WitnessLength>(mut d, WitnessLength { })) {
                    .Ok(v) => std.Result<u64, Error>.Ok(k + v),
                    .Err(e) => std.Result<u64, Error>.Err(e.value)
                },
                .None => std.Result<u64, Error>.Ok(0)
            },
            .Err(e) => std.Result<u64, Error>.Err(e.value)
        }
    }
    fn visit_borrowed_str_error__Error(move arg0: Self, arg1: str) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_str_error__Error(move arg0: Self, arg1: str) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_f64_error__Error(move arg0: Self, move arg1: f64) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_i64_error__Error(move arg0: Self, move arg1: i64) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_i128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_u128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_string_error__Error(move arg0: Self, move arg1: str) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_u64_error__Error(move arg0: Self, move arg1: u64) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_unit_error__Error(move arg0: Self) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(0) }
    fn visit_none_error__Error(move arg0: Self) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(1000) }
    fn visit_some__value__Value(move arg0: Self, arg1: Value) -> std.Result<u64, Error> { probe_some(probe_code(arg1), probe_refused(arg1)) }
    fn visit_some_value__Value(move arg0: Self, move arg1: Value) -> std.Result<u64, Error> { probe_some(probe_code(arg1), probe_refused(arg1)) }
    fn visit_some_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<u64, Error> { let text = baCowStrRead(arg1.key); probe_some(3 + text.len(), text == "refuse") }
    fn visit_newtype_struct__value__Value(move arg0: Self, arg1: Value) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(3000 + probe_code(arg1)) }
    fn visit_newtype_struct_value__Value(move arg0: Self, move arg1: Value) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(3000 + probe_code(arg1)) }
    fn visit_newtype_struct_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<u64, Error> { std.Result<u64, Error>.Ok(3003 + baCowStrRead(arg1.key).len()) }
    fn visit_enum_value__de__EnumDeserializer(move arg0: Self, move arg1: EnumDeserializer) -> std.Result<u64, Error> {
        match (try value__de__EnumDeserializer_variant_seed<u64, WitnessLength>(move arg1, WitnessLength { })) { .Ok(pair) => std.Result<u64, Error>.Ok(4000 + pair.0), .Err(e) => std.Result<u64, Error>.Err(e.value) }
    }
    fn visit_enum_value__de__EnumRefDeserializer____(move arg0: Self, move arg1: EnumRefDeserializer) -> std.Result<u64, Error> {
        match (try value__de__EnumRefDeserializer__de__variant_seed<u64, WitnessLength>(move arg1, WitnessLength { })) { .Ok(pair) => std.Result<u64, Error>.Ok(4000 + pair.0), .Err(e) => std.Result<u64, Error>.Err(e.value) }
    }
    fn visit_enum_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<u64, Error> {
        match (try value__de__BorrowedCowStrDeserializer__de__variant_seed<u64, WitnessLength>(move arg1, WitnessLength { })) { .Ok(pair) => std.Result<u64, Error>.Ok(4000 + pair.0), .Err(e) => std.Result<u64, Error>.Err(e.value) }
    }
}
pub struct WitnessItem { text: str, bad: bool }
impl BaTrait_serde_Serialize for WitnessItem {
    fn serialize_value__ser__MapKeySerializer(arg0: Self, move arg1: MapKeySerializer_2) -> std.Result<str, Error> {
        if arg0.bad { return std.Result<str, Error>.Err(error__Error_syntax(ErrorCode.Message { field0: "bad item" }, 0, 0)) }
        match (try value__ser__MapKeySerializer_serialize_str(move arg1, arg0.text)) { .Ok(v) => std.Result<str, Error>.Ok(v), .Err(e) => std.Result<str, Error>.Err(e.value) }
    }
    fn serialize_value__ser__Serializer(arg0: Self, move arg1: Serializer_2) -> std.Result<Value, Error> {
        if arg0.bad { return std.Result<Value, Error>.Err(error__Error_syntax(ErrorCode.Message { field0: "bad item" }, 0, 0)) }
        match (try value__ser__Serializer_serialize_str(move arg1, arg0.text)) { .Ok(v) => std.Result<Value, Error>.Ok(v), .Err(e) => std.Result<Value, Error>.Err(e.value) }
    }
}
fn witness_message(e: BaError0) -> str { match e.value.err.code { .Message { field0: m } => m.clone(), _ => "other" } }
@derive(Copy)
pub struct WitnessFeed { left: u64, fail: u64 }
impl BaTrait_serde_de_SeqAccess<u8> for WitnessFeed {
    fn next_element_value__Value(mut arg0: Self) -> std.Result<Option<Value>, u8> {
        if arg0.left == arg0.fail { return std.Result<Option<Value>, u8>.Err(9) }
        if arg0.left == 0 { return std.Result<Option<Value>, u8>.Ok(Option<Value>.None) }
        arg0.left -= 1
        std.Result<Option<Value>, u8>.Ok(Option<Value>.Some(Value.Number { field0: number__Number_from_5(arg0.left) }))
    }
}"#;

fn expect(call: String, want: Result<u64, String>) {
    match want {
        Ok(n) => {
            println!("    assert match (try {call}) {{ .Ok(v) => v == {n}, .Err(_) => false }}")
        }
        Err(m) => println!(
            "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => witness_message(e) == {m:?} }}"
        ),
    }
}

fn borrowed_serialization() {
    for (text, bad) in [("héy", false), ("x", true)] {
        let item = Item { text, bad };
        let value = serde_json::to_value(&item);
        println!("test \"JSON shared serialization bad={bad}\" {{");
        println!("    let item = WitnessItem {{ text: {text:?}, bad: {bad} }}");
        let map = "map__Map_alloc__string__String__value__Value__new()";
        let get = "map__Map_alloc__string__String__value__Value__get";
        let newtype = "value__ser__Serializer_serialize_newtype_variant<WitnessItem>(Serializer_2 {}, \"E\", 0, \"V\", item)";
        match &value {
            Ok(v) => println!(
                "    assert match (try {newtype}) {{ .Ok(.Object {{ field0: m }}) => match {get}(m, \"V\") {{ .Some(.String {{ field0: s }}) => s == {:?}, _ => false }}, _ => false }}",
                v.as_str().unwrap()
            ),
            Err(e) => println!(
                "    assert match (try {newtype}) {{ .Err(e) => witness_message(e) == {:?}, _ => false }}",
                e.to_string()
            ),
        }
        let vec = "SerializeVec { vec: [] }";
        let tuple = "SerializeTupleVariant { name: \"V\", vec: [] }";
        let record = format!("SerializeStructVariant {{ name: \"V\", map: {map} }}");
        for (i, (method, init, is_map)) in [
            ("SerializeVec_serialize_element", vec, false),
            ("SerializeVec_serialize_element_2", vec, false),
            ("SerializeVec_serialize_field", vec, false),
            ("SerializeTupleVariant_serialize_field", tuple, false),
            (
                "SerializeStructVariant_serialize_field",
                record.as_str(),
                true,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (key, elements) = if is_map {
                ("\"k\", ", "map.map")
            } else {
                ("", "vec")
            };
            println!("    let out{i} = {init}");
            let call = format!("value__ser__{method}<WitnessItem>(mut out{i}, {key}item)");
            match &value {
                Ok(v) => {
                    println!("    assert match (try {call}) {{ .Ok(_) => true, _ => false }}");
                    println!("    assert out{i}.{elements}.len() == 1");
                    let read = if !is_map {
                        format!("out{i}.vec[0]")
                    } else {
                        format!("({get}(out{i}.map, \"k\") ?? Value.Null)")
                    };
                    println!(
                        "    assert match {read} {{ .String {{ field0: s }} => s == {:?}, _ => false }}",
                        v.as_str().unwrap()
                    );
                }
                Err(e) => {
                    println!(
                        "    assert match (try {call}) {{ .Err(e) => witness_message(e) == {:?}, _ => false }}",
                        e.to_string()
                    );
                    println!("    assert out{i}.{elements}.len() == 0");
                }
            }
        }
        println!("    assert item.text == {text:?}\n}}");
    }
}

fn map_visitors() {
    struct First;
    impl<'de> Visitor<'de> for First {
        type Value = u64;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string map")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<u64, A::Error> {
            match map.next_key_seed(Length)? {
                Some(key) => Ok(key + map.next_value_seed(Length)?),
                None => Ok(0),
            }
        }
    }

    let prefix = "map__Map_alloc__string__String__value__Value__";
    for (case, entries) in [vec![], vec![("α", "é")], vec![("a", "x"), ("b", "y")], vec![("k", "refuse")]].into_iter().enumerate() {
        let mut map = serde_json::Map::new();
        let mut setup = format!("    let m = {prefix}new()\n");
        for (key, value) in entries {
            map.insert(key.to_owned(), json!(value));
            setup.push_str(&format!("    let _ = {prefix}insert(mut m, {key:?}, Value.String {{ field0: {value:?} }})\n"));
        }
        for (access, arg) in [("", "move m"), ("__de_", "m")] {
            macro_rules! check {
                ($method:ident, $blood:expr $(, $arg:expr)*) => {{
                    let result = if access.is_empty() {
                        map.clone().$method($($arg,)* First)
                    } else {
                        (&map).$method($($arg,)* First)
                    };
                    let name = stringify!($method);
                    let call = format!("(try {access}{prefix}{name}<u64, WitnessProbe>({arg}, {}WitnessProbe {{ }}))", $blood);
                    println!("    {{\n{setup}");
                    match result {
                        Ok(n) => println!("    assert {call}.ok() == Option<u64>.Some({n})"),
                        Err(e) => println!("    assert match {call} {{ .Ok(_) => false, .Err(e) => witness_message(e) == {:?} }}", e.to_string()),
                    }
                    println!("    }}");
                }};
            }
            println!("test \"map visitor {access}{case}\" {{");
            check!(deserialize_any, "");
            if map.len() == 1 && map.contains_key("α") {
                macro_rules! forwards {
                    ($($method:ident),*) => { $(check!($method, "");)* };
                }
                forwards!(deserialize_bool, deserialize_i8, deserialize_i16, deserialize_i32,
                    deserialize_i64, deserialize_i128, deserialize_u8, deserialize_u16,
                    deserialize_u32, deserialize_u64, deserialize_u128, deserialize_f32,
                    deserialize_f64, deserialize_char, deserialize_str, deserialize_string,
                    deserialize_bytes, deserialize_byte_buf, deserialize_option, deserialize_unit,
                    deserialize_seq, deserialize_map, deserialize_identifier);
                check!(deserialize_unit_struct, "\"X\", ", "X");
                check!(deserialize_newtype_struct, "\"X\", ", "X");
                check!(deserialize_tuple, "1, ", 1);
                check!(deserialize_tuple_struct, "\"X\", 1, ", "X", 1);
                check!(deserialize_struct, "\"X\", [\"α\"], ", "X", &["α"]);
            }
            println!("}}");
        }
    }
}

fn seeded_maps() {
    map_visitors();
    struct Pairs;
    impl<'de> Visitor<'de> for Pairs {
        type Value = Vec<(u64, u64)>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a map of strings")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut result = Vec::new();
            while let Some(key) = map.next_key_seed(Length)? {
                result.push((key, map.next_value_seed(Length)?));
            }
            Ok(result)
        }
    }
    let map = "map__Map_alloc__string__String__value__Value__";
    let source = json!({"z": "hé", "ab": ""});
    let pairs = (&source).deserialize_map(Pairs).unwrap();
    assert_eq!(pairs, source.deserialize_map(Pairs).unwrap());
    for (prefix, arg) in [
        ("value__de__MapDeserializer", "move m"),
        ("value__de__MapRefDeserializer__de_", "m"),
    ] {
        println!("test \"seeded {prefix}\" {{");
        println!("    let m = {map}new()");
        for (key, value) in [("z", "hé"), ("ab", "")] {
            println!("    let _ = {map}insert(mut m, {key:?}, Value.String {{ field0: {value:?} }})");
        }
        println!("    let d = {prefix}_new({arg})");
        let key = format!("(try {prefix}_next_key_seed<u64, WitnessLength>(mut d, WitnessLength {{ }}))");
        let value = format!("(try {prefix}_next_value_seed<u64, WitnessLength>(mut d, WitnessLength {{ }}))");
        for (k, v) in &pairs {
            println!("    assert {key}.ok() == Option<Option<u64>>.Some(Option<u64>.Some({k}u64))");
            println!("    assert {value}.ok() == Option<u64>.Some({v}u64)");
        }
        println!("    assert {key}.ok() == Option<Option<u64>>.Some(Option<u64>.None)");
        println!("    assert {value}.ok().is_none()\n}}");
    }
    println!("test \"seeded enum name\" {{");
    for name in ["", "α", "refuse"] {
        let source = json!({name: null});
        let call = format!("(try value__de__EnumRefDeserializer__de__variant_seed<u64, WitnessLength>(EnumRefDeserializer {{ variant: {name:?}, value: .Some(Value.Null) }}, WitnessLength {{ }}))");
        match Enum::deserialize(&source) {
            Ok(Enum(n)) => println!("    assert match {call} {{ .Ok(pair) => pair.0 == {} && pair.1.value.is_some(), .Err(_) => false }}", n - 4000),
            Err(_) => println!("    assert {call}.ok().is_none()"),
        }
        let owned = format!("(try value__de__EnumDeserializer_variant_seed<u64, WitnessLength>(EnumDeserializer {{ variant: {name:?}, value: .Some(Value.Null) }}, WitnessLength {{ }}))");
        match Enum::deserialize(source) {
            Ok(Enum(n)) => println!("    assert match {owned} {{ .Ok(pair) => pair.0 == {} && pair.1.value.is_some(), .Err(_) => false }}", n - 4000),
            Err(_) => println!("    assert {owned}.ok().is_none()"),
        }
    }
    println!("}}");
}

fn custom_errors() {
    println!("test \"custom errors preserve message and location\" {{");
    for (case, text) in ["é at line 12 column 3", "no location", "x at line 1 column 2 at line 3 column 4",
        "bad at line 9999999999999999999999 column 1", "bad at line 2 column 3x"].iter().enumerate() {
        let error = <serde_json::Error as de::Error>::custom(text);
        let line = error.line();
        let col = error.column();
        let message = if line == 0 { *text } else { text.rsplit_once(" at line ").unwrap().0 };
        for (i, method) in ["error__Error_custom", "error__Error_custom_2"].iter().enumerate() {
            let e = format!("error{case}_{i}");
            println!("    let {e} = {method}<str>(move {text:?})");
            println!("    assert {e}.err.line == {line} && {e}.err.column == {col}");
            println!("    assert match {e}.err.code {{ .Message {{ field0: s }} => s == {message:?}, _ => false }}");
        }
    }
    println!("}}");
}

pub fn json() {
    borrowed_serialization();
    println!("{JSON}");
    seeded_maps();
    custom_errors();
    println!("test \"JSON witness value options and newtypes\" {{");
    for (v, b) in [
        (json!(null), "Value.Null"),
        (json!(true), "Value.Bool { field0: true }"),
        (json!("héy"), "Value.String { field0: \"héy\" }"),
        (json!("refuse"), "Value.String { field0: \"refuse\" }"),
        (json!([]), "Value.Array { field0: [] }"),
    ] {
        let text = |e: serde_json::Error| e.to_string();
        let opt = || Opt::deserialize(&v).map(|o| o.0).map_err(text);
        assert_eq!(
            opt(),
            Opt::deserialize(v.clone()).map(|o| o.0).map_err(text)
        );
        expect(
            format!(
                "__de_value__Value_deserialize_option<u64, WitnessProbe>({b}, WitnessProbe {{ }})"
            ),
            opt(),
        );
        expect(
            format!("value__Value_deserialize_option<u64, WitnessProbe>({b}, WitnessProbe {{ }})"),
            opt(),
        );
        let new = || New::deserialize(&v).map(|o| o.0).map_err(text);
        assert_eq!(
            new(),
            New::deserialize(v.clone()).map(|o| o.0).map_err(text)
        );
        expect(
            format!(
                "__de_value__Value_deserialize_newtype_struct<u64, WitnessProbe>({b}, \"New\", WitnessProbe {{ }})"
            ),
            new(),
        );
        expect(
            format!(
                "value__Value_deserialize_newtype_struct<u64, WitnessProbe>({b}, \"New\", WitnessProbe {{ }})"
            ),
            new(),
        );
    }
    println!("}}\ntest \"JSON witness map keys\" {{");
    for key in ["", "héy", "refuse", "12"] {
        let v = json!({ key: null });
        fn first<K: for<'a> Deserialize<'a> + std::hash::Hash + Eq>(
            v: &Value,
            get: fn(K) -> u64,
        ) -> Result<u64, String> {
            HashMap::<K, ()>::deserialize(v)
                .map(|m| get(m.into_keys().next().unwrap()))
                .map_err(|e| e.to_string())
        }
        for variant in ["Borrowed", "Owned"] {
            let cow = format!("BaCowStr.{variant} {{ field0: {key:?} }}");
            let map = format!("MapKeyDeserializer {{ key: {cow} }}, ");
            expect(
                format!(
                    "value__de__MapKeyDeserializer__de__deserialize_option<u64, WitnessProbe>({map}WitnessProbe {{ }})"
                ),
                first::<Opt>(&v, |k| k.0),
            );
            expect(
                format!(
                    "value__de__MapKeyDeserializer__de__deserialize_newtype_struct<u64, WitnessProbe>({map}\"New\", WitnessProbe {{ }})"
                ),
                first::<New>(&v, |k| k.0),
            );
            expect(
                format!(
                    "value__de__BorrowedCowStrDeserializer__de__deserialize_enum<u64, WitnessProbe>(value__de__BorrowedCowStrDeserializer__de__new({cow}), \"Enum\", [], WitnessProbe {{ }})"
                ),
                first::<Enum>(&v, |k| k.0),
            );
        }
    }
    println!("}}\ntest \"JSON witness serialization\" {{");
    for (text, bad) in [("", false), ("héy", false), ("x", true)] {
        let item = || Item { text, bad };
        let arg = format!("WitnessItem {{ text: {text:?}, bad: {bad} }}");
        for (call, got) in [
            (
                format!("to_value<WitnessItem>({arg})"),
                serde_json::to_value(item()),
            ),
            (
                format!(
                    "value__ser__Serializer_serialize_some<WitnessItem>(Serializer_2 {{ }}, {arg})"
                ),
                serde_json::to_value(Some(item())),
            ),
            (
                format!(
                    "value__ser__Serializer_serialize_newtype_struct<WitnessItem>(Serializer_2 {{ }}, \"Wrap\", {arg})"
                ),
                serde_json::to_value(Wrap(item())),
            ),
        ] {
            match got {
                Ok(v) => println!(
                    "    assert match (try {call}) {{ .Ok(v) => match v {{ .String {{ field0: s }} => s == {:?}, _ => false }}, .Err(_) => false }}",
                    v.as_str().unwrap()
                ),
                Err(e) => println!(
                    "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => witness_message(e) == {:?} }}",
                    e.to_string()
                ),
            }
        }
        let call = format!(
            "value__ser__MapKeySerializer_serialize_newtype_struct<WitnessItem>(MapKeySerializer_2 {{ }}, \"Wrap\", {arg})"
        );
        match serde_json::to_value(Keyed(Wrap(item()))) {
            Ok(v) => println!(
                "    assert match (try {call}) {{ .Ok(v) => v == {:?}, .Err(_) => false }}",
                v.as_object().unwrap().keys().next().unwrap()
            ),
            Err(e) => println!(
                "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => witness_message(e) == {:?} }}",
                e.to_string()
            ),
        }
    }
    println!("}}\nfn key_error_exact(e: BaError0) -> bool {{ match e.value.err.code {{ .KeyMustBeAString => e.value.err.line == 0 && e.value.err.column == 0, _ => false }} }}");
    println!("test \"JSON map key compound errors\" {{");
    // Every compound key shape fails with the same constant error in real
    // serde_json; the oracle calls below pin that message against reality.
    let seq_key = HashMap::from([(vec![1i32, 2], 0i32)]);
    let tuple_key = HashMap::from([((1i32, 2i32), 0i32)]);
    let seq_err = serde_json::to_value(&seq_key).unwrap_err().to_string();
    let tuple_err = serde_json::to_value(&tuple_key).unwrap_err().to_string();
    assert_eq!(seq_err, "key must be a string");
    assert_eq!(tuple_err, "key must be a string");
    for call in [
        "value__ser__MapKeySerializer_serialize_seq(MapKeySerializer_2 { }, Option<u64>.None)",
        "value__ser__MapKeySerializer_serialize_tuple(MapKeySerializer_2 { }, 2)",
        "value__ser__MapKeySerializer_serialize_tuple_struct(MapKeySerializer_2 { }, \"S\", 2)",
        "value__ser__MapKeySerializer_serialize_tuple_variant(MapKeySerializer_2 { }, \"S\", 0, \"V\", 2)",
        "value__ser__MapKeySerializer_serialize_map(MapKeySerializer_2 { }, Option<u64>.None)",
        "value__ser__MapKeySerializer_serialize_struct(MapKeySerializer_2 { }, \"S\", 2)",
        "value__ser__MapKeySerializer_serialize_struct_variant(MapKeySerializer_2 { }, \"S\", 0, \"V\", 2)",
    ] {
        println!(
            "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => key_error_exact(e) }}"
        );
    }
    println!("}}\n@derive(Copy)\nstruct FloatError {{ matches: bool }}\nimpl BaTrait_core_error_Error for FloatError {{}}\nimpl BaTrait_core_fmt_Display for FloatError {{}}\nimpl BaTrait_serde_de_Error for FloatError {{ fn custom__str(arg0: str) -> Self {{ FloatError {{ matches: arg0 == \"not a JSON number\" }} }} }}");
    println!("test \"JSON float visitor\" {{");
    for bits in [0u64, 1 << 63, 1.5f64.to_bits(), f64::MIN_POSITIVE.to_bits(), f64::MAX.to_bits(), f64::NAN.to_bits(), f64::INFINITY.to_bits(), f64::NEG_INFINITY.to_bits()] {
        let input: serde_core::de::value::F64Deserializer<serde_core::de::value::Error> = f64::from_bits(bits).into_deserializer();
        let arms = match serde_json::Number::deserialize(input) {
            Ok(v) => format!(".Ok(v) => match number__Number_as_f64(v) {{ .Some(x) => x.to_bits() == {}u64, .None => false }}, .Err(_) => false", v.as_f64().unwrap().to_bits()),
            Err(e) => {
                assert_eq!(e.to_string(), "not a JSON number");
                ".Ok(_) => false, .Err(e) => e.matches".to_owned()
            }
        };
        println!("    assert match _number__Number_as_serde__Deserialize__de____deserialize__NumberVisitor_visit_f64<FloatError>(NumberVisitor {{ }}, f64.from_bits({bits}u64)) {{ {arms} }}");
    }
    println!("}}\ntest \"JSON witness sequences\" {{");
    for (left, fail) in [(0, 99), (3, 99), (3, 1), (2, 2)] {
        let call = format!(
            "value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_seq<u8, WitnessFeed>(ValueVisitor {{ }}, WitnessFeed {{ left: {left}, fail: {fail} }})"
        );
        match Value::deserialize(Seq(Feed { left, fail })) {
            Ok(Value::Array(items)) => {
                let all = items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        format!(
                            " && value__Value_as_u64(a[{i}]).unwrap_or(77) == {}",
                            v.as_u64().unwrap()
                        )
                    })
                    .collect::<String>();
                println!(
                    "    assert match {call} {{ .Ok(v) => match v {{ .Array {{ field0: a }} => a.len() == {}{all}, _ => false }}, .Err(_) => false }}",
                    items.len()
                );
            }
            Ok(_) => unreachable!(),
            Err(_) => println!("    assert match {call} {{ .Ok(_) => false, .Err(e) => e == 9 }}"),
        }
    }
    println!("}}");

    println!("test \"JSON value sequence deserializer oracle\" {{");
    let blood_array = |len: usize| match len {
        0 => "Value.Array { field0: [] }".to_owned(),
        3 => "Value.Array { field0: [Value.Null, Value.Bool { field0: true }, Value.Null] }".to_owned(),
        _ => unreachable!(),
    };
    for len in [0usize, 3] {
        for mode in [0u8, 1, 5, 6] {
            let input = Value::Array(vec![Value::Null; len]);
            let owned = input
                .clone()
                .deserialize_any(SeqProbe { mode })
                .map_err(|e| e.to_string());
            let borrowed = (&input)
                .deserialize_any(SeqProbe { mode })
                .map_err(|e| e.to_string());
            assert_eq!(owned, borrowed);
            let blood_input = blood_array(len);
            let elements = match len {
                0 => "[]",
                3 => "[Value.Null, Value.Bool { field0: true }, Value.Null]",
                _ => unreachable!(),
            };
            for (name, arg, result) in [
                (
                    "value__Value_deserialize_any".to_owned(),
                    format!("move {blood_input}"),
                    &owned,
                ),
                (
                    "__de_value__Value_deserialize_any".to_owned(),
                    blood_input.clone(),
                    &borrowed,
                ),
                (
                    "visit_array".to_owned(),
                    format!("move {elements}"),
                    &owned,
                ),
                ("visit_array_ref".to_owned(), elements.to_owned(), &borrowed),
            ] {
                expect(
                    format!("{name}<u64, SeqProbe>({arg}, SeqProbe {{ mode: {mode} }})"),
                    result.clone(),
                );
            }
        }
    }
    println!("}}");
}

// Copies of private functions from image's tga encoder, ico and pnm decoders.
fn write_packet(w: &mut Tape, high: u8, pixels: &[u8], counter: u8) -> image::ImageResult<()> {
    let header = high | (counter - 1);
    w.write_all(&[header])?;
    w.write_all(pixels)?;
    Ok(())
}
fn is_png(r: &mut Tape, reader_offset: u64, image_offset: u32) -> image::ImageResult<bool> {
    let at = reader_offset
        .checked_add(image_offset.into())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "offset overflow"))?;
    r.seek(SeekFrom::Start(at))?;
    let mut signature = [0u8; 8];
    r.read_exact(&mut signature)?;
    Ok(signature == [137, 80, 78, 71, 13, 10, 26, 10])
}
fn read_magic(r: &mut Tape) -> image::ImageResult<[u8; 2]> {
    let mut magic = [0, 0];
    r.read_exact(&mut magic)?;
    Ok(magic)
}

struct Tape {
    data: Vec<u8>,
    at: usize,
    calls: u32,
    fail_at: u32,
}
impl Tape {
    fn step(&mut self) -> std::io::Result<()> {
        self.calls += 1;
        if self.calls == self.fail_at {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "stop"));
        }
        Ok(())
    }
}
impl Write for Tape {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.write_all(b).map(|()| b.len())
    }
    fn write_all(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.step()?;
        self.data.extend_from_slice(b);
        Ok(())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Seek for Tape {
    fn stream_position(&mut self) -> std::io::Result<u64> {
        self.step()?;
        Ok(self.at as u64)
    }

    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.step()?;
        let SeekFrom::Start(n) = to else { panic!() };
        self.at = n as usize;
        Ok(n)
    }
}
impl Read for Tape {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.step()?;
        let count = buf.len().min(self.data.len().saturating_sub(self.at));
        if count != 0 {
            buf[..count].copy_from_slice(&self.data[self.at..self.at + count]);
            self.at += count;
        }
        Ok(count)
    }
    fn read_exact(&mut self, b: &mut [u8]) -> std::io::Result<()> {
        self.step()?;
        if self.at + b.len() > self.data.len() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "short",
            ));
        }
        b.copy_from_slice(&self.data[self.at..self.at + b.len()]);
        self.at += b.len();
        Ok(())
    }
}

const IMAGE: &str = r#"
pub struct WitnessTape { data: Vec<u8>, at: u64, calls: u32, fail_at: u32 }
fn tape_failure(mut t: WitnessTape) -> bool { t.calls += 1; t.calls == t.fail_at }
impl BaTrait_std_io_Write for WitnessTape {
    fn flush(mut t: Self) -> std.Result<(), BaIoError> { .Ok(()) }
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        if tape_failure(mut arg0) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        for b in arg1 { arg0.data.push(b) }
        .Ok(arg1.len())
    }
    fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError> {
        if tape_failure(mut arg0) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        for b in arg1 { arg0.data.push(b) }
        .Ok(())
    }
}
impl BaTrait_std_io_Seek for WitnessTape {
    fn seek_relative(mut t: Self, move offset: i64) -> std.Result<(), BaIoError> {
        match t.seek(move Ext_std__io__SeekFrom.Current { field0: offset }) { .Ok(_) => .Ok(()), .Err(e) => .Err(e) }
    }
    fn stream_position(mut arg0: Self) -> std.Result<u64, BaIoError> {
        if tape_failure(mut arg0) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        .Ok(arg0.at)
    }
    fn seek(mut arg0: Self, move arg1: Ext_std__io__SeekFrom) -> std.Result<u64, BaIoError> {
        if tape_failure(mut arg0) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        match arg1 { .Start { field0: n } => { arg0.at = n
            .Ok(n) }, _ => { assert false } }
    }
}
impl BaTrait_std_io_Read for WitnessTape {
    fn read(mut t: Self, mut buf: [u8]) -> std.Result<u64, BaIoError> {
        if tape_failure(mut t) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        let i: u64 = 0
        while i < buf.len() && t.at < t.data.len() {
            buf[i] = t.data[t.at]
            i += 1
            t.at += 1
        }
        .Ok(i)
    }
    fn read_exact(mut arg0: Self, mut arg1: [u8]) -> std.Result<(), BaIoError> {
        if tape_failure(mut arg0) { return .Err(BaIoError { kind: .BrokenPipe, message: "stop" }) }
        if arg0.at + arg1.len() > arg0.data.len() { return .Err(BaIoError { kind: .UnexpectedEof, message: "short" }) }
        let i: u64 = 0
        while i < arg1.len() { arg1[i] = arg0.data[arg0.at + i]
            i += 1 }
        arg0.at += arg1.len()
        .Ok(())
    }
}
fn tape_message(e: BaError0) -> str { match e.value { .IoError { field0: io } => io.message.clone(), _ => "other" } }"#;

// Route all PNM operations through the translated defaults on a single reader.
fn header_reader() {
    println!("impl BaTrait_codecs_pnm_decoder_HeaderReader for WitnessTape {{");
    for (name, result, encoded) in [
        ("read_magic_constant", "[u8; 2]", false),
        ("read_next_u32", "u32", false),
        ("read_next_line", "str", false),
        ("read_bitmap_header", "BitmapHeader", true),
        ("read_graymap_header", "GraymapHeader", true),
        ("read_pixmap_header", "PixmapHeader", true),
        ("read_arbitrary_header", "ArbitraryHeader", false),
    ] {
        let (param, arg) = if encoded {
            (", move enc: SampleEncoding", ", enc")
        } else {
            ("", "")
        };
        println!("    fn {name}(mut t: Self{param}) -> std.Result<{result}, ImageError> {{");
        println!("        match (try {name}<WitnessTape>(mut t{arg})) {{ .Ok(v) => .Ok(v), .Err(e) => .Err(e.value) }}");
        println!("    }}");
    }
    println!("}}");
}

fn pnm_headers() {
    use image::{ImageError, codecs::pnm::PnmDecoder};
    let pam = b"P7\n# comment\nHEIGHT 2\nWIDTH 3\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\nraw";
    for (data, fail) in [
        (&b"P1\n# size\n0007 5\n0"[..], 0),
        (b"P2\n2 3 255\n9", 0),
        (b"P3\n2 4 255\n1", 0),
        (b"P4\n9 2\n\xff", 0),
        (b"P5\n2 3 65535\n\x00", 0),
        (b"P6\n1 2 255\n\x11", 0),
        (pam, 0),
        (pam, 2),
        (pam, 10),
        (b"P1\n4294967296 1", 0),
        (b"P1\n+1 2", 0),
        (b"P1\n# truncated", 0),
        (b"P7 ", 0),
        (b"P7\nWIDTH 1\nWIDTH 2\nENDHDR\n", 0),
    ] {
        let (input, blood) = tape(data, fail);
        let call = format!("codecs__pnm__decoder__PnmDecoder_R__new<WitnessTape>(move {blood})");
        match PnmDecoder::new(input) {
            Ok(decoder) => {
                let (reader, header) = decoder.into_inner();
                println!("    assert match (try {call}) {{ .Err(_) => false, .Ok(v) =>");
                println!("        v.reader.at == {} && v.reader.calls == {} &&", reader.at, reader.calls);
                println!("        codecs__pnm__header__PnmHeader_width(v.header) == {} &&", header.width());
                println!("        codecs__pnm__header__PnmHeader_height(v.header) == {} }}", header.height());
            }
            Err(error) => {
                let variant = match error {
                    ImageError::IoError(_) => "IoError",
                    ImageError::Decoding(_) => "Decoding",
                    other => panic!("unexpected PNM error {other:?}"),
                };
                println!("    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => e.value is .{variant} }}");
            }
        }
    }
}


fn tape(data: &[u8], fail_at: u32) -> (Tape, String) {
    let list = data
        .iter()
        .map(|b| b.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    (
        Tape {
            data: data.to_vec(),
            at: 0,
            calls: 0,
            fail_at,
        },
        format!("WitnessTape {{ data: [{list}], at: 0, calls: 0, fail_at: {fail_at} }}"),
    )
}

fn outcome<T>(call: String, got: image::ImageResult<T>, same: impl Fn(T) -> String, state: String) {
    match got {
        Ok(v) => println!(
            "    assert match (try {call}) {{ .Ok(v) => {}, .Err(_) => false }}",
            same(v)
        ),
        Err(e) => println!(
            "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => tape_message(e) == {:?} }}",
            e.to_string()
        ),
    }
    println!("    assert {state}");
}

fn hdr_readers() {
    println!("test \"HDR generic readers\" {{");
    for (i, (data, fail)) in [
        (&[1, 128, 255, 129][..], 0),
        (&[], 0),
        (&[42], 0),
        (&[1, 2, 3, 4], 1),
    ]
    .into_iter()
    .enumerate()
    {
        for reader in ["read_byte", "read_rgbe"] {
            let (mut input, blood) = tape(data, fail);
            let expected = if reader == "read_byte" {
                read_byte(&mut input).map(|b| format!("v == {b}"))
            } else {
                read_rgbe(&mut input).map(|p| format!("v.c == {:?} && v.e == {}", p.c, p.e))
            };
            let name = format!("t{i}_{reader}");
            println!("    let {name} = {blood}");
            let call = format!("{reader}<WitnessTape>(mut {name})");
            match expected {
                Ok(test) => {
                    println!("    assert match (try {call}) {{ .Ok(v) => {test}, _ => false }}")
                }
                Err(e) => println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.kind == .{:?} && e.value.message == {:?}, _ => false }}",
                    e.kind(),
                    e.to_string()
                ),
            }
            println!(
                "    assert {name}.at == {} && {name}.calls == {}",
                input.at, input.calls
            );
        }
    }
    println!("}}");
}

fn farbfeld_read_image() {
    use image::ImageDecoder;
    use image::codecs::farbfeld::FarbfeldDecoder;
    use std::io::Cursor;

    let pixel = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let mut encoded = b"farbfeld".to_vec();
    encoded.extend_from_slice(&1u32.to_be_bytes());
    encoded.extend_from_slice(&1u32.to_be_bytes());
    encoded.extend_from_slice(&pixel);
    let mut decoder = FarbfeldDecoder::new(Cursor::new(&encoded)).unwrap();
    let mut rust_buf = vec![0u8; 8];
    decoder.read_image(&mut rust_buf).unwrap();
    let expected = [2u8, 1, 4, 3, 6, 5, 8, 7];
    assert_eq!(rust_buf, expected);

    let list = |data: &[u8]| {
        data.iter()
            .map(|byte| format!("{byte}u8"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("test \"farbfeld read image result equality\" {{");
    println!(
        "    let decoder = FarbfeldDecoder<WitnessTape> {{ width: 1, height: 1, reader: WitnessTape {{ data: [{}], at: 0, calls: 0, fail_at: 4294967295 }} }}",
        list(&pixel)
    );
    println!("    let buf: Vec<u8> = [{}]", list(&[0u8; 8]));
    println!("    assert match (try codecs__farbfeld__FarbfeldDecoder_R__read_image<WitnessTape>(mut decoder, mut buf)) {{ .Ok(_) => true, .Err(_) => false }}");
    println!("    assert buf == [{}]", list(&expected));
    println!("    assert decoder.reader.at == 8 && decoder.reader.calls == 1");
    println!("}}\n");
}

fn webp_metadata_setters() {
    use image::codecs::webp::{WebPDecoder, WebPEncoder};
    use image::{ExtendedColorType, ImageDecoder, ImageEncoder};
    use std::io::Cursor;

    let icc = vec![1u8, 2, 3];
    let exif = vec![4u8, 5, 6, 7];
    let first_xmp = vec![9u8];
    let xmp = b"<x:xmpmeta/>".to_vec();

    // Prove against the real codec that these setters store replacement
    // metadata which survives in the encoded container. The Blood assertions
    // below inspect the same structural encoder state directly.
    let mut output = Cursor::new(Vec::new());
    {
        let mut encoder = WebPEncoder::new_lossless(&mut output);
        encoder.set_icc_profile(icc.clone()).unwrap();
        encoder.set_exif_metadata(exif.clone()).unwrap();
        encoder.set_xmp_metadata(first_xmp.clone()).unwrap();
        encoder.set_xmp_metadata(xmp.clone()).unwrap();
        encoder
            .write_image(&[255, 0, 0, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
    }
    let data = output.into_inner();
    let mut decoder = WebPDecoder::new(Cursor::new(&data)).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), Some(icc.clone()));
    assert_eq!(decoder.exif_metadata().unwrap(), Some(exif.clone()));
    assert_eq!(decoder.xmp_metadata().unwrap(), Some(xmp.clone()));

    println!("test \"webp metadata setters\" {{");
    println!("    let encoder = WebPEncoder<WitnessTape> {{ inner: Ext_image_webp__WebPEncoder<WitnessTape> {{ writer: WitnessTape {{ data: [], at: 0, calls: 0, fail_at: 4294967295 }}, icc_profile: [], exif_metadata: [], xmp_metadata: [], params: Ext_image_webp__EncoderParams {{ use_predictor_transform: true, use_lossy: false, lossy_quality: 95 }} }} }}");
    println!("    assert match (try codecs__webp__encoder__WebPEncoder_W__set_icc_profile<WitnessTape>(mut encoder, {icc:?})) {{ .Ok(_) => true, .Err(_) => false }}");
    println!("    assert match (try codecs__webp__encoder__WebPEncoder_W__set_exif_metadata<WitnessTape>(mut encoder, {exif:?})) {{ .Ok(_) => true, .Err(_) => false }}");
    println!("    assert match (try codecs__webp__encoder__WebPEncoder_W__set_xmp_metadata<WitnessTape>(mut encoder, {first_xmp:?})) {{ .Ok(_) => true, .Err(_) => false }}");
    println!("    assert match (try codecs__webp__encoder__WebPEncoder_W__set_xmp_metadata<WitnessTape>(mut encoder, {xmp:?})) {{ .Ok(_) => true, .Err(_) => false }}");
    println!("    assert encoder.inner.icc_profile == {icc:?}");
    println!("    assert encoder.inner.exif_metadata == {exif:?}");
    println!("    assert encoder.inner.xmp_metadata == {xmp:?}");
    println!("}}\n");
}

fn png_xmp_metadata() {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};

    println!("test \"png xmp utf8 metadata\" {{");
    for (case, input) in [
        b"<x:xmpmeta/>".as_slice(),
        "héllo🙂".as_bytes(),
        &[0xff],
        &[b'a', 0xe1, 0x80],
    ]
    .iter()
    .enumerate()
    {
        let (writer, blood_writer) = tape(&[], u32::MAX);
        let mut encoder = PngEncoder::new_with_quality(
            writer,
            CompressionType::Fast,
            FilterType::Adaptive,
        );
        let result = encoder.set_xmp_metadata(input.to_vec());
        println!("    let xmp{case}: Vec<u8> = {input:?}");
        println!("    let encoder{case} = codecs__png__PngEncoder_W__new_with_quality<WitnessTape>({blood_writer}, CompressionType.Fast, FilterType_2.Adaptive)");
        match result {
            Ok(()) => {
                let text = std::str::from_utf8(input).expect("valid xmp");
                println!("    assert match (try codecs__png__PngEncoder_W__set_xmp_metadata<WitnessTape>(mut encoder{case}, xmp{case})) {{");
                println!("        .Ok(_) => match encoder{case}.xmp_metadata {{ .Some(text) => text == {text:?}, .None => false }},");
                println!("        .Err(_) => false");
                println!("    }}");
            }
            Err(error) => {
                let image::error::UnsupportedErrorKind::GenericFeature(message) = &error.kind() else {
                    panic!("unexpected xmp error kind")
                };
                println!("    assert match (try codecs__png__PngEncoder_W__set_xmp_metadata<WitnessTape>(mut encoder{case}, xmp{case})) {{");
                println!("        .Err(e) => match e.value.kind {{ .GenericFeature {{ field0: message }} => message == {message:?}, _ => false }},");
                println!("        .Ok(_) => false");
                println!("    }}");
            }
        }
    }
    println!("}}\n");
}

pub fn image() {
    println!("{IMAGE}");
    header_reader();
    farbfeld_read_image();
    webp_metadata_setters();
    png_xmp_metadata();
    hdr_readers();
    println!("test \"image chunk swizzles and color conversion\" {{");
    // `reverse_encoding_in_output` is private: the goldens use its two calls.
    let swizzle = |pixels: &mut [u8], width: usize| {
        for pixel in pixels.chunks_exact_mut(width) {
            pixel.swap(0, 2);
        }
    };
    for len in [0usize, 1, 3, 4, 7, 8, 12, 13] {
        let pixels: Vec<u8> = (0..len).map(|i| (i * 37 + 200) as u8).collect();
        let list = pixels.iter().map(|b| format!("{b}u8")).collect::<Vec<_>>().join(", ");
        let mut four = pixels.clone();
        swizzle(&mut four, 4);
        println!("    let sw{len}: Vec<u8> = [{list}]\n    u8_swizzle_rgba_bgra(mut sw{len})\n    assert sw{len} == {four:?}");
        for (color, width) in [("Rgb8", 3), ("Rgba8", 4), ("L8", 0)] {
            let mut golden = pixels.clone();
            if width > 0 {
                swizzle(&mut golden, width);
            }
            println!("    let h{color}{len} = Header {{ id_length: 0, map_type: 0, image_type: 2, map_origin: 0, map_length: 0, map_entry_size: 0, x_origin: 0, y_origin: 0, image_width: 0, image_height: 0, pixel_depth: 24, image_desc: 0 }}");
            println!("    let d{color}{len} = TgaDecoder<u8> {{ r: 0, width: 1, height: 1, raw_bytes_per_pixel: 3, image_type: ImageType_2.RawTrueColor, color_type: ColorType.{color}, original_color_type: Option<ExtendedColorType>.None, header: h{color}{len}, color_map: Option<ColorMap>.None }}");
            println!("    let p{color}{len}: Vec<u8> = [{list}]\n    codecs__tga__decoder__TgaDecoder_R__reverse_encoding_in_output<u8>(mut d{color}{len}, mut p{color}{len})\n    assert p{color}{len} == {golden:?}");
        }
    }
    {
        use image::{ColorType, ExtendedColorType as E};
        for color in [
            E::A8, E::L1, E::La1, E::Rgb1, E::Rgba1, E::L2, E::La2, E::Rgb2, E::Rgba2, E::L4,
            E::La4, E::Rgb4, E::Rgba4, E::Rgb5x1, E::L8, E::La8, E::Rgb8, E::Rgba8, E::L16,
            E::La16, E::Rgb16, E::Rgba16, E::Bgr8, E::Bgra8, E::L32F, E::La32F, E::Rgb32F,
            E::Rgba32F, E::Cmyk8, E::Cmyk16, E::YCbCr8,
        ] {
            let arms = match ColorType::try_from(color) {
                Ok(c) => format!(".Ok(c) => c is .{c:?}, .Err(_) => false"),
                Err(_) => format!(".Ok(_) => false, .Err(e) => e.value.was is .{color:?}"),
            };
            println!("    assert match (try color__ColorType_try_from(.{color:?})) {{ {arms} }}");
        }
        assert!(ColorType::try_from(E::Unknown(7)).is_err());
        println!("    assert match (try color__ColorType_try_from(.Unknown {{ field0: 7u8 }})) {{ .Ok(_) => false, .Err(e) => match e.value.was {{ .Unknown {{ field0: b }} => b == 7u8, _ => false }} }}");
    }
    println!("}}");
    println!("test \"image witness writers\" {{");
    let mut n = 0;
    for (name, high) in [("raw", 0u8), ("rle_encoded", 0x80)] {
        for (pixels, counter, fail) in [
            (&[1u8, 2, 255][..], 1u8, 0),
            (&[], 128, 0),
            (&[9, 8], 200, 0),
            (&[7], 3, 1),
            (&[7], 3, 2),
        ] {
            n += 1;
            let (mut t, blood) = tape(&[], fail);
            let got = write_packet(&mut t, high, pixels, counter);
            println!(
                "    let enc{n} = TgaEncoder<WitnessTape> {{ writer: {blood}, use_rle: true }}"
            );
            let list = |b: &[u8]| {
                b.iter()
                    .map(|b| format!("{b}u8"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!("    let px{n}: Vec<u8> = [{}]", list(pixels));
            let bytes = t
                .data
                .iter()
                .enumerate()
                .map(|(i, b)| format!(" && enc{n}.writer.data[{i}] == {b}"))
                .collect::<String>();
            outcome(
                format!(
                    "codecs__tga__encoder__TgaEncoder_W__write_{name}_packet<WitnessTape>(mut enc{n}, px{n}, {counter})"
                ),
                got,
                |()| "true".into(),
                format!(
                    "enc{n}.writer.calls == {} && enc{n}.writer.data.len() == {}{bytes}",
                    t.calls,
                    t.data.len()
                ),
            );
        }
    }
    println!("}}\ntest \"image witness readers\" {{");
    pnm_headers();
    let png = [0u8, 1, 137, 80, 78, 71, 13, 10, 26, 10, 5];
    for (offset, image_offset, fail) in [
        (1u64, 1u32, 0),
        (0, 0, 0),
        (0, 4, 0),
        (u64::MAX, 1, 0),
        (1, 1, 1),
        (1, 1, 2),
    ] {
        n += 1;
        let (mut t, blood) = tape(&png, fail);
        let got = is_png(&mut t, offset, image_offset);
        println!("    let tape{n} = {blood}");
        outcome(
            format!(
                "codecs__ico__decoder__DirEntry_is_png<WitnessTape>(DirEntry {{ width: 1, height: 1, color_count: 0, reserved: 0, num_color_planes: 0, bits_per_pixel: 0, image_length: 0, image_offset: {image_offset} }}, mut tape{n}, {offset})"
            ),
            got,
            |v| format!("v == {v}"),
            format!("tape{n}.calls == {} && tape{n}.at == {}", t.calls, t.at),
        );
    }
    for (data, fail) in [(&b"P6"[..], 0), (b"P", 0), (b"xyz", 0), (b"P6", 1)] {
        n += 1;
        let (mut t, blood) = tape(data, fail);
        let got = read_magic(&mut t);
        println!("    let tape{n} = {blood}");
        outcome(
            format!("read_magic_constant<WitnessTape>(mut tape{n})"),
            got,
            |v| format!("v[0] == {} && v[1] == {}", v[0], v[1]),
            format!("tape{n}.calls == {} && tape{n}.at == {}", t.calls, t.at),
        );
    }
    println!("}}");
}

struct Entries {
    keys: Vec<&'static str>,
    step: usize,
    stop: usize,
}

impl Entries {
    fn advance(&mut self) -> Result<usize, de::value::Error> {
        let step = self.step;
        self.step += 1;
        if step == self.stop {
            return Err(de::Error::custom(step));
        }
        Ok(step)
    }
}

impl<'de> de::MapAccess<'de> for Entries {
    type Error = de::value::Error;
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let step = self.advance()?;
        match self.keys.get(step / 2) {
            Some(&key) => seed
                .deserialize(de::value::StrDeserializer::new(key))
                .map(Some),
            None => Ok(None),
        }
    }
    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let step = self.advance()?;
        seed.deserialize(de::value::U64Deserializer::new(step as u64))
    }
}

const ENTRIES: &str = r#"
struct EntriesProbe { keys: Vec<str>, step: u64, stop: u64 }
fn entries_key(mut feed: EntriesProbe) -> std.Result<Option<str>, u64> {
    let step = feed.step
    feed.step += 1u64
    if step == feed.stop { return .Err(step) }
    if step / 2u64 >= feed.keys.len() { return .Ok(Option<str>.None) }
    .Ok(Option<str>.Some(feed.keys[step / 2u64].clone()))
}
fn entries_value(mut feed: EntriesProbe) -> std.Result<Value, u64> {
    let step = feed.step
    feed.step += 1u64
    if step == feed.stop { return .Err(step) }
    .Ok(Value.Number { field0: Number { n: N.PosInt { field0: step } } })
}
impl BaTrait_serde_de_MapAccess<u64> for EntriesProbe {
    fn next_entry_alloc__string__String_value__Value(mut arg0: Self) -> std.Result<Option<(str, Value)>, u64> {
        match entries_key(mut arg0) {
            .Err(e) => .Err(e),
            .Ok(.None) => .Ok(Option<(str, Value)>.None),
            .Ok(.Some(key)) => match entries_value(mut arg0) {
                .Err(e) => .Err(e),
                .Ok(value) => .Ok(Option<(str, Value)>.Some((key.clone(), value.clone())))
            }
        }
    }
    fn next_key_seed_value__de__KeyClassifier(mut arg0: Self, move arg1: KeyClassifier) -> std.Result<Option<KeyClass>, u64> {
        match entries_key(mut arg0) {
            .Err(e) => .Err(e),
            .Ok(.None) => .Ok(Option<KeyClass>.None),
            .Ok(.Some(key)) => .Ok(Option<KeyClass>.Some(KeyClass.Map { field0: key.clone() }))
        }
    }
    fn next_value_value__Value(mut arg0: Self) -> std.Result<Value, u64> { entries_value(mut arg0) }
}
fn entries_number(map: Map<str, Value>, key: str) -> u64 {
    match map__Map_alloc__string__String__value__Value__get(map, key) {
        .Some(.Number { field0: number }) => match number.n { .PosInt { field0: n } => n, _ => 999u64 },
        _ => 999u64
    }
}
"#;

fn entries_result(result: Result<serde_json::Map<String, Value>, de::value::Error>) -> String {
    match result {
        Err(e) => format!(".Ok(_) => false, .Err(e) => e == {e}u64"),
        Ok(map) => {
            let mut checks = vec![format!(
                "map__Map_alloc__string__String__value__Value__len(map) == {}u64",
                map.len()
            )];
            for (key, value) in &map {
                checks.push(format!("entries_number(map, {key:?}) == {value}u64"));
            }
            format!(".Ok(MAP) => {}, _ => false", checks.join(" && "))
        }
    }
}

pub fn json_maps() {
    println!("{ENTRIES}");
    println!("test \"JSON witness map entries\" {{");
    for keys in [vec![], vec!["b", "a"], vec!["a", "é", "a"]] {
        for stop in (0..=2 * keys.len()).chain([99]) {
            let feed = || Entries {
                keys: keys.clone(),
                step: 0,
                stop,
            };
            let probe = format!("EntriesProbe {{ keys: {keys:?}, step: 0u64, stop: {stop}u64 }}");
            let map = serde_json::Map::deserialize(de::value::MapAccessDeserializer::new(feed()));
            println!(
                "    assert match _map__Map_alloc__string__String__value__Value__as_serde__Deserialize__de____deserialize__Visitor_visit_map<u64, EntriesProbe>(Visitor {{ }}, {probe}) {{ {} }}",
                entries_result(map).replace("MAP", "map")
            );
            let value = Value::deserialize(de::value::MapAccessDeserializer::new(feed()))
                .map(|value| value.as_object().unwrap().clone());
            println!(
                "    assert match value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_map<u64, EntriesProbe>(ValueVisitor {{ }}, {probe}) {{ {} }}",
                entries_result(value).replace("MAP", ".Object { field0: map }")
            );
        }
    }
    println!("}}");
}

pub fn regex() {
    println!(
        r#"
struct ReplacementProbe {{ bytes: Vec<u8>, text: str }}
impl BaTrait_core_convert_AsRef for ReplacementProbe {{
    fn as_ref__u8_(arg0: Self) -> [u8] {{ arg0.bytes[..] }}
    fn as_ref_str(arg0: Self) -> str {{ arg0.text.clone() }}
}}
test "regex replacement without expansion" {{"#
    );
    for text in ["", "plain", "$", "a$1", "é", "é$", "${name}"] {
        let bytes = text.as_bytes().to_vec();
        // `${` interpolates in Blood text.
        let literal = format!("{text:?}").replace('$', "\\u{24}");
        let probe = format!("ReplacementProbe {{ bytes: {bytes:?}, text: {literal} }}");
        let mut by_bytes: &Vec<u8> = &bytes;
        println!(
            "    assert match no_expansion_2<ReplacementProbe>({probe}) {{ {} }}",
            match regex::bytes::Replacer::no_expansion(&mut by_bytes) {
                Some(std::borrow::Cow::Borrowed(b)) =>
                    format!(".Some(.Borrowed {{ field0: b }}) => b == {b:?}, _ => false"),
                Some(_) => unreachable!(),
                None => ".None => true, _ => false".into(),
            }
        );
        println!(
            "    assert match no_expansion_4<ReplacementProbe>({probe}) {{ {} }}",
            match regex::Replacer::no_expansion(&mut text.to_owned()) {
                Some(std::borrow::Cow::Borrowed(s)) =>
                    format!(".Some(.Borrowed {{ field0: s }}) => s == {s:?}, _ => false"),
                Some(_) => unreachable!(),
                None => ".None => true, _ => false".into(),
            }
        );
    }
    println!("}}");
}
