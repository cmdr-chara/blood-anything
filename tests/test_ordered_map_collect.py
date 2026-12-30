import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"

SOURCE = r"""
use std::collections::BTreeMap;

pub struct Table { map: BTreeMap<String, u32> }
impl FromIterator<(String, u32)> for Table {
    fn from_iter<T>(iter: T) -> Self where T: IntoIterator<Item = (String, u32)> {
        Table { map: FromIterator::from_iter(iter) }
    }
}

pub struct Custom { map: BTreeMap<String, u32> }
impl FromIterator<(String, u32)> for Custom {
    fn from_iter<T>(iter: T) -> Self where T: IntoIterator<Item = (String, u32)> {
        let mut map = BTreeMap::new();
        for (k, v) in iter { map.insert(k, v + 1); }
        Custom { map }
    }
}

pub struct TextStream { pub index: u32 }
impl Iterator for TextStream {
    type Item = (String, u32);
    fn next(&mut self) -> Option<Self::Item> {
        self.index += 1;
        if self.index > 4 { return None; }
        let key = if self.index % 2 == 0 { "b".to_string() } else { "a".to_string() };
        Some((key, self.index))
    }
}
pub struct TextSource { pub start: u32 }
impl IntoIterator for TextSource {
    type Item = (String, u32);
    type IntoIter = TextStream;
    fn into_iter(self) -> TextStream { TextStream { index: self.start } }
}

pub fn collect_plain(pairs: Vec<(String, u32)>) -> BTreeMap<String, u32> {
    pairs.into_iter().collect()
}
pub fn collect_table(pairs: Vec<(String, u32)>) -> Table {
    pairs.into_iter().collect()
}
pub fn collect_custom(pairs: Vec<(String, u32)>) -> Custom {
    pairs.into_iter().collect()
}
pub fn collect_shifted<I: IntoIterator<Item = (String, u32)>>(iter: I, shift: u32) -> Table {
    iter.into_iter().map(|(k, v)| (k, v + shift)).collect()
}
pub fn direct_map<T: IntoIterator<Item = (String, u32)>>(iter: T) -> BTreeMap<String, u32> {
    FromIterator::from_iter(iter)
}

#[derive(PartialEq, Eq, PartialOrd)]
pub struct CustomKey(pub u32);
impl Ord for CustomKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn custom_keyed<T: IntoIterator<Item = (CustomKey, u32)>>(iter: T) -> BTreeMap<CustomKey, u32> {
    FromIterator::from_iter(iter)
}

pub fn extend_plain<T: IntoIterator<Item = (String, u32)>>(map: &mut BTreeMap<String, u32>, iter: T) {
    map.extend(iter)
}
pub fn extend_table<T: IntoIterator<Item = (String, u32)>>(table: &mut Table, iter: T) {
    table.map.extend(iter)
}
pub fn extend_custom_key<T: IntoIterator<Item = (CustomKey, u32)>>(map: &mut BTreeMap<CustomKey, u32>, iter: T) {
    map.extend(iter)
}

impl<'a> IntoIterator for &'a TextSource {
    type Item = (String, u32);
    type IntoIter = TextStream;
    fn into_iter(self) -> TextStream { TextStream { index: self.start + 10 } }
}
pub fn extend_borrowed(map: &mut BTreeMap<String, u32>, iter: &TextSource) {
    map.extend(iter)
}

pub fn select<F: FnMut(&String, &mut u32) -> bool>(map: &mut BTreeMap<String, u32>, f: F) {
    map.retain(f)
}
pub fn select_nonempty(map: &mut BTreeMap<String, u32>) -> u32 {
    let mut count = 0;
    select(map, |key, value| {
        count += 1;
        *value += count;
        !key.is_empty()
    });
    count
}
pub fn reused<F: FnMut(&String, &mut u32) -> bool>(map: &mut BTreeMap<String, u32>, mut f: F) {
    map.retain(&mut f);
    map.retain(f);
}
pub fn private_counter(map: &mut BTreeMap<String, u32>, mut count: u32) -> u32 {
    select(map, move |_, value| {
        count += 1;
        *value = count;
        true
    });
    count
}
pub struct Noisy { pub value: u32 }
impl Drop for Noisy {
    fn drop(&mut self) { eprintln!("drop"); }
}
pub fn observable_drop<F: FnMut(&String, &mut Noisy) -> bool>(map: &mut BTreeMap<String, Noisy>, f: F) {
    map.retain(f);
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OrderedMapCollect(unittest.TestCase):
    def translate(self, root: Path):
        source = root / "collect_map.rs"
        source.write_text(SOURCE)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
        return port, json.loads((port / "translation.json").read_text())

    def test_ordered_map_collect_and_transparent_wrapper(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root)
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "TextStream_next",
                "TextSource_into_iter",
                "collect_plain",
                "collect_table",
                "collect_shifted",
                "direct_map",
                "Table_from_iter",
                "extend_plain",
                "extend_table",
                "select",
                "select_nonempty",
            ):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("reused", "private_counter", "observable_drop"):
                self.assertIsNotNone(items[name]["todo"], name)
            self.assertEqual(items["collect_custom"]["todo"], "collect target")
            self.assertEqual(items["custom_keyed"]["todo"], "ordered map from_iter item")
            self.assertEqual(items["extend_custom_key"]["todo"], "ordered map extend item")
            self.assertEqual(items["extend_borrowed"]["todo"], "ordered map extend source")
            generated = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_IntoIterator<(str, u32), TextStream> for TextSource", generated)
            self.assertIn("let baAcc", generated)
            self.assertIn("Table { map:", generated)

            (port / "generic_test.blood").write_text(r"""namespace baport

