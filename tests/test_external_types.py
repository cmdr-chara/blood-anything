import json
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ExternalTypes(unittest.TestCase):
    def test_std_structural_types_verify_edges(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "external.rs"
            port = root / "port"
            source.write_text(r"""
use std::num::Wrapping;
pub fn split_low(n: u64) -> u32 {
    let low = Wrapping((n as u32).wrapping_add(3));
    let high = Wrapping(((n >> 32) as u32).wrapping_mul(5));
    low.0.wrapping_add(high.0)
}
pub fn bound_value(n: u32) -> u32 {
    match std::ops::Bound::Included(n.wrapping_mul(3)) {
        std::ops::Bound::Included(x) => x.wrapping_add(1),
        std::ops::Bound::Excluded(x) => x.wrapping_add(2),
        std::ops::Bound::Unbounded => 0,
    }
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "32"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["translated"], 2)
            self.assertEqual(report["verified_symbols"], ["split_low", "bound_value"])
            self.assertEqual(report["verified_samples"], 64)
            subprocess.run(["blood", "check"], cwd=port, check=True)

    def test_noncopy_and_rejected_external_types(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(r"""
pub struct Owned<T> {
    pub value: T,
    pub data: Vec<u8>,
}
pub struct Pair<T> {
    pub first: T,
    pub second: T,
}
pub struct WithDrop<T> {
    pub value: T,
}
impl<T> Drop for WithDrop<T> {
    fn drop(&mut self) {}
}
pub union Bits {
    pub word: u32,
    pub bytes: [u8; 4],
}
pub enum Never {}
pub mod a {
    pub struct B {
        pub x: u32,
    }
}
pub struct a__B {
    pub x: u32,
}
""")
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndep = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(r"""
pub fn make(v: u32) -> dep::Owned<u32> {
    dep::Owned { value: v, data: vec![v as u8] }
}
pub fn pass(x: dep::Owned<u32>) -> dep::Owned<u32> {
    x
}
pub fn read(x: &dep::Owned<u32>) -> u32 {
    x.value
}
pub fn swap<T: Copy>(x: dep::Pair<T>) -> dep::Pair<T> {
    dep::Pair { first: x.second, second: x.first }
}
pub fn pass_vec(x: dep::Owned<Vec<u8>>) -> dep::Owned<Vec<u8>> {
    x
}
pub fn swap_vec(x: dep::Pair<Vec<u8>>) -> dep::Pair<Vec<u8>> {
    dep::Pair { first: x.second, second: x.first }
}
pub fn pass_drop(x: dep::WithDrop<u32>) -> dep::WithDrop<u32> {
    x
}
pub fn pass_union(x: dep::Bits) -> dep::Bits {
    x
}
pub fn pass_never(x: dep::Never) -> dep::Never {
    x
}
pub fn pass_collision_module(x: dep::a::B) -> dep::a::B {
    x
}
pub fn pass_collision_ident(x: dep::a__B) -> dep::a__B {
    x
}
pub fn nonprimitive_cell(n: u32) -> u32 {
    let cell = std::cell::Cell::new(Some(n));
    cell.set(Some(0));
    n
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["make", "pass", "read", "swap", "pass_vec", "swap_vec"]:
                self.assertFalse(functions[name].get("todo"), functions[name])
            self.assertIn("custom Drop", functions["pass_drop"]["todo"])
            self.assertIn("union", functions["pass_union"]["todo"])
            self.assertIn("empty enum", functions["pass_never"]["todo"])
            self.assertTrue(functions["nonprimitive_cell"].get("todo"))
            collision = [
                functions[name].get("todo")
                for name in ["pass_collision_module", "pass_collision_ident"]
            ]
            self.assertEqual(
                sum("name collision" in (todo or "") for todo in collision),
                1,
                collision,
            )
            self.assertEqual(sum(todo is None for todo in collision), 1, collision)
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn pass(move x: Ext_dep__Owned<u32>)", blood)
            self.assertIn("pub fn swap<T: Copy>(move x: Ext_dep__Pair<T>)", blood)
            (port / "external_test.blood").write_text("""namespace baport

test "noncopy external values move" {
    let x = make(7)
    let y = pass(move x)
    assert y.value == 7 && y.data[0] == 7
    let p = Ext_dep__Pair<u32> { first: 3, second: 9 }
    let q = swap<u32>(move p)
    assert q.first == 9 && q.second == 3
    let xv = Ext_dep__Owned<Vec<u8>> { value: [4, 6], data: [8] }
    let yv = pass_vec(move xv)
    assert yv.value[1] == 6 && yv.data[0] == 8
    let pv = Ext_dep__Pair<Vec<u8>> { first: [1, 2], second: [3, 4] }
    let qv = swap_vec(move pv)
    assert qv.first[1] == 4 && qv.second[0] == 1
}
""")
            subprocess.run(["blood", "test"], cwd=port, check=True)
