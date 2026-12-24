use serde_core::de::IntoDeserializer;
use serde_core::ser::{
    SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::{Map, Number, Value, value::Serializer as Encoder};

mod type_original {
    use core::fmt::{self, Display};
    use serde_json::Value;
    include!("json_type_original.rs");
}

const MAP: &str = "map__Map_alloc__string__String__value__Value__";

fn type_display_snapshots() {
    let cases = [
        (Value::Null, "Value.Null"),
        (Value::Bool(true), "Value.Bool { field0: true }"),
        (
            Value::from(-7),
            "Value.Number { field0: number__Number_from_9(-7) }",
        ),
        (Value::from("é"), "Value.String { field0: \"é\" }"),
        (Value::Array(vec![]), "Value.Array { field0: [] }"),
        (
            Value::Object(Map::new()),
            "Value.Object { field0: Map<str, Value> { map: [] } }",
        ),
    ];
    println!("test \"JSON index type display snapshots\" {{");
    for (value, input) in cases {
        let expected = format!("{}", type_original::Type(&value));
        println!(
            "    assert value__index__Type__a__fmt(Type {{ field0: {input} }}) == {expected:?}"
        );
    }
    println!("}}");
}

fn unexpected_snapshots() {
    fn invalid_kind(error: &str) -> &'static str {
        if error.starts_with("invalid type: null") {
            "unit"
        } else if error.starts_with("invalid type: boolean") {
            "bool"
        } else if error.starts_with("invalid type: integer `-") {
            "signed"
        } else if error.starts_with("invalid type: integer `") {
            "unsigned"
        } else if error.starts_with("invalid type: floating point") {
            "float"
        } else if error.starts_with("invalid type: string") {
            "str"
        } else if error.starts_with("invalid type: sequence") {
            "seq"
        } else if error.starts_with("invalid type: map") {
            "map"
        } else {
            panic!("unclassified invalid-type error: {error}")
        }
    }

    fn quoted_payload(error: &str) -> &str {
        error.split('`').nth(1).unwrap_or_else(|| panic!("missing payload in {error}"))
    }

    fn string_payload(error: &str) -> &str {
        error
            .split_once("string \"")
            .and_then(|(_, rest)| rest.rsplit_once('\"'))
            .map(|(text, _)| text)
            .unwrap_or_else(|| panic!("missing string payload in {error}"))
    }

    println!("test \"JSON unexpected reference snapshots\" {{");
    let numbers = [
        (
            Number::from(7u64),
            "number__Number_from_5(7)",
            "unsigned",
            7.0,
        ),
        (
            Number::from(-7i64),
            "number__Number_from_10(-7)",
            "signed",
            -7.0,
        ),
        (
            Number::from_f64(1.5f64).unwrap(),
            "Number { n: N.Float { field0: 1.5f64 } }",
            "float",
            1.5,
        ),
    ];
    for (index, (number, input, expected_kind, expected_value)) in numbers.iter().enumerate() {
        let error = serde_json::from_value::<bool>(Value::Number(number.clone()))
            .unwrap_err()
            .to_string();
        assert_eq!(invalid_kind(&error), *expected_kind);
        assert_eq!(quoted_payload(&error).parse::<f64>().unwrap(), *expected_value);
        println!("    let un{index} = number__Number_unexpected({input})");
        match *expected_kind {
            "unsigned" => println!("    assert match un{index} {{ .Unsigned {{ field0: x }} => x == 7, _ => false }}"),
            "signed" => println!("    assert match un{index} {{ .Signed {{ field0: x }} => x == (-7), _ => false }}"),
            "float" => println!("    assert match un{index} {{ .Float {{ field0: x }} => x == {expected_value}f64, _ => false }}"),
            _ => unreachable!(),
        }
    }

    let values = [
        (Value::Null, "Value.Null", "unit", ""),
        (Value::Bool(true), "Value.Bool { field0: true }", "bool", ""),
        (
            Value::Number(Number::from(-7i64)),
            "Value.Number { field0: number__Number_from_10(-7) }",
            "signed",
            "",
        ),
        (
            Value::from("é"),
            "Value.String { field0: \"é\" }",
            "str",
            "é",
        ),
        (Value::Array(vec![]), "Value.Array { field0: [] }", "seq", ""),
        (
            Value::Object(Map::new()),
            "Value.Object { field0: Map<str, Value> { map: [] } }",
            "map",
            "",
        ),
    ];
    for (index, (value, input, expected_kind, expected_text)) in values.iter().enumerate() {
        let error = if value.is_boolean() {
            serde_json::from_value::<u8>(value.clone()).unwrap_err().to_string()
        } else {
            serde_json::from_value::<bool>(value.clone()).unwrap_err().to_string()
        };
        assert_eq!(invalid_kind(&error), *expected_kind);
        if *expected_kind == "str" {
            assert_eq!(string_payload(&error), *expected_text);
        }
        if *expected_kind == "signed" {
            assert_eq!(quoted_payload(&error), "-7");
        }
        println!("    let uv{index} = value__Value_unexpected({input})");
        match *expected_kind {
            "unit" => println!("    assert match uv{index} {{ .Unit => true, _ => false }}"),
            "bool" => println!("    assert match uv{index} {{ .Bool {{ field0: x }} => x, _ => false }}"),
            "signed" => println!("    assert match uv{index} {{ .Signed {{ field0: x }} => x == (-7), _ => false }}"),
            "str" => println!("    assert match uv{index} {{ .Str {{ field0: x }} => x == {expected_text:?}, _ => false }}"),
            "seq" => println!("    assert match uv{index} {{ .Seq => true, _ => false }}"),
            "map" => println!("    assert match uv{index} {{ .Map => true, _ => false }}"),
            _ => unreachable!(),
        }
    }
    println!("}}");
}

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
    let mut copied = map.clone();
    copied.insert("b".into(), Value::Null);
    println!("    let dup = {MAP}clone(m)");
    println!("    dup.map.push((\"b\", Value.Null))");
    println!("    assert dup.map.len() == {} && {MAP}len(m) == {}", copied.len(), map.len());
    for (index, key) in ["a", "z", "b"].iter().enumerate() {
        let value = &copied[*key];
        println!(
            "    assert dup.map[{index}].0 == {key:?} && match (dup.map[{index}].1).clone() {{ .Null => {}, .Array {{ field0: a }} => a.len() == {}, _ => false }}",
            value.is_null(),
            value.as_array().map_or(usize::MAX, Vec::len)
        );
    }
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