test "ordered collect direct generic" {
    assert collect_plain([("b", 1), ("a", 2), ("b", 3)]) == [("a", 2), ("b", 3)]
    assert collect_plain([]) == []
    let table = collect_table([("b", 1), ("a", 2), ("b", 3)])
    assert table.map == [("a", 2), ("b", 3)]
    let shifted = collect_shifted<TextStream, TextSource>(TextSource { start: 0u32 }, 20u32)
    assert shifted.map == [("a", 23u32), ("b", 24u32)]
    let empty = collect_shifted<TextStream, TextSource>(TextSource { start: 4u32 }, 20u32)
    assert empty.map == []
    let direct = direct_map<TextStream, TextSource>(TextSource { start: 0u32 })
    assert direct == [("a", 3u32), ("b", 4u32)]
    assert direct_map<TextStream, TextSource>(TextSource { start: 4u32 }) == []
    let direct_table = Table_from_iter<TextStream, TextSource>(TextSource { start: 0u32 })
    assert direct_table.map == [("a", 3u32), ("b", 4u32)]
    let extended: std.Vec<(str, u32)> = [("a", 1u32), ("b", 1u32)]
    extend_plain<TextStream, TextSource>(mut extended, TextSource { start: 0u32 })
    assert extended == [("a", 3u32), ("b", 4u32)]
    let table_extend = Table { map: [("a", 1u32), ("b", 1u32)] }
    extend_table<TextStream, TextSource>(mut table_extend, TextSource { start: 0u32 })
    assert table_extend.map == [("a", 3u32), ("b", 4u32)]
    extend_table<TextStream, TextSource>(mut table_extend, TextSource { start: 4u32 })
    assert table_extend.map == [("a", 3u32), ("b", 4u32)]
}
test "retain forwards mutable value and counter" {
    let m: Vec<(str, u32)> = [("", 1), ("a", 2), ("b", 4)]
    assert select_nonempty(mut m) == 3
    assert m == [("a", 4u32), ("b", 7u32)]
    select(mut m, { (key: str, mut value: u32) -> bool => { value += 1; key == "b" } })
    assert m == [("b", 8u32)]
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "generic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0",
                          runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    let plain = collect_plain(vec![
        ("b".to_string(), 1),
        ("a".to_string(), 2),
        ("b".to_string(), 3),
    ]);
    println!("{} {}", plain.len(), plain["b"]);
    let table = collect_table(vec![
        ("b".to_string(), 1),
        ("a".to_string(), 2),
        ("b".to_string(), 3),
    ]);
    println!("{} {}", table.map.len(), table.map["b"]);
    let shifted = collect_shifted(TextSource { start: 0 }, 20);
    let empty = collect_shifted(TextSource { start: 4 }, 20);
    println!("{} {} {} {}", shifted.map["a"], shifted.map["b"], shifted.map.len(), empty.map.len());
    let direct = direct_map(TextSource { start: 0 });
    let direct_empty = direct_map(TextSource { start: 4 });
    let direct_table = <Table as FromIterator<_>>::from_iter(TextSource { start: 0 });
    println!("{} {} {} {} {}", direct["a"], direct["b"], direct_empty.len(), direct_table.map["a"], direct_table.map["b"]);
    let mut extended = BTreeMap::from([
        ("a".to_string(), 1u32),
        ("b".to_string(), 1u32),
    ]);
    extend_plain(&mut extended, TextSource { start: 0 });
    println!("{} {}", extended["a"], extended["b"]);
    let mut table_extend = Table { map: extended.clone() };
    extend_table(&mut table_extend, TextSource { start: 4 });
    println!("{} {} {}", table_extend.map.len(), table_extend.map["a"], table_extend.map["b"]);
    let mut m = BTreeMap::from([("".into(), 1), ("a".into(), 2), ("b".into(), 4)]);
    assert_eq!(select_nonempty(&mut m), 3);
    assert_eq!(m, BTreeMap::from([("a".into(), 4), ("b".into(), 7)]));
    select(&mut m, |key, value| { *value += 1; key == "b" });
    assert_eq!(m, BTreeMap::from([("b".into(), 8)]));
}
""")
            binary = root / "oracle-bin"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "2 3\n2 3\n23 24 2 0\n3 4 0 3 4\n3 4\n2 3 4\n")

            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
    def test_real_serde_json_object_from_iter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["value__Value_from_iter_2"]["todo"])
            self.assertIsNone(items["map__Map_alloc__string__String__value__Value__from_iter"]["todo"])
            self.assertIsNone(items["map__Map_alloc__string__String__value__Value__retain"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("while baCollectMapAt", generated)
            self.assertIn("move baCollectMapOld", generated)
            self.assertIn("impl BaTrait_core_convert_Into<Value> for bool", generated)

            (port / "object_from_iter_test.blood").write_text(r"""namespace baport

