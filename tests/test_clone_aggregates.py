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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CloneAggregates(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_derived_struct_enum_effects_and_handwritten_impl_verify(self):
        source = self.root / "clone.rs"
        source.write_text("""
#[derive(Clone)]
pub struct Part { pub data: Vec<u64>, pub x: u32 }
#[derive(Clone)]
pub enum Choice { A(Vec<u64>), B(u32) }
pub fn clone_local(seed: u64) -> u64 {
    let p = Part { data: vec![seed, 2], x: 3 };
    let mut q = p.clone();
    q.data[0] = q.data[0].wrapping_add(10);
    (q.x as u64).wrapping_add(q.data[0]).wrapping_add(p.data[0])
}
pub fn clone_enum(seed: u64) -> u64 {
    let e = if seed % 2 == 0 { Choice::A(vec![seed, 2]) } else { Choice::B(7) };
    match e.clone() { Choice::A(v) => (v.len() as u64).wrapping_add(v[0]), Choice::B(x) => x as u64 }
}
fn make_part(state: &mut u64, x: u32) -> Part {
    *state = state.wrapping_add(5);
    Part { data: vec![*state], x }
}
pub fn receiver_effect(seed: u64) -> u64 {
    let mut state = seed;
    let q = make_part(&mut state, 4).clone();
    state.wrapping_add(q.data[0]).wrapping_add(q.x as u64)
}
pub fn receiver_literal(seed: u64) -> u64 {
    let q = Part { data: vec![seed], x: 3 }.clone();
    (q.x as u64).wrapping_add(q.data[0])
}
pub struct H { pub n: i32 }
impl Clone for H { fn clone(&self) -> H { H { n: self.n.wrapping_add(1) } } }
pub fn handwritten_direct(seed: u64) -> u64 {
    let h = H { n: seed as i32 };
    h.clone().n as u64
}
""")
        output = self.root / "clone-out"
        subprocess.run(
            [*CLI, source, output, "--verify", "--edges", "--count", "20"],
            check=True,
        )
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(
            sorted(report["verified_symbols"]),
            sorted([
                "clone_local",
                "clone_enum",
                "receiver_effect",
                "receiver_literal",
                "handwritten_direct",
            ]),
        )
        self.assertEqual(report["verified_samples"], 100)

    def test_nested_plain_tuple_or_pattern_moves_differentially(self):
        body = """
pub struct P { pub v: u8, pub data: Vec<u8> }
fn consume(p: P) -> u16 { p.v as u16 * 10 + p.data.len() as u16 }
pub fn nested_or(left: Option<(P, P)>, right: Option<(P, P)>) -> u16 {
    match (left, right) {
        (Some((a, b)), None) | (None, Some((a, b))) => consume(a) * 100 + consume(b),
        _ => 0,
    }
}
pub fn overlap_guard(pair: Option<(P, P)>) -> u16 {
    match pair {
        Some((a, b)) | Some((b, a)) if a.v == 2 => consume(a) * 100 + consume(b),
        z => match z {
            Some((x, y)) => 5000 + consume(x) * 100 + consume(y),
            None => 70,
        },
    }
}
"""
        source = self.root / "nested_or.rs"
        source.write_text(body)
        output = self.root / "nested-or-out"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["nested_or"]["todo"])
        self.assertIsNone(functions["overlap_guard"]["todo"])

        oracle = self.root / "oracle.rs"
        oracle.write_text(body + """
fn p(v: u8, n: usize) -> P { P { v, data: vec![v; n] } }
fn main() {
    println!("{}", nested_or(Some((p(1, 1), p(3, 3))), None));
    println!("{}", nested_or(None, Some((p(4, 4), p(5, 5)))));
    println!("{}", nested_or(Some((p(1, 1), p(3, 3))), Some((p(4, 4), p(5, 5)))));
    println!("{}", overlap_guard(Some((p(1, 1), p(2, 2)))));
    println!("{}", overlap_guard(Some((p(1, 1), p(3, 3)))));
    println!("{}", overlap_guard(None));
}
""")
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", self.root / "oracle"],
            check=True,
        )
        values = subprocess.check_output([self.root / "oracle"], text=True).splitlines()
        self.assertEqual(len(values), 6)
        blood_test = f"""namespace baport

test "nested and overlapping or-pattern moves" {{
    assert nested_or(Option<(P, P)>.Some((P{{v: 1, data: [1u8]}}, P{{v: 3, data: [3u8, 3u8, 3u8]}})), Option<(P, P)>.None) == {values[0]}u16
    assert nested_or(Option<(P, P)>.None, Option<(P, P)>.Some((P{{v: 4, data: [4u8, 4u8, 4u8, 4u8]}}, P{{v: 5, data: [5u8, 5u8, 5u8, 5u8, 5u8]}}))) == {values[1]}u16
    assert nested_or(Option<(P, P)>.Some((P{{v: 1, data: [1u8]}}, P{{v: 3, data: [3u8, 3u8, 3u8]}})), Option<(P, P)>.Some((P{{v: 4, data: [4u8, 4u8, 4u8, 4u8]}}, P{{v: 5, data: [5u8, 5u8, 5u8, 5u8, 5u8]}}))) == {values[2]}u16
    assert overlap_guard(Option<(P, P)>.Some((P{{v: 1, data: [1u8]}}, P{{v: 2, data: [2u8, 2u8]}}))) == {values[3]}u16
    assert overlap_guard(Option<(P, P)>.Some((P{{v: 1, data: [1u8]}}, P{{v: 3, data: [3u8, 3u8, 3u8]}}))) == {values[4]}u16
    assert overlap_guard(Option<(P, P)>.None) == {values[5]}u16
}}
"""
        (output / "or_test.blood").write_text(blood_test)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(
            ["blood", "check", "--db", self.root / "or-check.db"],
            check=True,
            cwd=output,
            env=env,
        )
        native = subprocess.run(
            ["blood", "test", "or_test.blood", "--engine", "native", "--db", self.root / "or-native.db", "--json"],
            check=True,
            cwd=output,
            env=env,
            capture_output=True,
            text=True,
        )
        result = json.loads(native.stdout)
        self.assertEqual(result["executed"], 1)
        self.assertEqual(result["passed"], 1)

    def test_copy_type_with_handwritten_clone_dispatches_in_cloned(self):
        source = self.root / "handwritten_copy.rs"
        source.write_text("""
#[derive(Copy)]
pub struct H { pub n: u32 }
impl Clone for H { fn clone(&self) -> H { H { n: self.n + 7 } } }
pub fn to_vec(n: u32) -> u32 { let a = [H { n }]; a.to_vec()[0].n }
pub fn cloned(n: u32) -> u32 { let a = [H { n }]; let v: Vec<H> = a.iter().cloned().collect(); v[0].n }
pub fn option(a: Option<&H>) -> Option<H> { a.cloned() }
""")
        output = self.root / "handwritten-copy-out"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["cloned"]["todo"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + 'fn main() { println!("{}", cloned(11)); }')
        subprocess.run(["rustc", oracle, "-o", self.root / "oracle"], check=True)
        result = int(subprocess.check_output([self.root / "oracle"]))
        (output / "clone_test.blood").write_text(
            f'namespace baport\ntest "manual Clone" {{ assert cloned(11) == {result} }}\n'
        )
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "clone.db"],
                       check=True, cwd=output)
        for name in ("to_vec", "option"):
            self.assertEqual(
                functions[name]["todo"], "clone of a type with a handwritten Clone impl"
            )


if __name__ == "__main__":
    unittest.main()
