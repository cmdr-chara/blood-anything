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
pub fn reset_generic<T: Copy>(acc: &mut [T], out: &mut [T], zero: T) {
    for (a, p) in acc.iter_mut().zip(out.iter_mut()) {
        *p = *a;
        *a = zero;
    }
}
pub fn reset_concrete(acc: &mut [u8], out: &mut [u8]) {
    reset_generic(acc, out, 9);
}
pub fn inverted(acc: &mut [u8], out: &mut [u8]) {
    for (p, a) in out.iter_mut().zip(acc.iter_mut()) {
        *p = *a;
        *a = 7;
    }
}
pub fn taken(acc: &mut [u8], out: &mut [u8]) {
    for (a, p) in acc.iter_mut().zip(out.iter_mut()).take(1) {
        *p = *a;
        *a = 4;
    }
}
pub fn computed_partial(acc: &mut [u8], out: &mut [u8]) {
    for (a, p) in acc[1..].iter_mut().zip(out.iter_mut()) {
        *p = *a;
        *a = 3;
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class DualMutableZip(unittest.TestCase):
    def test_write_through_both_sides_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let mut acc = [1u8, 2, 3];
    let mut out = [8u8, 8];
    reset_generic(&mut acc, &mut out, 9);
    println!("generic_acc={:?} generic_out={:?}", acc, out);
    let mut acc = [1u8, 2, 3];
    let mut out = [8u8, 8];
    reset_concrete(&mut acc, &mut out);
    println!("concrete_acc={:?} concrete_out={:?}", acc, out);
    let mut acc = [5u8, 6];
    let mut out = [8u8, 8, 8];
    inverted(&mut acc, &mut out);
    println!("inverted_acc={:?} inverted_out={:?}", acc, out);
    let mut acc = [3u8, 2];
    let mut out = [8u8, 8];
    taken(&mut acc, &mut out);
    println!("taken_acc={:?} taken_out={:?}", acc, out);
    let mut acc = [1u8, 2, 3];
    let mut out = [8u8, 8];
    computed_partial(&mut acc, &mut out);
    println!("partial_acc={:?} partial_out={:?}", acc, out);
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
            oracle = {}
            for part in run.stdout.replace(", ", ",").split():
                key, value = part.split("=", 1)
                oracle[key] = value

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["reset_generic", "reset_concrete", "inverted", "taken", "computed_partial"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("pub fn reset_generic__u8", (port / "port.blood").read_text())

            def blood_array(name):
                return "[" + ", ".join(x.strip() + "u8" for x in oracle[name].strip("[]").split(",")) + "]"

            (port / "dual_zip_test.blood").write_text(
                f'''namespace baport

test "dual mutable zip writes through both slices" {{
    let generic_acc = [1u8, 2u8, 3u8]
    let generic_out = [8u8, 8u8]
    reset_generic<u8>(mut generic_acc, mut generic_out, 9u8)
    assert generic_acc == {blood_array("generic_acc")}
    assert generic_out == {blood_array("generic_out")}
    let spec_acc = [1u8, 2u8, 3u8]
    let spec_out = [8u8, 8u8]
    reset_generic__u8(mut spec_acc, mut spec_out, 9u8)
    assert spec_acc == {blood_array("generic_acc")}
    assert spec_out == {blood_array("generic_out")}
    let concrete_acc = [1u8, 2u8, 3u8]
    let concrete_out = [8u8, 8u8]
    reset_concrete(mut concrete_acc, mut concrete_out)
    assert concrete_acc == {blood_array("concrete_acc")}
    assert concrete_out == {blood_array("concrete_out")}
    let inverted_acc = [5u8, 6u8]
    let inverted_out = [8u8, 8u8, 8u8]
    inverted(mut inverted_acc, mut inverted_out)
    assert inverted_acc == {blood_array("inverted_acc")}
    assert inverted_out == {blood_array("inverted_out")}
    let taken_acc = [3u8, 2u8]
    let taken_out = [8u8, 8u8]
    taken(mut taken_acc, mut taken_out)
    assert taken_acc == {blood_array("taken_acc")}
    assert taken_out == {blood_array("taken_out")}
    let partial_acc = [1u8, 2u8, 3u8]
    let partial_out = [8u8, 8u8]
    computed_partial(mut partial_acc, mut partial_out)
    assert partial_acc == {blood_array("partial_acc")}
    assert partial_out == {blood_array("partial_out")}
}}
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "dual_zip_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