@derive(Copy)
struct CopyKey { n: u64 }
impl BaTrait_core_clone_Clone for CopyKey {
    fn clone_op(arg0: Self) -> Self { arg0 }
}
impl BaTrait_core_convert_Into<str> for CopyKey {
    fn into_T(move arg0: Self) -> str {
        if arg0.n == 1u64 { "b" } else { "a" }
    }
}

struct PairStream { index: u64 }
@derive(Copy)
struct PairSource { start: u64 }
impl BaTrait_core_clone_Clone for PairSource {
    fn clone_op(arg0: Self) -> Self { arg0 }
}

impl BaTrait_core_iter_Iterator<(CopyKey, bool)> for PairStream {
    fn next(mut arg0: Self) -> Option<(CopyKey, bool)> {
        arg0.index += 1
        if arg0.index == 1 { .Some((CopyKey { n: 1u64 }, true)) }
        else if arg0.index == 2 { .Some((CopyKey { n: 2u64 }, false)) }
        else if arg0.index == 3 { .Some((CopyKey { n: 1u64 }, false)) }
        else { .None }
    }
}
impl BaTrait_core_iter_IntoIterator<(CopyKey, bool), PairStream> for PairSource {
    fn into_iter(move arg0: Self) -> PairStream { PairStream { index: arg0.start } }
    fn into_iter_next(mut arg0: PairStream) -> Option<(CopyKey, bool)> {
        BaTrait_core_iter_Iterator.next(mut arg0)
    }
}

