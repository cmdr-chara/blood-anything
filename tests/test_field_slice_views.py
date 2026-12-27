import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r"""
pub struct Rows<B> { pub data: B, pub length: u32 }
impl<B> Rows<B> {
    pub fn read<T>(&self) -> Rows<&[T]> where B: AsRef<[T]> {
        Rows { data: self.data.as_ref(), length: self.length }
    }
    pub fn lend<T>(&mut self) -> Rows<&mut [T]> where B: AsMut<[T]> {
        Rows { data: self.data.as_mut(), length: self.length }
    }
    pub fn slice<T>(&self) -> &[T] where B: AsRef<[T]> { self.data.as_ref() }
    pub fn slice_mut<T>(&mut self) -> &mut [T] where B: AsMut<[T]> { self.data.as_mut() }
    pub fn offset(&mut self, pos: usize) -> Option<usize> {
        self.length += 1;
        if pos < self.length as usize { Some(pos) } else { None }
    }
    pub fn cell<T>(&mut self, pos: usize) -> Option<&mut T> where B: AsMut<[T]> {
        match self.offset(pos) {
            Some(i) => self.data.as_mut().get_mut(i),
            None => None,
        }
    }
}
pub fn run(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    let r = rows.lend();
    r.data[0] = x;
    rows.read().data[0]
}
pub fn raw(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    rows.slice_mut()[0] = x;
    rows.slice()[0]
}
pub fn set<E>(rows: &mut Rows<Vec<E>>, x: E) {
    let view = rows.lend();
    view.data[0] = x;
}
pub fn wrapper(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    set(rows, x);
    rows.read().data[0]
}
pub struct Other { pub data: Vec<u32>, pub calls: u32 }
impl AsMut<[u32]> for Other {
    fn as_mut(&mut self) -> &mut [u32] {
        self.calls += 1;
        &mut self.data[1..]
    }
}
pub fn opaque(rows: &mut Rows<Other>) { rows.lend().data[0] = 9; }
pub fn unknown<B: AsMut<[u32]>>(rows: &mut Rows<B>) { rows.slice_mut()[0] = 10; }
pub fn replace<E>(rows: &mut Rows<Vec<E>>, pos: usize, value: E) {
    if let Some(p) = rows.cell(pos) { *p = value; }
}
pub fn update(seed: u32) -> u32 {
    let mut rows = Rows { data: vec![5u32, 6], length: 2 };
    replace(&mut rows, (seed % 4) as usize, 7);
    rows.data[0] * 100 + rows.data[1] * 10 + rows.length
}
pub fn compare(seed: u32) -> u32 {
    let mut rows = Rows { data: vec![2u32, 3], length: 2 };
    let a = run(&mut rows, seed);
    let b = raw(&mut rows, seed ^ 99);
    let c = wrapper(&mut rows, seed ^ 13);
    a ^ b ^ c ^ rows.data[0] ^ rows.data[1]
}
"""

DIRECT = r"""namespace baport

test "views keep the original storage" {
    let rows = Rows<Vec<u32>> { data: [1u32, 2u32], length: 2u32 }
    let lent = Rows_B__lend<u32>(mut rows)
    lent.data[0] = 7
    assert rows.data[0] == 7
    let read = Rows_B__read<u32>(rows)
    assert read.length == 2
    assert read.data[0] == 7
    let borrowed = Rows_B__lend__std__vec__Vec_u32__u32(mut rows)
    borrowed.data[1] = 8
    assert Rows_B__read__std__vec__Vec_u32__u32(rows).data[1] == 8
    let part = Rows_B__slice_mut<u32>(mut rows)
    part[0] = 11
    assert Rows_B__slice<u32>(rows)[0] == 11
    let concrete = Rows_B__slice_mut__std__vec__Vec_u32__u32(mut rows)
    concrete[1] = 13
    assert Rows_B__slice__std__vec__Vec_u32__u32(rows)[1] == 13
    set<u32>(mut rows, move 17u32)
    assert rows.data[0] == 17
    set__u32(mut rows, 19)
    assert rows.data[0] == 19
    assert run(mut rows, 23) == 23
    assert raw(mut rows, 29) == 29
    assert wrapper(mut rows, 31) == 31
    assert rows.data[0] == 31
    assert rows.data[1] == 13
    let empty = Rows<Vec<u32>> { data: [], length: 0u32 }
    assert Rows_B__lend<u32>(mut empty).data.len() == 0
    if Rows_B__cell<u32>(mut rows, 1u64) is .Some(cell) { cell[0] = 42u32 }
    assert rows.data[1] == 42
    if Rows_B__cell__std__vec__Vec_u32__u32(mut rows, 0u64) is .Some(item) { item[0] = 47u32 }
    assert rows.data[0] == 47
    replace<u32>(mut rows, 0u64, move 51u32)
    replace__u32(mut rows, 1u64, 53u32)
    replace__u32(mut rows, 2u64, 55u32)
    replace__u32(mut rows, 99u64, 56u32)
    assert rows.data[0] == 51
    assert rows.data[1] == 53
    assert rows.length == 8
    assert update(0) == 763
    assert update(3) == 563
}
"""

CONFLICT = r"""namespace baport

test "overlapping mutable loans" {
    let rows = Rows<Vec<u32>> { data: [1u32, 2u32], length: 2u32 }
    let first = Rows_B__lend<u32>(mut rows)
    let second = Rows_B__slice_mut<u32>(mut rows)
    first.data[0] = 7
    second[1] = 9
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class FieldSliceViews(unittest.TestCase):
    def test_lent_slice_and_holder(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "128"],
                           check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({"compare", "update"}, set(report["verified_symbols"]))
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"opaque": "unproven slice container",
                                       "unknown": "unproven slice container"})
            generated = "\n".join(path.read_text() for path in port.glob("*.blood"))
            self.assertIn("Rows_B__lend<T>(mut this: Rows<Vec<T>>) -> Rows<[T]> from { this }", generated)
            self.assertIn("Rows_B__slice<T>(this: Rows<Vec<T>>) -> [T] from { this }", generated)
            self.assertIn("Rows_B__cell<T>(mut this: Rows<Vec<T>>, pos: u64) -> Option<[T]> from { this }", generated)
            self.assertNotIn("this.data.clone()", generated)
            self.assertNotIn(".to_vec()", generated)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])

            direct = port / "direct_test.blood"
            direct.write_text(DIRECT)
            command = ["blood", "test", "--engine", "native", "direct_test.blood"]
            result = subprocess.run(command, cwd=port, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout)

            direct.write_text(CONFLICT)
            result = subprocess.run(command, cwd=port, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("live_view", result.stdout)
