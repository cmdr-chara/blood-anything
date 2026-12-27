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

SOURCE = r'''
use std::collections::VecDeque;

pub fn convert() -> VecDeque<u8> { VecDeque::from(vec![1u8, 2, 3]) }

pub fn order() -> (u8, Vec<u8>) {
    let mut d = VecDeque::from(vec![1u8, 2, 3, 4]);
    d.rotate_left(1);
    d.push_back(5);
    let first = d.pop_front().unwrap();
    (first, Vec::from(d))
}

pub fn roundtrip(d: VecDeque<u8>) -> Vec<u8> { Vec::from(d) }
pub fn into_roundtrip(d: VecDeque<u8>) -> Vec<u8> { d.into() }

pub fn effect(count: &mut u64, x: u8) -> (u64, u64) {
    let d = VecDeque::from({ *count += 1; vec![x, x] });
    (d.len() as u64, *count)
}

pub fn generic<T: Copy>(x: T) -> VecDeque<T> { VecDeque::from(vec![x, x]) }
pub fn pair<T: Copy>(v: T, x: T) -> (T, VecDeque<T>) { (v, generic(x)) }
pub fn pair_caller(x: u8) -> (u8, VecDeque<u8>) { pair(3u8, x) }
pub fn caller(x: u8) -> u8 {
    let mut d = generic(x);
    d.pop_front().unwrap()
}
'''

ORACLE_MAIN = r'''
fn text(v: &[u8]) -> String {
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}
fn main() {
    println!("convert {}", text(&convert().iter().copied().collect::<Vec<_>>()));
    let (first, rest) = order();
    println!("order {} {}", first, text(&rest));
    println!("roundtrip {}", text(&roundtrip(VecDeque::from(vec![7u8, 8]))));
    println!("into {}", text(&into_roundtrip(VecDeque::from(vec![9u8, 10]))));
    for x in [0u8, 1, 127] {
        let mut count = 10u64;
        let e = effect(&mut count, x);
        println!("x {x} {} {} {} {}", e.0, e.1, caller(x), text(&pair(x, x).1.iter().copied().collect::<Vec<_>>()));
        assert_eq!(pair_caller(x).0, 3);
    }
}
'''

HEAP_SOURCE = r'''
use std::collections::BinaryHeap;
fn heap(n: u8) -> BinaryHeap<u8> { BinaryHeap::from(vec![1u8, 3, n]) }
pub fn maximum(n: u8) -> u8 {
    let mut values = heap(n);
    values.pop().unwrap()
}
pub fn array_heap() -> BinaryHeap<u8> { BinaryHeap::from([1u8, 3, 2]) }
'''


def vector(text):
    return "[" + ",".join(f"{part}u8" for part in text.strip().split(",")) + "]"


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class VecVecDequeConversion(unittest.TestCase):
    def test_vector_vecdeque_conversions_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "convert.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 7)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            lines = ["namespace baport", "", 'test "vec vecdeque conversion" {']
            for row in rows:
                parts = row.split()
                if parts[0] == "convert":
                    lines.append(f"    assert convert() == {vector(parts[1])}")
                elif parts[0] == "order":
                    lines.append("    let ordered = order()")
                    lines.append(f"    assert ordered.0 == {parts[1]}u8")
                    lines.append(f"    assert ordered.1 == {vector(parts[2])}")
                elif parts[0] == "roundtrip":
                    lines.append(f"    assert roundtrip([7u8, 8u8]) == {vector(parts[1])}")
                elif parts[0] == "into":
                    lines.append(f"    assert into_roundtrip([9u8, 10u8]) == {vector(parts[1])}")
                else:
                    _, x, length, count, called, paired = parts
                    lines.append(f"    let effect_count{x} = 10u64")
                    lines.append(f"    let effected{x} = effect(mut effect_count{x}, {x}u8)")
                    lines.append(f"    assert effected{x}.0 == {length}u64")
                    lines.append(f"    assert effected{x}.1 == {count}u64")
                    lines.append(f"    assert effect_count{x} == {count}u64")
                    lines.append(f"    assert generic<u8>({x}u8) == {vector(paired)}")
                    lines.append(f"    assert generic__u8({x}u8) == {vector(paired)}")
                    lines.append(f"    let direct{x} = pair<u8>(4u8, {x}u8)")
                    lines.append(f"    assert direct{x}.0 == 4u8")
                    lines.append(f"    assert direct{x}.1 == {vector(paired)}")
                    lines.append(f"    let concrete{x} = pair__u8(5u8, {x}u8)")
                    lines.append(f"    assert concrete{x}.0 == 5u8")
                    lines.append(f"    assert concrete{x}.1 == {vector(paired)}")
                    lines.append(f"    let nested{x} = pair_caller({x}u8)")
                    lines.append(f"    assert nested{x}.0 == 3u8")
                    lines.append(f"    assert nested{x}.1 == {vector(paired)}")
                    lines.append(f"    assert caller({x}u8) == {called}u8")
            lines.append("}")
            (port / "convert_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "convert_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_other_vector_conversions_do_not_become_identity(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "heap.rs"
            source.write_text(HEAP_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port, "--verify", "--edges"], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["maximum"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["heap"]["todo"])
            self.assertEqual(items["array_heap"]["todo"], "heap source")
