"""Preserve the indexed storage and lazy transitions of permutations."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_structural_clone import CHECKOUT, CLI, INTOITER_WITNESS, NUMS_WITNESS, TOOLCHAIN, check_and_native, installed


ORACLE = r'''
use itertools::Itertools;
fn main() {
    for n in 0..=4u64 {
        for k in 0..=n as usize + 1 {
            let mut iterator = (0..n).permutations(k);
            let mut rows = Vec::new();
            while let Some(row) = iterator.next() {
                rows.push(row);
            }
            assert_eq!(iterator.next(), None);
            println!("{n}|{k}|{rows:?}");
        }
    }
}
'''

GUARDED = r'''
use std::ops::Index;
pub struct Guarded<T> { data: Vec<T> }
impl<T,J> Index<J> for Guarded<T> where Vec<T>: Index<J> {
    type Output = <Vec<T> as Index<J>>::Output;
    fn index(&self, index: J) -> &Self::Output {
        assert!(!self.data.is_empty());
        self.data.index(index)
    }
}
pub fn guarded(data: &Guarded<u64>, k: usize) -> Vec<u64> {
    data[0..k].to_vec()
}
pub struct Shifted { data: Vec<u64> }
impl Index<std::ops::Range<usize>> for Shifted {
    type Output = [u64];
    fn index(&self, key: std::ops::Range<usize>) -> &[u64] {
        self.data.index(key.start + 1..key.end + 1)
    }
}
pub fn shifted(data: &Shifted, k: usize) -> Vec<u64> { data[0..k].to_vec() }

pub enum Cursor { Loaded { pos: usize }, Done }
pub fn advance(state: &mut Cursor, reset: bool) {
    match state {
        Cursor::Loaded { pos } => {
            *pos += 1;
            if reset { *state = Cursor::Done; }
        }
        Cursor::Done => {}
    }
}
pub fn alias(state: &mut Cursor, reset: bool) {
    match state {
        Cursor::Loaded { pos } => {
            let other = pos;
            *other += 1;
            if reset { *state = Cursor::Done; }
        }
        Cursor::Done => {}
    }
}
'''


def comparison(row):
    end, width, values = row.split('|')
    code = [f'test "permutations {end} choose {width}" {{',
            f'    let it = permutations<u64, Nums>(Nums {{ index: 0, end: {end} }}, {width})']
    step = "permutations__Permutations_I__next<u64, Nums>(mut it)"
    for i, expected in enumerate(json.loads(values)):
        code.append(f'    let row{i} = match move {step} {{ .Some(v) => v, .None => {{ assert false }} }}')
        code.append(f'    assert row{i}.len() == {len(expected)}')
        for j, value in enumerate(expected):
            code.append(f'    assert row{i}[{j}] == {value}')
    code.extend([f'    assert ({step}).is_none()'] * 2)
    return '\n'.join(code + ['}', ''])


@unittest.skipUnless(installed(), "requires Blood and rustc-dev")
class Permutations(unittest.TestCase):
    def test_custom_index_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, port = root / "index.rs", root / "port"
            source.write_text(GUARDED)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            data = json.loads((port / "translation.json").read_text())
            reasons = {item["rust"]: item["todo"] for item in data["functions"]}
            for name in ("guarded", "shifted"):
                self.assertEqual(reasons[name], "unsupported slice base")
            self.assertIsNone(reasons["advance"])
            self.assertTrue(reasons["alias"])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires itertools")
    def test_permutations(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="permutations-oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 20)
            port = root / "port"
            subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], check=True, capture_output=True)
            test = port / "permutations_test.blood"
            test.write_text("namespace baport\n" + NUMS_WITNESS + INTOITER_WITNESS
                            + "".join(map(comparison, rows)))
            native, check = check_and_native(port, root, test)
            self.assertEqual(check.returncode, 0, check.stdout[:2000] + check.stderr[:1000])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout[:1500] + native.stderr[:1500])
            self.assertIn("picked=20 executed=20 passed=20 failed=0 skipped=0 refused=0",
                          native.stdout + native.stderr)