test "serde object from_iter sorted duplicate keys" {
    let out = value__Value_from_iter_2<CopyKey, bool, PairStream, PairSource>(PairSource { start: 0u64 })
    assert match out {
        .Object { field0: map } =>
            map.map.len() == 2
            && map.map[0].0 == "a"
            && map.map[1].0 == "b"
            && match map.map[0].1 { .Bool { field0: value } => !value, _ => false }
            && match map.map[1].1 { .Bool { field0: value } => !value, _ => false },
        _ => false,
    }
    let empty = value__Value_from_iter_2<CopyKey, bool, PairStream, PairSource>(PairSource { start: 3u64 })
    assert match empty { .Object { field0: map } => map.map.len() == 0, _ => false }
}

struct RawPairStream { index: u64 }
struct RawPairSource { start: u64 }

impl BaTrait_core_iter_Iterator<(str, Value)> for RawPairStream {
    fn next(mut arg0: Self) -> Option<(str, Value)> {
        arg0.index += 1
        if arg0.index == 1 { .Some(("b", Value.Bool { field0: true })) }
        else if arg0.index == 2 { .Some(("a", Value.Bool { field0: false })) }
        else if arg0.index == 3 { .Some(("b", Value.Bool { field0: false })) }
        else { .None }
    }
}
impl BaTrait_core_iter_IntoIterator<(str, Value), RawPairStream> for RawPairSource {
    fn into_iter(move arg0: Self) -> RawPairStream { RawPairStream { index: arg0.start } }
    fn into_iter_next(mut arg0: RawPairStream) -> Option<(str, Value)> {
        BaTrait_core_iter_Iterator.next(mut arg0)
    }
}

test "serde direct map from_iter sorted duplicate keys" {
    let out = map__Map_alloc__string__String__value__Value__from_iter<RawPairStream, RawPairSource>(RawPairSource { start: 0u64 })
    assert out.map.len() == 2
    assert out.map[0].0 == "a"
    assert out.map[1].0 == "b"
    assert match out.map[0].1 { .Bool { field0: value } => !value, _ => false }
    assert match out.map[1].1 { .Bool { field0: value } => !value, _ => false }
    let empty = map__Map_alloc__string__String__value__Value__from_iter<RawPairStream, RawPairSource>(RawPairSource { start: 3u64 })
    assert empty.map.len() == 0
}

