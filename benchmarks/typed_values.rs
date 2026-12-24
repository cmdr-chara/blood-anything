use serde_core::de::IntoDeserializer;
use serde_core::ser::{
    SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::{Map, Number, Value, value::Serializer as Encoder};

const MAP: &str = "map__Map_alloc__string__String__value__Value__";

fn accessors(i: usize, value: Value, input: &str) {
    println!("test \"JSON accessors {i}\" {{");
    println!("    let v = {input}");
    for (name, expected) in [
        ("number", value.is_number()),
        ("i64", value.is_i64()),
        ("u64", value.is_u64()),
        ("f64", value.is_f64()),
        ("boolean", value.is_boolean()),
        ("string", value.is_string()),
        ("null", value.is_null()),
    ] {
        println!("    assert value__Value_is_{name}(v) == {expected}");
    }
    for (name, expected) in [
        ("i64", value.as_i64().map(|n| format!("x == {n}i64"))),
        ("u64", value.as_u64().map(|n| format!("x == {n}u64"))),
        (
            "f64",
            value
                .as_f64()
                .map(|n| format!("x.to_bits() == {}u64", n.to_bits())),
        ),
        ("bool", value.as_bool().map(|b| format!("x == {b}"))),
    ] {
        let expr = format!("value__Value_as_{name}(v)");
        match expected {
            Some(test) => println!("    assert match {expr} {{ .Some(x) => {test}, _ => false }}"),
            None => println!("    assert {expr}.is_none()"),
        }
    }
    println!(
        "    assert value__Value_as_null(v).is_some() == {}",
        value.as_null().is_some()
    );
    match value.as_str() {
        Some(expected) => println!(
            "    assert match value__Value_as_str(v) {{ .Some(x) => x == {expected:?}, _ => false }}"
        ),
        None => println!("    assert value__Value_as_str(v).is_none()"),
    }
    match value.as_number() {
        Some(expected) => {
            let mut tests = vec![
                format!(
                    "number__Number_as_i64(x).is_some() == {}",
                    expected.as_i64().is_some()
                ),
                format!(
                    "number__Number_as_u64(x).is_some() == {}",
                    expected.as_u64().is_some()
                ),
                format!(
                    "number__Number_as_f64(x).is_some() == {}",
                    expected.as_f64().is_some()
                ),
            ];
            if let Some(i) = expected.as_i64() {
                tests.push(format!("number__Number_as_i64(x).unwrap_or(0) == {i}i64"));
            }
            if let Some(u) = expected.as_u64() {
                tests.push(format!("number__Number_as_u64(x).unwrap_or(0) == {u}"));
            }
            if let Some(f) = expected.as_f64() {
                tests.push(format!(
                    "number__Number_as_f64(x).unwrap_or(0.0f64).to_bits() == {}u64",
                    f.to_bits()
                ));
            }
            println!(
                "    assert match value__Value_as_number(v) {{ .Some(x) => {}, _ => false }}",
                tests.join(" && ")
            );
        }
        None => println!("    assert value__Value_as_number(v).is_none()"),
    }
    println!("}}");
}

fn scalar(expr: &str, value: Value) {
    let arm = match value {
        Value::Null => ".Null => true".to_owned(),
        Value::Bool(b) => format!(".Bool {{ field0: x }} => x == {b}"),
        Value::String(s) => format!(".String {{ field0: x }} => x == {s:?}"),
        Value::Number(n) => {
            format!(".Number {{ field0: x }} => number__Number_as_u64(x).unwrap_or(0) == {n}")
        }
        _ => unreachable!(),
    };
    println!("    assert match {expr} {{ {arm}, _ => false }}");
}

fn serialize(method: &str, args: &str, expected: Value) {
    let call = format!("value__ser__Serializer_serialize_{method}(move Serializer_2 {{}}{args})");
    scalar(
        &format!("(try {call}) {{ .Ok(v) => v, _ => Value.Array {{ field0: [] }} }}")
            .replacen("(try", "(match (try", 1)
            .replacen("[] } }", "[] } })", 1),
        expected,
    );
}

fn sequences() {
    for (method, args, suffix, expected) in [
        (
            "seq",
            "Option<u64>.None",
            "",
            SerializeSeq::end(Encoder.serialize_seq(None).unwrap()).unwrap(),
        ),
        (
            "tuple",
            "0",
            "_2",
            SerializeTuple::end(Encoder.serialize_tuple(0).unwrap()).unwrap(),
        ),
        (
            "tuple_struct",
            "\"T\", 0",
            "_3",
            SerializeTupleStruct::end(Encoder.serialize_tuple_struct("T", 0).unwrap()).unwrap(),
        ),
    ] {
        let len = expected.as_array().unwrap().len();
        println!("test \"JSON sequence {method}\" {{");
        println!(
            "    let ok = match (try value__ser__Serializer_serialize_{method}(move Serializer_2 {{}}, {args})) {{ .Ok(seq) => match (try value__ser__SerializeVec_end{suffix}(move seq)) {{ .Ok(v) => match v {{ .Array {{ field0: a }} => a.len() == {len}, _ => false }}, _ => false }}, _ => false }}"
        );
        println!("    assert ok");
        println!("}}");
    }
    for (method, args, expected) in [
        (
            "map",
            "Option<u64>.None",
            SerializeMap::end(Encoder.serialize_map(None).unwrap()).unwrap(),
        ),
        (
            "struct",
            "\"T\", 0",
            SerializeStruct::end(Encoder.serialize_struct("T", 0).unwrap()).unwrap(),
        ),
    ] {
        println!("test \"JSON object {method}\" {{");
        println!(
            "    assert match (try value__ser__Serializer_serialize_{method}(move Serializer_2 {{}}, {args})) {{ .Ok(b) => match b {{ .Map {{ map: m, next_key: k }} => m.map.len() == {} && k.is_none() }}, _ => false }}",
            expected.as_object().unwrap().len()
        );
        println!("}}");
    }
}

fn objects() {
    println!("test \"JSON map creation\" {{");
    for (call, map) in [
        ("new()", Map::new()),
        ("default()", Map::default()),
        ("with_capacity(7)", Map::with_capacity(7)),
    ] {
        println!("    assert {MAP}{call}.map.len() == {}", map.len());
    }
    println!("}}");
    let mut map = Map::new();
    map.insert("z".into(), Value::Null);
    map.insert("a".into(), Value::Array(vec![Value::Bool(true)]));
    println!("test \"JSON nested object\" {{");
    println!("    let items: Vec<Value> = [Value.Bool {{ field0: true }}]");
    println!(
        "    let pairs: Vec<(str, Value)> = [(\"a\", Value.Array {{ field0: move items }}), (\"z\", Value.Null)]"
    );
    println!("    let m = Map<str, Value> {{ map: move pairs }}");
    println!("    assert {MAP}len(m) == {}", map.len());
    println!("    assert {MAP}is_empty(m) == {}", map.is_empty());
    map.sort_keys();
    println!("    {MAP}sort_keys(mut m)");
    let keys: Vec<_> = map.keys().collect();
    println!(
        "    assert m.map[0].0 == {:?} && m.map[1].0 == {:?}",
        keys[0], keys[1]
    );
    let mut cleared = map.clone();
    let mut value = Value::from(map).into_deserializer();
    value.sort_all_objects();
    println!("    let pass = {MAP}into_deserializer(move m)");
    println!("    let obj = value__Value_from_18(move pass)");
    println!("    value__Value_sort_all_objects(mut obj)");
    println!("    let restored = value__Value_into_deserializer(move obj)");
    println!(
        "    assert match restored {{ .Object {{ field0: o }} => o.map.len() == {}, _ => false }}",
        value.as_object().unwrap().len()
    );
    println!("}}");
    cleared.clear();
    println!("test \"JSON map clear\" {{");
    println!("    let pairs: Vec<(str, Value)> = [(\"a\", Value.Null)]");
    println!("    let m = Map<str, Value> {{ map: move pairs }}");
    println!("    {MAP}clear(mut m)");
    println!("    assert {MAP}len(m) == {}", cleared.len());
    println!("}}");
}

fn insertion() {
    let mut map = Map::new();
    println!("test \"JSON map insertion\" {{");
    println!("    let m = {MAP}new()");
    for (key, n) in [("z", 1u64), ("a", 2), ("é", 3), ("z", 4), ("", 5)] {
        let old = map.insert(key.into(), Value::from(n));
        let call = format!(
            "{MAP}insert(mut m, {key:?}, Value.Number {{ field0: number__Number_from_5({n}) }})"
        );
        match old {
            None => println!("    assert {call}.is_none()"),
            Some(old) => println!(
                "    assert match {call} {{ .Some(v) => value__Value_as_u64(v).unwrap_or(0) == {old}, .None => false }}"
            ),
        }
    }
    println!("    assert m.map.len() == {}", map.len());
    for (i, (key, value)) in map.iter().enumerate() {
        println!(
            "    assert m.map[{i}].0 == {key:?} && value__Value_as_u64(m.map[{i}].1).unwrap_or(0) == {value}"
        );
    }
    println!("}}");
}

fn variants() {
    let array = Encoder.serialize_tuple_variant("T", 0, "V", 0).unwrap();
    let array = SerializeTupleVariant::end(array).unwrap();
    let object = Encoder.serialize_struct_variant("T", 0, "V", 0).unwrap();
    let object = SerializeStructVariant::end(object).unwrap();
    for (name, fields, kind, inner, value) in [
        ("Tuple", "vec: []", "Array", "a.len()", array),
        (
            "Struct",
            "map: Map<str, Value> { map: [] }",
            "Object",
            "a.map.len()",
            object,
        ),
    ] {
        let (key, content) = value.as_object().unwrap().iter().next().unwrap();
        let len = content
            .as_array()
            .map_or_else(|| content.as_object().unwrap().len(), Vec::len);
        println!("test \"JSON {name} variant\" {{");
        println!("    let s = Serialize{name}Variant {{ name: \"V\", {fields} }}");
        println!(
            "    assert match (try value__ser__Serialize{name}Variant_end(move s)) {{ .Ok(v) => match v {{ .Object {{ field0: o }} => o.map.len() == 1 && o.map[0].0 == {key:?} && (match o.map[0].1 {{ .{kind} {{ field0: a }} => {inner} == {len}, _ => false }}), _ => false }}, _ => false }}"
        );
        println!("}}");
    }
}

pub fn compare() {
    let cases = [
        (Value::Null, "Value.Null"),
        (Value::Bool(true), "Value.Bool { field0: true }"),
        (Value::Bool(false), "Value.Bool { field0: false }"),
        (
            Value::from(-7),
            "Value.Number { field0: number__Number_from_9(-7) }",
        ),
        (
            Value::from(u64::MAX),
            "Value.Number { field0: number__Number_from_5(18446744073709551615) }",
        ),
        (
            Value::from(-0.0),
            "Value.Number { field0: Number { n: N.Float { field0: -0.0f64 } } }",
        ),
        (Value::from("é"), "Value.String { field0: \"é\" }"),
        (Value::Array(vec![]), "Value.Array { field0: [] }"),
        (
            Value::Object(Map::new()),
            "Value.Object { field0: Map<str, Value> { map: [] } }",
        ),
    ];
    for (i, (value, input)) in cases.into_iter().enumerate() {
        accessors(i, value, input);
    }
    println!("test \"JSON conversions\" {{");
    scalar("value__Value_default()", Value::default());
    scalar("value__Value_from_13(false)", Value::from(false));
    scalar(
        "value__Value_from_14(move \"test\")",
        Value::from("test".to_owned()),
    );
    scalar("value__Value_from_15(\"é\")", Value::from("é"));
    scalar(
        "value__Value_from_17(move number__Number_from_5(42))",
        Value::from(Number::from(42)),
    );
    println!("}}");
    println!("test \"JSON scalar serialization\" {{");
    serialize("bool", ", true", Encoder.serialize_bool(true).unwrap());
    serialize("char", ", 955", Encoder.serialize_char('λ').unwrap());
    serialize(
        "str",
        ", \"hello\"",
        Encoder.serialize_str("hello").unwrap(),
    );
    serialize("unit", "", Encoder.serialize_unit().unwrap());
    serialize("none", "", Encoder.serialize_none().unwrap());
    serialize(
        "unit_struct",
        ", \"T\"",
        Encoder.serialize_unit_struct("T").unwrap(),
    );
    serialize(
        "unit_variant",
        ", \"T\", 1, \"V\"",
        Encoder.serialize_unit_variant("T", 1, "V").unwrap(),
    );
    println!("}}");
    sequences();
    objects();
    insertion();
    variants();
}
