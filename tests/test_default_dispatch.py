import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = """
pub trait Counter {
    fn read(&self) -> i32;
    fn add(&mut self, n: i32);
    fn score(&self, n: i32) -> i32 { self.read() + n }
    fn update(&mut self, n: i32) -> Result<i32, i32> {
        self.add(n);
        if n < 0 { Err(self.read()) } else { Ok(self.score(n)) }
    }
}
pub struct A(pub i32);
pub struct B(pub i32);
impl Counter for A {
    fn read(&self) -> i32 { self.0 }
    fn add(&mut self, n: i32) { self.0 += n; }
    fn score(&self, n: i32) -> i32 { self.0 - n }
}
impl Counter for B {
    fn read(&self) -> i32 { self.0 + 50 }
    fn add(&mut self, n: i32) { self.0 -= n; }
    fn update(&mut self, n: i32) -> Result<i32, i32> { self.add(n); Ok(self.0) }
}
pub fn invoke(x: &dyn Counter, n: i32) -> i32 { x.score(n) }
pub fn change(x: &mut dyn Counter, n: i32) -> i32 {
    match x.update(n) { Ok(v) => v, Err(v) => v + 100 }
}
pub fn early(x: &mut dyn Counter, n: i32) -> i32 {
    match x.update(if n < 0 { return 5; } else { n }) { Ok(v) => v, Err(v) => v }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class DefaultDispatch(unittest.TestCase):
    def command(self, *cmd, cwd):
        result = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def translate(self, root, source):
        (root / "case.rs").write_text(source)
        self.command(sys.executable, SKILL / "scripts/ba.py", "translate",
                     "--rustc", "case.rs", "port", cwd=root)
        self.command("blood", "check", cwd=root / "port")
        return (root / "port/port.blood").read_text()

    def test_inherited_and_overridden_methods(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            code = self.translate(root, SOURCE)
            self.assertIn("impl BaTrait_Counter for A", code)
            self.assertIn("impl BaTrait_Counter for B", code)
            (root / "oracle.rs").write_text(SOURCE + """
fn main() {
    for n in [-5, 0, 13] {
        let mut a = A(8);
        let mut b = B(21);
        println!("{} {} {} {} {} {} {} {}", n, b.score(n), invoke(&a, n), invoke(&b, n),
                 change(&mut a, n), change(&mut b, n), invoke(&a, n), invoke(&b, n));
    }
}
""")
            self.command("rustc", "+" + TOOLCHAIN, "oracle.rs", cwd=root)
            expected = self.command(root / "oracle", cwd=root)
            checks = "namespace baport\n"
            for line in expected.splitlines():
                n, direct, a, b, changed_a, changed_b, after_a, after_b = line.split()
                checks += f"""
test "dispatch {n}" {{
    let a = DynCounter.AsA(A {{ field0: 8 }})
    let b = DynCounter.AsB(B {{ field0: 21 }})
    assert score<B>(B {{ field0: 21 }}, {n}) == {direct}
    assert invoke(a, {n}) == {a}
    assert invoke(b, {n}) == {b}
    assert change(mut a, {n}) == {changed_a}
    assert change(mut b, {n}) == {changed_b}
    assert invoke(a, {n}) == {after_a}
    assert invoke(b, {n}) == {after_b}
}}
"""
            (root / "port/dispatch_test.blood").write_text(checks)
            self.assertIn("passed=3", self.command("blood", "test", cwd=root / "port"))

    def test_argument_may_exit_before_writeback(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.translate(root, SOURCE)
            report = json.loads((root / "port/translation.json").read_text())
            early = next(item for item in report["functions"] if item["name"] == "early")
            self.assertEqual(early["todo"], "mutable default dispatch expression")
