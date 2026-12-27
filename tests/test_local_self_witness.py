import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
pub trait Construct: Sized {
    fn init(x: &u32) -> Self;
    fn offset(&self) -> u32;
}

#[derive(Clone, Copy)]
pub struct Left;
impl Construct for Left {
    fn init(_: &u32) -> Self { Self }
    fn offset(&self) -> u32 { 7 }
}
#[derive(Clone, Copy)]
pub struct Right;
impl Construct for Right {
    fn init(x: &u32) -> Self { assert!(*x < 100); Self }
    fn offset(&self) -> u32 { 31 }
}
pub fn evaluate<C: Construct + Copy>(x: u32) -> u32 {
    C::init(&x).offset() + x
}
pub fn run(x: u32) -> u32 {
    let mut state = x;
    let first = evaluate::<Left>({ state += 1; state });
    first + evaluate::<Right>({ state *= 2; state })
}
pub struct Watched;
impl Drop for Watched { fn drop(&mut self) { println!("drop"); } }
impl Watched { pub fn new() -> Self { Self } }
pub struct Tuple(pub u32);
impl Tuple { pub fn ctor() -> fn(u32) -> Self { Self } }
"""

ORACLE = r"""
fn main() {
    for x in [0, 1, 12, 48] {
        println!("{} {} {} {} {} {}", x, Left::init(&x).offset(), Right::init(&x).offset(),
                 evaluate::<Left>(x), evaluate::<Right>(x), run(x));
    }
    assert!(std::panic::catch_unwind(|| run(49)).is_err());
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnitSelfWitness(unittest.TestCase):
    def test_unit_self_in_manual_impls(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("Left_init", "Right_init", "evaluate", "evaluate__Left",
                         "evaluate__Right", "run"):
                self.assertIsNone(todos[name], name)
            self.assertTrue(todos["Watched_new"])
            self.assertTrue(todos["Tuple_ctor"])

            (root / "oracle.rs").write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rust = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True,
            )
            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 4)
            with (port / "unit_test.blood").open("w") as out:
                out.write('namespace baport\ntest "dispatch" {\n')
                for sample in samples:
                    x, left, right, a, b, run = sample.split()
                    for name, offset, result in [("Left", left, a), ("Right", right, b)]:
                        out.write(f"    assert {name}_offset({name}_init({x})) == {offset}u32\n")
                        out.write(f"    assert evaluate<{name}>({x}) == {result}u32\n")
                        out.write(f"    assert evaluate__{name}({x}) == {result}u32\n")
                    out.write(f"    assert run({x}) == {run}u32\n")
                out.write('}\ntest "rejected" {\n    let result = run(49)\n}\n')

            for case in ("dispatch", "rejected"):
                result = subprocess.run(
                    ["blood", "test", case, "--engine", "native", "--db", root / "db"], cwd=port,
                    env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                if case == "dispatch":
                    self.assertEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=1 failed=0", output, output)
                else:
                    self.assertNotEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=0 failed=1", output, output)
                    self.assertIn("blood trap: assertion_failed", output, output)
