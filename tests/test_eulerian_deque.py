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


GENERIC_FIELD_SOURCE = r"""
use std::collections::LinkedList;
pub struct Solver<T: Copy> { pub path: LinkedList<T> }
pub fn push_front_generic<T: Copy>(mut solver: Solver<T>, value: T) -> LinkedList<T> {
    solver.path.push_front(value);
    solver.path
}
pub struct Work { pub path: LinkedList<u32> }
pub fn concrete_probe(n: i32) -> i32 {
    let mut work = Work { path: LinkedList::new() };
    work.path.push_back(3u32);
    work.path.push_front((n as u32) % 7 + 1);
    let mut out = 0u32;
    while let Some(x) = work.path.pop_front() {
        out = out * 10 + x;
        if x >= 3 { break }
    }
    out as i32
}
pub fn generic_probe(n: i32) -> i32 {
    let solver = Solver { path: LinkedList::new() };
    let out = push_front_generic(solver, (n as u32) % 7 + 1);
    out.len() as i32
}
"""

OVERLOADED_DEREF_SOURCE = r"""
use std::collections::LinkedList;
use std::ops::{Deref, DerefMut};
pub struct Inner { pub path: LinkedList<u32> }
pub struct Outer(pub Inner);
impl Deref for Outer {
    type Target = Inner;
    fn deref(&self) -> &Inner { &self.0 }
}
impl DerefMut for Outer {
    fn deref_mut(&mut self) -> &mut Inner { &mut self.0 }
}
pub fn overloaded_probe(mut outer: Outer) -> u32 {
    outer.path.push_front(1);
    outer.path.len() as u32
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EulerianDeque(unittest.TestCase):
    def translate(self, source_text, target, *extra):
        source = target.parent / "input.rs"
        source.write_text(source_text)
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
            env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def test_field_push_front_generic_and_real_eulerian_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = self.translate(GENERIC_FIELD_SOURCE, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["push_front_generic"]["todo"])
            self.assertCountEqual(
                report["verified_symbols"], ["concrete_probe", "generic_probe"]
            )
            self.assertEqual(report["verified_samples"], 64)

            full = root / "full"
            self.translate(GENERIC_FIELD_SOURCE, full)
            text = (full / "port.blood").read_text()
            self.assertIn("pub fn push_front_generic<T: Copy>", text)
            self.native(
                full,
                "direct_test.blood",
                """test "direct generic deque field edit" {
    let solver: baport.Solver<u32> = baport.Solver<u32> { path: [] }
    let out: Vec<u32> = baport.push_front_generic<u32>(move solver, 7u32)
    assert out.len() == 1u64
    assert out[0u64] == 7u32
}
""",
            )

            oracle = root / "oracle.rs"
            oracle.write_text(f'include!("{source}");\nfn main() {{ for n in [-1,0,1,2,42] {{ println!("{{}}", concrete_probe(n)); }} }}\n')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.split(), ["4", "13", "23", "3", "13"])

            crate_port = root / "crate-port"
            result = subprocess.run(
                [*CLI, "/home/ubuntu/repos/clones/Rust/Cargo.toml", crate_port],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            crate_report = json.loads((crate_port / "translation.json").read_text())
            crate_functions = {item["rust"]: item for item in crate_report["functions"]}
            for name in [
                "graph::eulerian_path::find_eulerian_path",
                "graph::eulerian_path::EulerianPathSolver::find_path",
                "graph::eulerian_path::EulerianPathSolver::depth_first_search",
            ]:
                self.assertIsNone(crate_functions[name]["todo"], name)
            self.native(
                crate_port,
                "euler_test.blood",
                """test "real eulerian path order and early exit" {
    assert baport.find_eulerian_path(4u64, [(0u64, 1u64), (1u64, 2u64), (2u64, 3u64), (3u64, 0u64)]) == .Some([0u64, 1u64, 2u64, 3u64, 0u64])
    assert baport.find_eulerian_path(5u64, [(0u64, 1u64), (1u64, 2u64), (1u64, 4u64), (1u64, 3u64), (2u64, 1u64), (4u64, 1u64)]) == .Some([0u64, 1u64, 4u64, 1u64, 2u64, 1u64, 3u64])
    assert baport.find_eulerian_path(4u64, [(0u64, 1u64), (2u64, 3u64)]) == .None
    assert baport.find_eulerian_path(3u64, []) == .None
}
""",
            )

            euler_oracle = root / "euler-oracle.rs"
            euler_oracle.write_text(r'''
#[path="/home/ubuntu/repos/clones/Rust/src/graph/eulerian_path.rs"]
mod eulerian_path;
fn main() {
    println!("{:?}", eulerian_path::find_eulerian_path(4, vec![(0,1),(1,2),(2,3),(3,0)]));
    println!("{:?}", eulerian_path::find_eulerian_path(5, vec![(0,1),(1,2),(1,4),(1,3),(2,1),(4,1)]));
    println!("{:?}", eulerian_path::find_eulerian_path(4, vec![(0,1),(2,3)]));
    println!("{:?}", eulerian_path::find_eulerian_path(3, vec![]));
}
''')
            euler_binary = root / "euler-oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", euler_oracle, "-o", euler_binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([euler_binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "Some([0, 1, 2, 3, 0])",
                    "Some([0, 1, 4, 1, 2, 1, 3])",
                    "None",
                    "None",
                ],
            )

    def test_overloaded_deref_field_receiver_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(OVERLOADED_DEREF_SOURCE, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(
                functions["overloaded_probe"]["todo"],
                "vector edit through overloaded dereference",
            )
