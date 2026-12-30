import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StructVariantWriteback(unittest.TestCase):
    def test_copies_commit_on_success_and_early_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "writeback.rs"
            source.write_text("""
pub enum E { A { x: Option<u8>, y: u8 }, B }
fn fail() -> Result<u8, u8> { Err(7) }
pub fn mutate_then_fail(e: &mut E) -> Result<(), u8> {
    match e {
        E::A { x, .. } => { *x = Some(1); fail()?; Ok(()) }
        _ => Ok(()),
    }
}
pub fn mutate_both_then_fail(e: &mut E) -> Result<(), u8> {
    match e {
        E::A { x, y } => { *x = Some(2); *y += 3; fail()?; Ok(()) }
        _ => Ok(()),
    }
}
pub fn early_fail(e: &mut E) -> Result<(), u8> {
    match e {
        E::A { x, .. } => { fail()?; *x = Some(4); Ok(()) }
        _ => Ok(()),
    }
}
pub fn take(e: &mut E) -> u8 {
    match e {
        E::A { x, .. } => x.take().unwrap_or(9),
        _ => 0,
    }
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    let mut e = E::A { x: None, y: 5 };
    assert_eq!(mutate_then_fail(&mut e), Err(7));
    assert!(matches!(e, E::A { x: Some(1), y: 5 }));
    assert_eq!(mutate_both_then_fail(&mut e), Err(7));
    assert!(matches!(e, E::A { x: Some(2), y: 8 }));
    assert_eq!(take(&mut e), 2);
    assert!(matches!(e, E::A { x: None, y: 8 }));
    assert_eq!(early_fail(&mut e), Err(7));
    assert!(matches!(e, E::A { x: None, y: 8 }));
    let mut b = E::B;
    assert_eq!(mutate_then_fail(&mut b), Ok(()));
    assert!(matches!(b, E::B));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("mutate_then_fail", "mutate_both_then_fail", "early_fail", "take"):
                self.assertIsNone(todos[name], name)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "checkdb"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            (port / "writeback_test.blood").write_text("""namespace baport
test "struct variant field copies write back exactly once" {
    let e = E.A { x: Option<u8>.None, y: 5 }
    let r = try mutate_then_fail(mut e)
    assert match r { .Err(err) => err.value == 7, .Ok(_) => false }
    assert match e { .A { x: x, y: y } => x == Option<u8>.Some(1) && y == 5, _ => false }
    let r2 = try mutate_both_then_fail(mut e)
    assert match r2 { .Err(err) => err.value == 7, .Ok(_) => false }
    assert match e { .A { x: x, y: y } => x == Option<u8>.Some(2) && y == 8, _ => false }
    assert take(mut e) == 2
    assert match e { .A { x: x, y: y } => x == Option<u8>.None && y == 8, _ => false }
    let r3 = try early_fail(mut e)
    assert match r3 { .Err(err) => err.value == 7, .Ok(_) => false }
    assert match e { .A { x: x, y: y } => x == Option<u8>.None && y == 8, _ => false }
    let b = E.B
    let rb = try mutate_then_fail(mut b)
    assert match rb { .Ok(_) => true, .Err(_) => false }
    assert match b { .B => true, _ => false }
}
""")
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nativedb"],
                cwd=port, check=True, env=env,
            )

    def test_alias_escapes_and_owner_overlap_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "negative.rs"
            source.write_text("""
pub enum E { A { x: Option<u8>, y: u8 }, B }
fn update(x: &mut Option<u8>) { *x = Some(3); }
pub fn indirect(e: &mut E) {
    match e { E::A { x, .. } => update(x), _ => {} }
}
pub fn escape(e: &mut E) {
    match e { E::A { x, .. } => { let alias = &mut *x; *alias = Some(4); }, _ => {} }
}
pub fn owner(e: &mut E) {
    match e { E::A { x, .. } => { *x = Some(1); let _z = matches!(e, E::B); }, _ => {} }
}
pub fn valid() -> i32 { 1 }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("indirect", "escape", "owner"):
                self.assertEqual(todos[name], "mutable pattern alias", name)
            self.assertIsNone(todos["valid"])

    def test_serde_serialize_map_state_after_errors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            serde_json = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"))
            if not (serde_json / "Cargo.toml").is_file():
                self.skipTest("requires the pinned serde_json checkout")
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""[package]
name = "serialize-map-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
serde_json = {{ path = "{serde_json.as_posix()}" }}
serde = {{ version = "1", features = ["derive"] }}
""")
            (oracle / "src/main.rs").write_text(r"""use serde::Serialize;
use serde::ser::{Error as _, SerializeMap};
use serde_json::Value;
use std::panic::{catch_unwind, AssertUnwindSafe};

struct Fail;
impl Serialize for Fail {
    fn serialize<S>(&self, _: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        Err(S::Error::custom("bad"))
    }
}
struct KeyDriver;
impl Serialize for KeyDriver {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_key("old")?;
        assert!(map.serialize_key(&Fail).is_err());
        map.serialize_value("v")?;
        map.end()
    }
}
struct ValueDriver;
impl Serialize for ValueDriver {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_key("k")?;
        assert!(map.serialize_value(&Fail).is_err());
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = map.serialize_value("later");
        })).is_err();
        assert!(panicked);
        map.serialize_key("k2")?;
        map.serialize_value("v2")?;
        map.end()
    }
}
fn main() {
    let key = serde_json::to_value(KeyDriver).unwrap();
    assert_eq!(key.pointer("/old").and_then(Value::as_str), Some("v"));
    let value = serde_json::to_value(ValueDriver).unwrap();
    assert_eq!(value.pointer("/k2").and_then(Value::as_str), Some("v2"));
    assert_eq!(value.pointer("/k"), None);
}
""")
            subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline", "--manifest-path", oracle / "Cargo.toml"],
                check=True,
            )
            port = root / "port"
            subprocess.run([*CLI, serde_json / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["value__ser__SerializeMap_serialize_key"])
            self.assertIsNone(todos["value__ser__SerializeMap_serialize_value"])
            (port / "serialize_map_test.blood").write_text("""namespace baport

