use std::mem;

pub enum Value {
    Null,
    Bool(bool),
    Number(u64),
    Array(Vec<Value>),
}

impl Value {
    pub fn take(&mut self) -> Value {
        mem::replace(self, Value::Null)
    }
}

pub trait Visitor {
    type Value;
    fn visit_unit(self) -> Result<Self::Value, u8>;
}

pub struct UnitVisitor;
impl Visitor for UnitVisitor {
    type Value = u64;
    fn visit_unit(self) -> Result<Self::Value, u8> {
        Ok(7)
    }
}

pub trait Deserializer {
    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value, u8>
    where
        V: Visitor;
}

pub struct MapValue;

impl Deserializer for MapValue {
    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value, u8>
    where
        V: Visitor,
    {
        drop(self);
        visitor.visit_unit()
    }
}

impl Deserializer for Value {
    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value, u8>
    where
        V: Visitor,
    {
        drop(self);
        visitor.visit_unit()
    }
}

fn weight(value: Value) -> u64 {
    match value {
        Value::Null => 1,
        Value::Bool(x) => 2 + x as u64,
        Value::Number(x) => 10 + x,
        Value::Array(xs) => 100 + xs.len() as u64,
    }
}

pub fn json_borrow_probe(n: u32) -> u64 {
    let mut value = if n % 2 == 0 {
        Value::Array(vec![Value::Number((n % 5) as u64)])
    } else {
        Value::Bool(n % 3 == 0)
    };
    let old = value.take();
    let a = weight(old) + 1000 * weight(value);
    let b = match MapValue.deserialize_ignored_any(UnitVisitor) { Ok(x) => x, Err(_) => 0 };
    let c = match Value::Null.deserialize_ignored_any(UnitVisitor) { Ok(x) => x, Err(_) => 0 };
    a + 10 * b + 100 * c
}