fn recursive_snapshots() {
    use serde_core::de::IntoDeserializer;
    use serde_json::value::Index;

    let object = serde_json::json!({ "a": [true, 2u64], "z": { "x": "é" } });
    let array = serde_json::json!([null, { "a": 3u64 }, [true]]);
    println!("test \"JSON recursive object snapshots\" {{");
    println!(
        "    let inner_pairs: Vec<(str, Value)> = [(\"x\", Value.String {{ field0: \"é\" }})]"
    );
    println!("    let inner_map = Map<str, Value> {{ map: move inner_pairs }}");
    println!(
        "    let bool_items: Vec<Value> = [Value.Bool {{ field0: true }}, Value.Number {{ field0: number__Number_from_5(2) }}]"
    );
    println!(
        "    let object_pairs: Vec<(str, Value)> = [(\"a\", Value.Array {{ field0: move bool_items }}), (\"z\", Value.Object {{ field0: inner_map }})]"
    );
    println!("    let object_map = Map<str, Value> {{ map: move object_pairs }}");
    println!("    let obj = Value.Object {{ field0: (object_map).clone() }}");
    println!(
        "    assert value__Value_is_object(obj) == {}",
        object.is_object()
    );
    println!(
        "    assert value__Value_is_array(obj) == {}",
        object.is_array()
    );
    let object_map = object.as_object().unwrap();
    println!(
        "    assert __de_map__Map_alloc__string__String__value__Value__into_deserializer(object_map).map.len() == {}",
        object_map.into_deserializer().len()
    );
    let first = object_map.iter().next().unwrap();
    let first_array = first.1.as_array().unwrap();
    println!(
        "    assert match value__Value_as_object(obj) {{ .Some(m) => m.map.len() == {} && m.map[0].0 == {:?} && match (m.map[0].1).clone() {{ .Array {{ field0: a }} => a.len() == {} && match (a[0]).clone() {{ .Bool {{ field0: b }} => b == {}, _ => false }} && match (a[1]).clone() {{ .Number {{ field0: n }} => number__Number_as_u64(n).unwrap_or(0) == {}, _ => false }}, _ => false }}, _ => false }}",
        object_map.len(),
        first.0,
        first_array.len(),
        first_array[0].as_bool().unwrap(),
        first_array[1].as_u64().unwrap()
    );
    println!(
        "    assert value__Value_as_array(obj).is_none() == {}",
        object.as_array().is_none()
    );
    println!(
        "    assert usize_index_into(0, obj).is_none() == {}",
        0usize.index_into(&object).is_none()
    );
    println!(
        "    assert match map__Map_alloc__string__String__value__Value__get(object_map, \"a\") {{ .Some(x) => match x {{ .Array {{ field0: a }} => a.len() == {}, _ => false }}, _ => false }}",
        object_map.get("a").unwrap().as_array().unwrap().len()
    );
    println!(
        "    assert map__Map_alloc__string__String__value__Value__get(object_map, \"missing\").is_none() == {}",
        object_map.get("missing").is_none()
    );
    println!(
        "    assert map__Map_alloc__string__String__value__Value__contains_key(object_map, \"a\") == {}",
        object_map.contains_key("a")
    );
    println!(
        "    assert map__Map_alloc__string__String__value__Value__contains_key(object_map, \"missing\") == {}",
        object_map.contains_key("missing")
    );
    let (found_key, found_value) = object_map.get_key_value("z").unwrap();
    println!(
        "    assert match map__Map_alloc__string__String__value__Value__get_key_value(object_map, \"z\") {{ .Some(pair) => pair.0 == {:?} && match (pair.1).clone() {{ .Object {{ field0: o }} => o.map.len() == {}, _ => false }}, _ => false }}",
        found_key,
        found_value.as_object().unwrap().len()
    );
    println!(
        "    assert map__Map_alloc__string__String__value__Value__get_key_value(object_map, \"missing\").is_none() == {}",
        object_map.get_key_value("missing").is_none()
    );
    println!(
        "    assert match str_index_into(\"a\", obj) {{ .Some(x) => match x {{ .Array {{ field0: a }} => a.len() == {}, _ => false }}, _ => false }}",
        "a".index_into(&object).unwrap().as_array().unwrap().len()
    );
    println!(
        "    assert str_index_into(\"missing\", obj).is_none() == {}",
        "missing".index_into(&object).is_none()
    );
    let owned_key = String::from("a");
    println!(
        "    assert match alloc__string__String_index_into(\"a\", obj) {{ .Some(x) => match x {{ .Array {{ field0: a }} => a.len() == {}, _ => false }}, _ => false }}",
        owned_key
            .index_into(&object)
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    );
    println!(
        "    assert alloc__string__String_index_into(\"missing\", obj).is_none() == {}",
        String::from("missing").index_into(&object).is_none()
    );
    let mut removed = object.as_object().unwrap().clone();
    let removed_value = removed.remove("a").unwrap();
    println!(
        "    assert match map__Map_alloc__string__String__value__Value__remove(mut object_map, \"a\") {{ .Some(x) => match x {{ .Array {{ field0: a }} => a.len() == {}, _ => false }}, _ => false }}",
        removed_value.as_array().unwrap().len()
    );
    println!(
        "    assert map__Map_alloc__string__String__value__Value__contains_key(object_map, \"a\") == {}",
        removed.contains_key("a")
    );
    println!("    assert object_map.map.len() == {}", removed.len());
    let before_missing = removed.len();
    assert!(removed.remove("missing").is_none());
    println!(
        "    assert map__Map_alloc__string__String__value__Value__remove(mut object_map, \"missing\").is_none()"
    );
    println!("    assert object_map.map.len() == {}", removed.len());
    debug_assert_eq!(removed.len(), before_missing);
    let owned = object.clone().into_deserializer();
    println!("    let roundtrip = value__Value_into_deserializer(move obj)");
    println!(
        "    assert value__Value_is_object(roundtrip) == {}",
        owned.is_object()
    );
    println!(
        "    assert value__Value_is_object(__de_value__Value_into_deserializer(roundtrip)) == {}",
        (&object).into_deserializer().is_object()
    );
    println!("}}");

    println!("test \"JSON recursive array snapshots\" {{");
    println!(
        "    let small_pairs: Vec<(str, Value)> = [(\"a\", Value.Number {{ field0: number__Number_from_5(3) }})]"
    );
    println!("    let small_map = Map<str, Value> {{ map: move small_pairs }}");
    println!("    let nested_items: Vec<Value> = [Value.Bool {{ field0: true }}]");
    println!(
        "    let array_items: Vec<Value> = [Value.Null, Value.Object {{ field0: small_map }}, Value.Array {{ field0: move nested_items }}]"
    );
    println!("    let arr = Value.Array {{ field0: move array_items }}");
    println!(
        "    assert value__Value_is_array(arr) == {}",
        array.is_array()
    );
    println!(
        "    assert value__Value_is_object(arr) == {}",
        array.is_object()
    );
    println!(
        "    assert value__Value_as_object(arr).is_none() == {}",
        array.as_object().is_none()
    );
    let rust_array = array.as_array().unwrap();
    println!(
        "    assert match value__Value_as_array(arr) {{ .Some(a) => a.len() == {} && match (a[0]).clone() {{ .Null => true, _ => false }} && match (a[1]).clone() {{ .Object {{ field0: o }} => o.map.len() == {} && match (o.map[0].1).clone() {{ .Number {{ field0: n }} => number__Number_as_u64(n).unwrap_or(0) == {}, _ => false }}, _ => false }} && match (a[2]).clone() {{ .Array {{ field0: nested }} => nested.len() == {} && match (nested[0]).clone() {{ .Bool {{ field0: b }} => b == {}, _ => false }}, _ => false }}, _ => false }}",
        rust_array.len(),
        rust_array[1].as_object().unwrap().len(),
        rust_array[1]["a"].as_u64().unwrap(),
        rust_array[2].as_array().unwrap().len(),
        rust_array[2][0].as_bool().unwrap()
    );
    for index in [0usize, 1, 2, 3] {
        match index.index_into(&array) {
            Some(Value::Null) => println!(
                "    assert match usize_index_into({index}, arr) {{ .Some(x) => match x {{ .Null => true, _ => false }}, _ => false }}"
            ),
            Some(Value::Object(found)) => println!(
                "    assert match usize_index_into({index}, arr) {{ .Some(x) => match x {{ .Object {{ field0: o }} => o.map.len() == {}, _ => false }}, _ => false }}",
                found.len()
            ),
            Some(Value::Array(found)) => println!(
                "    assert match usize_index_into({index}, arr) {{ .Some(x) => match x {{ .Array {{ field0: a }} => a.len() == {}, _ => false }}, _ => false }}",
                found.len()
            ),
            Some(_) => unreachable!(),
            None => println!("    assert usize_index_into({index}, arr).is_none()"),
        }
    }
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

fn equality_snapshots() {
    fn blood_string(text: &str) -> String {
        format!("Value.String {{ field0: {text:?} }}")
    }

    println!("test \"JSON string partial equality\" {{");
    for (case, text) in ["", "abc", "é", "a\n b"].into_iter().enumerate() {
        let value = Value::from(text);
        let input = blood_string(text);
        let wrong = blood_string("other");
        for (suffix, expected) in [("eq", value == *text), ("ne", value != *text)] {
            let _ = (suffix, expected);
        }
        println!("    let s{case} = {input}");
        println!(
            "    assert value__Value_eq(s{case}, {text:?}) == {}",
            value == *text
        );
        println!(
            "    assert value__Value_eq_2(s{case}, {text:?}) == {}",
            value == text
        );
        println!("    assert str_eq({text:?}, s{case}) == {}", *text == value);
        println!("    assert _str_eq({text:?}, s{case}) == {}", text == value);
        println!(
            "    assert value__Value_eq_3(s{case}, {text:?}) == {}",
            value == text.to_owned()
        );
        println!(
            "    assert alloc__string__String_eq({text:?}, s{case}) == {}",
            text.to_owned() == value
        );
        println!(
            "    assert value__Value_eq(s{case}, \"other\") == {}",
            value == *"other"
        );
        let nonstring = Value::Bool(true);
        println!(
            "    assert value__Value_eq(Value.Bool {{ field0: true }}, {text:?}) == {}",
            nonstring == *text
        );
        let _ = wrong;
    }
    println!("}}");

    println!("test \"JSON float partial equality\" {{");
    for (case, value, other) in [
        (0, 1.5f32, 1.5f32),
        (1, 1.5f32, 1.25f32),
        (2, -0.0f32, 0.0f32),
        (3, 1.0e20f32, 1.0e20f32),
    ] {
        let json = Value::from(value);
        let blood = format!(
            "Value.Number {{ field0: Number {{ n: N.Float {{ field0: {:?}f64 }} }} }}",
            f64::from(value)
        );
        println!("    let f{case} = {blood}");
        println!(
            "    assert value__Value_eq_14(f{case}, {other:?}f32) == {}",
            json == other
        );
        println!(
            "    assert f32_eq({other:?}f32, f{case}) == {}",
            other == json
        );
        println!(
            "    assert __a_value__Value_eq_11(f{case}, {other:?}f32) == {}",
            (&json) == other
        );
        println!(
            "    assert __a_mut_value__Value_eq_11(f{case}, {other:?}f32) == {}",
            (&mut json.clone()) == other
        );
        println!(
            "    assert value__Value_eq_14(Value.Bool {{ field0: true }}, {other:?}f32) == {}",
            Value::Bool(true) == other
        );
    }
    for (case, value, other) in [
        (0, 1.5f64, 1.5f64),
        (1, 1.5f64, 1.25f64),
        (2, -0.0f64, 0.0f64),
        (3, 1.0e300f64, 1.0e300f64),
    ] {
        let json = Value::from(value);
        let blood = format!(
            "Value.Number {{ field0: Number {{ n: N.Float {{ field0: {:?}f64 }} }} }}",
            value
        );
        println!("    let d{case} = {blood}");
        println!(
            "    assert value__Value_eq_15(d{case}, {other:?}f64) == {}",
            json == other
        );
        println!(
            "    assert f64_eq({other:?}f64, d{case}) == {}",
            other == json
        );
        println!(
            "    assert __a_value__Value_eq_12(d{case}, {other:?}f64) == {}",
            (&json) == other
        );
        println!(
            "    assert __a_mut_value__Value_eq_12(d{case}, {other:?}f64) == {}",
            (&mut json.clone()) == other
        );
        println!(
            "    assert value__Value_eq_15(Value.Bool {{ field0: true }}, {other:?}f64) == {}",
            Value::Bool(true) == other
        );
    }
    for (case, n, other) in [(0u64, 1u64, 1.0f32), (1, 16_777_217, 16_777_216.0)] {
        let json = Value::from(n);
        println!("    let if{case} = Value.Number {{ field0: Number {{ n: N.PosInt {{ field0: {n} }} }} }}");
        println!("    assert value__Value_eq_14(if{case}, {other:?}f32) == {}", json == other);
        println!("    assert f32_eq({other:?}f32, if{case}) == {}", other == json);
        println!("    assert __a_value__Value_eq_11(if{case}, {other:?}f32) == {}", (&json) == other);
        println!("    assert __a_mut_value__Value_eq_11(if{case}, {other:?}f32) == {}", (&mut json.clone()) == other);
    }
    let overflow32 = Value::from(1.0e300f64);
    println!("    let of32 = Value.Number {{ field0: Number {{ n: N.Float {{ field0: 1e300f64 }} }} }}");
    println!("    assert value__Value_eq_14(of32, f32.from_bits(2139095040)) == {}", overflow32 == f32::INFINITY);
    println!("    assert f32_eq(f32.from_bits(2139095040), of32) == {}", f32::INFINITY == overflow32);
    let max_u64 = Value::from(u64::MAX);
    println!("    let iu64 = Value.Number {{ field0: Number {{ n: N.PosInt {{ field0: {} }} }} }}", u64::MAX);
    println!("    assert value__Value_eq_15(iu64, {:?}f64) == {}", u64::MAX as f64, max_u64 == (u64::MAX as f64));
    println!("    assert f64_eq({:?}f64, iu64) == {}", u64::MAX as f64, (u64::MAX as f64) == max_u64);
    let min_i64 = Value::from(i64::MIN);
    println!("    let ii64 = Value.Number {{ field0: Number {{ n: N.NegInt {{ field0: {} }} }} }}", i64::MIN);
    println!("    assert value__Value_eq_15(ii64, {:?}f64) == {}", i64::MIN as f64, min_i64 == (i64::MIN as f64));
    println!("    assert f64_eq({:?}f64, ii64) == {}", i64::MIN as f64, (i64::MIN as f64) == min_i64);
    println!("}}");
}

pub fn compare() {
    equality_snapshots();
    type_display_snapshots();
    unexpected_snapshots();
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
    recursive_snapshots();
    insertion();
    variants();
}