impl BaTrait_serde_Serialize for str {
    fn serialize_value__ser__MapKeySerializer(arg0: Self, move arg1: MapKeySerializer_2) -> std.Result<str, Error> {
        match (try value__ser__MapKeySerializer_serialize_str(move arg1, arg0)) { .Ok(value) => .Ok(value), .Err(err) => .Err(err.value) }
    }
    fn serialize_value__ser__Serializer(arg0: Self, move arg1: Serializer_2) -> std.Result<Value, Error> {
        match (try value__ser__Serializer_serialize_str(move arg1, arg0)) { .Ok(value) => .Ok(value), .Err(err) => .Err(err.value) }
    }
}

pub struct BadKey {}
impl BaTrait_serde_Serialize for BadKey {
    fn serialize_value__ser__MapKeySerializer(arg0: Self, move arg1: MapKeySerializer_2) -> std.Result<str, Error> {
        .Err(error__Error_custom_2("bad key"))
    }
    fn serialize_value__ser__Serializer(arg0: Self, move arg1: Serializer_2) -> std.Result<Value, Error> {
        .Err(error__Error_custom_2("bad value"))
    }
}

test "serialize map key value state" {
    let ser = value__ser__Serializer_serialize_map(move Serializer_2 {}, Option<u64>.None)?
    value__ser__SerializeMap_serialize_key<str>(mut ser, "k")?
    assert match ser { .Map { next_key: key, .. } => key == Option<str>.Some("k") }
    value__ser__SerializeMap_serialize_value<str>(mut ser, "v")?
    assert match ser { .Map { next_key: key, map: map } => key == Option<str>.None && map__Map_alloc__string__String__value__Value__contains_key(map, "k") }
    let out = value__ser__SerializeMap_end(move ser)?
    assert match out { .Object { field0: map } => match map__Map_alloc__string__String__value__Value__get(map, "k") { .Some(v) => value__Value_as_str(v).unwrap_or("") == "v", .None => false }, _ => false }
}

test "serialize map failure state" {
    let empty = map__Map_alloc__string__String__value__Value__new()
    let badkey = SerializeMap.Map { map: empty, next_key: Option<str>.Some("old") }
    let r = try value__ser__SerializeMap_serialize_key<BadKey>(mut badkey, BadKey {})
    assert match r { .Err(_) => true, .Ok(_) => false }
    assert match badkey { .Map { next_key: key, .. } => key == Option<str>.Some("old") }

    let empty2 = map__Map_alloc__string__String__value__Value__new()
    let badvalue = SerializeMap.Map { map: empty2, next_key: Option<str>.Some("k") }
    let r2 = try value__ser__SerializeMap_serialize_value<BadKey>(mut badvalue, BadKey {})
    assert match r2 { .Err(_) => true, .Ok(_) => false }
    assert match badvalue { .Map { next_key: key, map: map } => key == Option<str>.None && map.map.len() == 0 }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nativedb"],
                cwd=port, check=True, env=env,
            )