test "serde direct map extend sorted duplicate keys" {
    let initial: std.Vec<(str, Value)> = [
        ("a", Value.Bool { field0: true }),
        ("z", Value.Bool { field0: true }),
    ]
    let target = Map { map: initial }
    map__Map_alloc__string__String__value__Value__extend<RawPairStream, RawPairSource>(mut target, RawPairSource { start: 0u64 })
    assert target.map.len() == 3
    assert target.map[0].0 == "a"
    assert target.map[1].0 == "b"
    assert target.map[2].0 == "z"
    assert match target.map[0].1 { .Bool { field0: value } => !value, _ => false }
    assert match target.map[1].1 { .Bool { field0: value } => !value, _ => false }
    assert match target.map[2].1 { .Bool { field0: value } => value, _ => false }
    map__Map_alloc__string__String__value__Value__extend<RawPairStream, RawPairSource>(mut target, RawPairSource { start: 3u64 })
    assert target.map.len() == 3
    assert target.map[0].0 == "a"
    let count = 0u64
    map__Map_alloc__string__String__value__Value__retain(mut target, { (key: str, mut value: Value) -> bool => {
        count += 1
        value = Value.Bool { field0: count != 3 }
        key == "z"
    } })
    assert count == 3
    assert target.map.len() == 1 && target.map[0].0 == "z"
    assert match target.map[0].1 { .Bool { field0: value } => !value, _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "json-db"), "test", "--engine", "native", "object_from_iter_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0",
                          runtime.stdout + runtime.stderr)

            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "oracle"\nversion = "0.0.0"\nedition = "2024"\n\n'
                '[dependencies]\nserde_json = { path = "' + SERDE_JSON_ROOT.as_posix() + '" }\n'
            )
            (oracle_dir / "src/main.rs").write_text(r"""#[derive(Clone, Copy)]
struct CopyKey(u64);
impl Into<String> for CopyKey {
    fn into(self) -> String {
        if self.0 == 1 { "b".to_string() } else { "a".to_string() }
    }
}
struct PairSource { start: u64 }
struct PairStream { index: u64 }
impl IntoIterator for PairSource {
    type Item = (CopyKey, bool);
    type IntoIter = PairStream;
    fn into_iter(self) -> PairStream { PairStream { index: self.start } }
}
impl Iterator for PairStream {
    type Item = (CopyKey, bool);
    fn next(&mut self) -> Option<Self::Item> {
        self.index += 1;
        match self.index {
            1 => Some((CopyKey(1), true)),
            2 => Some((CopyKey(2), false)),
            3 => Some((CopyKey(1), false)),
            _ => None,
        }
    }
}
struct RawPairSource { start: u64 }
struct RawPairStream { index: u64 }
impl IntoIterator for RawPairSource {
    type Item = (String, serde_json::Value);
    type IntoIter = RawPairStream;
    fn into_iter(self) -> RawPairStream { RawPairStream { index: self.start } }
}
impl Iterator for RawPairStream {
    type Item = (String, serde_json::Value);
    fn next(&mut self) -> Option<Self::Item> {
        self.index += 1;
        match self.index {
            1 => Some(("b".to_string(), serde_json::Value::Bool(true))),
            2 => Some(("a".to_string(), serde_json::Value::Bool(false))),
            3 => Some(("b".to_string(), serde_json::Value::Bool(false))),
            _ => None,
        }
    }
}
fn main() {
    let out = serde_json::Value::from_iter(PairSource { start: 0 });
    let serde_json::Value::Object(map) = out else { panic!("not object") };
    let entries: Vec<_> = map.iter().collect();
    let first = entries[0].0 == "a" && matches!(entries[0].1, serde_json::Value::Bool(false));
    let second = entries[1].0 == "b" && matches!(entries[1].1, serde_json::Value::Bool(false));
    let empty = serde_json::Value::from_iter(PairSource { start: 3 });
    let serde_json::Value::Object(empty_map) = empty else { panic!("not object") };
    println!("{} {} {} {}", map.len(), first, second, empty_map.len());
    let direct = <serde_json::Map<String, serde_json::Value> as FromIterator<(String, serde_json::Value)>>::from_iter(RawPairSource { start: 0 });
    let direct_entries: Vec<_> = direct.iter().collect();
    let direct_first = direct_entries[0].0 == "a" && matches!(direct_entries[0].1, serde_json::Value::Bool(false));
    let direct_second = direct_entries[1].0 == "b" && matches!(direct_entries[1].1, serde_json::Value::Bool(false));
    let direct_empty = <serde_json::Map<String, serde_json::Value> as FromIterator<(String, serde_json::Value)>>::from_iter(RawPairSource { start: 3 });
    println!("{} {} {} {}", direct.len(), direct_first, direct_second, direct_empty.len());
    let mut target = serde_json::Map::new();
    target.insert("a".to_string(), serde_json::Value::Bool(true));
    target.insert("z".to_string(), serde_json::Value::Bool(true));
    target.extend(RawPairSource { start: 0 });
    let target_entries: Vec<_> = target.iter().collect();
    let before_len = target_entries.len();
    let target_first = target_entries[0].0 == "a" && matches!(target_entries[0].1, serde_json::Value::Bool(false));
    let target_second = target_entries[1].0 == "b" && matches!(target_entries[1].1, serde_json::Value::Bool(false));
    let target_third = target_entries[2].0 == "z" && matches!(target_entries[2].1, serde_json::Value::Bool(true));
    target.extend(RawPairSource { start: 3 });
    println!("{} {} {} {} {}", target.len(), target_first, target_second, target_third, before_len);
    let mut count = 0;
    target.retain(|key, value| {
        count += 1;
        *value = serde_json::Value::Bool(count != 3);
        key == "z"
    });
    assert_eq!(count, 3);
    assert_eq!(target.len(), 1);
    assert_eq!(target["z"], serde_json::Value::Bool(false));
}
""")
            oracle_run = subprocess.run(
                ["cargo", "run", "--quiet", "--offline", "--manifest-path", oracle_dir / "Cargo.toml"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(oracle_run.stdout, "2 true true 0\n2 true true 0\n3 true true true 3\n")


if __name__ == "__main__":
    unittest.main()
