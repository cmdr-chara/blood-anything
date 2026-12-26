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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub struct Bytes(pub [u8; 2]);
impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] { &self.0 }
}

pub trait AppendBytes { fn append_bytes(&mut self, x: &u8, out: &mut Vec<u8>); }
impl<F, T> AppendBytes for F where F: FnMut(&u8) -> T, T: AsRef<[u8]> {
    fn append_bytes(&mut self, x: &u8, out: &mut Vec<u8>) {
        out.extend_from_slice((*self)(x).as_ref())
    }
}

pub fn append_pair<F, T>(f: &mut F, x: &u8, out: &mut Vec<u8>)
where F: FnMut(&u8) -> T, T: AsRef<[u8]> {
    out.extend_from_slice((*f)(x).as_ref());
    out.extend_from_slice((*f)(x).as_ref());
}

pub fn call_deref<F: FnMut(u8) -> u8>(f: &mut F, x: u8) -> u8 {
    let a = (*f)(x);
    a + (*f)(x)
}

pub trait Apply { fn apply(&mut self, x: u8) -> u8; }
impl<F: FnMut(u8) -> u8> Apply for F {
    fn apply(&mut self, x: u8) -> u8 { (*self)(x) }
}

pub fn nested_double<F: FnMut(u8) -> u8>(f: &mut &mut F, x: u8) -> u8 {
    (**f)(x)
}

pub fn effectful_callee<F: FnMut(u8) -> u8>(f: &mut F, x: u8, mark: &mut u8) -> u8 {
    (*{ *mark += 1; &mut *f })(x)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    for x in [0u8, 3] {
        let mut state = 1u8;
        let mut f = |v: u8| { state = state.wrapping_add(v); state };
        let a = call_deref(&mut f, x);
        let b = f.apply(x);
        println!("cb|{x}|{a}|{b}|{state}");
    }
    let mut out = vec![1u8];
    let mut calls = 0u8;
    let mut f = |v: &u8| { calls = calls.wrapping_add(1); Bytes([*v, calls]) };
    append_pair(&mut f, &3, &mut out);
    println!("bytes|{calls}|{out:?}");
    assert_eq!(out, [1, 3, 1, 3, 2]);
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedDerefCallback(unittest.TestCase):
    def test_explicit_deref_calls_and_temporary_as_ref_owner(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "callbacks.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            oracle_out = subprocess.check_output([binary], text=True)
            self.assertIn("cb|0|2|1|1", oracle_out)
            self.assertIn("cb|3|11|10|10", oracle_out)
            self.assertIn("bytes|2|[1, 3, 1, 3, 2]", oracle_out)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "Bytes_as_ref", "F_append_bytes", "append_pair", "call_deref", "F_apply",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["nested_double"]["todo"], "computed callee")
            self.assertEqual(items["effectful_callee"]["todo"], "computed callee")

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

impl BaTrait_std_convert_AsRef for Bytes {
    fn as_ref__u8_(this: Bytes) -> [u8] { Bytes_as_ref(this) }
}

test "explicit deref callbacks preserve state" {
    let state: u8 = 1u8
    assert call_deref({ (v: u8) -> u8 => { state = state + v
        state } }, 3u8) == 11u8
    assert state == 7u8
    assert F_apply({ (v: u8) -> u8 => { state = state + v
        state } }, 3u8) == 10u8
    assert state == 10u8
    state = 1u8
    assert call_deref({ (v: u8) -> u8 => { state = state + v
        state } }, 0u8) == 2u8
    assert F_apply({ (v: u8) -> u8 => { state = state + v
        state } }, 0u8) == 1u8
    assert state == 1u8
}

test "temporary as_ref owner lives for byte extension" {
    let out: Vec<u8> = [1]
    let calls: u8 = 0
    append_pair<Bytes>({ (v: u8) -> Bytes => { calls = calls + 1
        Bytes { field0: [v, calls] } } }, 3u8, mut out)
    assert out == [1, 3, 1, 3, 2]
    assert calls == 2
    let empty: Vec<u8> = []
    F_append_bytes<Bytes>({ (v: u8) -> Bytes => Bytes { field0: [v, 9] } }, 0u8, mut empty)
    assert empty == [0, 9]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2 passed=2", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
