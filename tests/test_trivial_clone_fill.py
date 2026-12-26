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

PROBE = r'''
#[derive(Clone, Copy, Debug)]
pub struct Pix(pub [u8; 3]);
#[derive(Copy)]
pub struct Manual(pub u8);
impl Clone for Manual {
    fn clone(&self) -> Self { Manual(self.0.wrapping_add(1)) }
}
pub fn fill_pix(xs: &mut [Pix], p: Pix) { xs.fill(p) }
pub fn fill_pair(xs: &mut [(u8, u16)], p: (u8, u16)) { xs.fill(p) }
pub fn fill_manual_negative(xs: &mut [Manual], p: Manual) { xs.fill(p) }
pub fn fill_generic_negative<T: Copy + Clone>(xs: &mut [T], p: T) { xs.fill(p) }
pub fn fill_string_negative(xs: &mut [String], p: String) { xs.fill(p) }
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TrivialCloneFill(unittest.TestCase):
    def test_derived_trivial_copy_matches_rust_and_manual_clone_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let mut xs = [Pix([0, 0, 0]), Pix([1, 1, 1])];
    fill_pix(&mut xs, Pix([7, 8, 9]));
    println!("pix={:?}", xs);
    let mut ps = [(0u8, 0u16), (1, 2)];
    fill_pair(&mut ps, (3, 400));
    println!("pair={:?}", ps);
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("pix=[Pix([7, 8, 9]), Pix([7, 8, 9])]", run.stdout)
            self.assertIn("pair=[(3, 400), (3, 400)]", run.stdout)

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["fill_pix"]["todo"], items["fill_pix"]["todo"])
            self.assertIsNone(items["fill_pair"]["todo"], items["fill_pair"]["todo"])
            for name in ["fill_manual_negative", "fill_generic_negative", "fill_string_negative"]:
                self.assertIsNotNone(items[name]["todo"], (name, items[name]["todo"]))

            (port / "fill_test.blood").write_text(
                '''namespace baport

test "fill trivial Clone matches Rust" {
    let xs = [Pix { field0: [0u8, 0u8, 0u8] }, Pix { field0: [1u8, 1u8, 1u8] }]
    fill_pix(mut xs, Pix { field0: [7u8, 8u8, 9u8] })
    assert xs[0].field0 == [7u8, 8u8, 9u8]
    assert xs[1].field0 == [7u8, 8u8, 9u8]
    let ps = [(0u8, 0u16), (1u8, 2u16)]
    fill_pair(mut ps, (3u8, 400u16))
    assert ps == [(3u8, 400u16), (3u8, 400u16)]
}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "fill_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
