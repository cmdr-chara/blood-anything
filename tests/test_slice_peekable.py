"""Lookahead over immutable slices and anonymous conversion inputs."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub fn observe(xs: &[u8]) -> u64 {
    let mut it = xs.iter().peekable();
    let mut result = 0u64;
    while it.peek().is_some() {
        let first = **it.peek().unwrap();
        let second = *it.next().unwrap();
        result = result * 100 + first as u64 * 10 + second as u64;
    }
    assert!(it.next().is_none());
    result
}

pub struct UserSource;
impl UserSource {
    pub fn iter(&self) -> std::slice::Iter<'static, u8> { panic!() }
}
pub fn effectful(xs: &UserSource) -> bool {
    let mut it = xs.iter().peekable();
    it.peek().is_some()
}
pub fn interior(xs: &[std::cell::Cell<u8>]) -> bool {
    let mut it = xs.iter().peekable();
    it.peek().is_some()
}
pub fn own<T: Clone>(xs: impl Into<Vec<T>>) -> Vec<T> { xs.into() }
pub fn noncopy<T: Clone>(xs: &[T]) -> Vec<T> { own(xs) }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned Rust toolchain")
class SlicePeekable(unittest.TestCase):
    def test_lookahead_and_rejections(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            result = json.loads((port / "translation.json").read_text())
            reasons = {item["rust"]: item["todo"] for item in result["functions"]}
            self.assertIsNone(reasons["observe"], reasons)
            for name in ("effectful", "interior", "noncopy"):
                self.assertIsNotNone(reasons[name], name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + """
fn main() {
    for n in 0..=4 {
        println!("{}", observe(&[7, 9, 0, 3][..n]));
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            assertions = [
                f"    assert observe(xs[0..{n}]) == {result}u64"
                for n, result in enumerate(rows)
            ]
            test = port / "slice_test.blood"
            test.write_text('namespace baport\ntest "repeated lookahead" {\n'
                            '    let xs: Vec<u8> = [7, 9, 0, 3]\n'
                            + "\n".join(assertions) + "\n}\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True, env=env)
            runtime = subprocess.run(
                ["blood", "test", "--engine", "native", test.name],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = runtime.stdout + runtime.stderr
            self.assertEqual(runtime.returncode, 0, output)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)
