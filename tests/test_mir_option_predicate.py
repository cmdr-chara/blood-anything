import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


DEP = r"""
pub struct Store<T> { pub data: Vec<T> }
impl<T: Copy> Store<T> {
    pub fn construct(width: usize, height: usize, data: Vec<T>) -> Option<Self> {
        let len = data.len();
        if width.checked_mul(height).is_some_and(|need| need <= len) {
            Some(Self { data })
        } else {
            None
        }
    }
}
pub fn checked<T: Copy>(n: usize, d: usize) -> bool {
    n.checked_mul(n).is_some_and(|v| v / d == 2)
}
"""

APP = r"""
use dep::Store;
pub trait Cells: Copy { fn amount(&self) -> usize; }
#[derive(Clone, Copy)]
pub struct Extent(pub usize);
impl Cells for Extent { fn amount(&self) -> usize { self.0 } }
pub fn make<C: Cells>(c: C, h: usize, data: Vec<u8>) -> usize {
    match Store::construct(c.amount(), h, data) {
        Some(store) => store.data.len(),
        None => usize::MAX,
    }
}
pub fn run(w: usize, h: usize, data: Vec<u8>) -> usize {
    make(Extent(w), h, data)
}
pub fn checked(n: usize, d: usize) -> bool { dep::checked::<u8>(n, d) }
"""


ORACLE = r"""
fn main() {
    for (width, height) in [(0, 8), (1, 2), (2, 2), (3, 2), (usize::MAX, 2)] {
        let len = app::run(width, height, vec![3, 7, 8, 11]);
        println!("{width} {height} {len}");
    }
    assert!(!app::checked(usize::MAX, 0));
    assert!(app::checked(2, 2));
    assert!(std::panic::catch_unwind(|| app::checked(2, 0)).is_err());
}
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class MirOptionPredicate(unittest.TestCase):
    def test_checked_constructor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, source in [("app", APP), ("dep", DEP)]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                )
                (package / "src/lib.rs").write_text(source)
            app = root / "app"
            with (app / "Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (app / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=app, check=True, capture_output=True, text=True,
            )
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, capture_output=True)
            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 5)
            with (port / "predicate_test.blood").open("w") as out:
                out.write('namespace baport\ntest "constructor" {\n')
                for sample in samples:
                    width, height, expected = sample.split()
                    extent = f"Extent {{ field0: {width}u64 }}"
                    for call in [f"make<Extent>(move {extent}", f"make__Extent({extent}", f"run({width}u64"]:
                        out.write(f"    assert {call}, {height}u64, move [3u8,7,8,11]) == {expected}u64\n")
                out.write(f"    assert !checked({width}u64, 0)\n")
                out.write('    assert checked(2, 2)\n}\ntest "predicate panic" { let v = checked(2, 0) }\n')
            result = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(result)["ok"], result)
            for name, success in [("constructor", True), ("predicate panic", False)]:
                result = subprocess.run(
                    ["blood", "test", name, "--engine", "native", "--db", root / "db"], cwd=port,
                    env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                self.assertEqual(result.returncode == 0, success, output)
                self.assertIn(f"executed=1 passed={int(success)} failed={int(not success)}", output)
                if not success:
                    self.assertIn("blood trap:", output)
