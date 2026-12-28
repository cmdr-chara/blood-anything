import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"
BLOOD = shutil.which("blood")
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

ORACLE = r'''
use itertools::PeekingNext;
fn main() {
    let mut calls = 0;
    let mut hit = vec![1u64, 2, 3].into_iter();
    let hit_out = hit.peeking_next(|x| { calls += 1; *x == 1 });
    let hit_next = hit.next();
    println!("hit:{hit_out:?}:{hit_next:?}:{calls}");

    let mut miss = vec![4u64, 5].into_iter();
    let miss_out = miss.peeking_next(|x| { calls += 1; *x == 9 });
    let miss_next = miss.next();
    println!("miss:{miss_out:?}:{miss_next:?}:{calls}");

    let mut empty = Vec::<u64>::new().into_iter();
    let empty_out = empty.peeking_next(|x| { calls += 1; *x == 0 });
    println!("empty:{empty_out:?}:{calls}");
}
'''


def installed():
    return BLOOD is not None and shutil.which("rustup") is not None


def run_native_and_check(port: Path):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    for db in (port / "test-db", port / "check-db"):
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "--db", port / "test-db", "test", "--engine", "native"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "--db", port / "check-db", "check", "--json", "--all-errors"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecIntoIterPeekingNext(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_vec_into_iter_peeking_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="vec-peek-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(
                oracle_run.stdout.strip(),
                "hit:Some(1):Some(2):1\nmiss:None:Some(4):2\nempty:None:2",
            )

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::vec::IntoIter<T> as peeking_take_while::PeekingNext>::peeking_next"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn std__vec__IntoIter_T__peeking_next<T: Copy>", text)

            test = port / "vec_peeking_next_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "vec into_iter peeking_next direct generic" {
    let hit: Vec<u64> = [1, 2, 3]
    assert std__vec__IntoIter_T__peeking_next<u64>(mut hit, { (x: u64) -> bool => x == 1 }) == Option<u64>.Some(1)
    assert hit.len() == 2
    assert hit[0] == 2

    let miss: Vec<u64> = [4, 5]
    assert std__vec__IntoIter_T__peeking_next<u64>(mut miss, { (x: u64) -> bool => x == 9 }) == Option<u64>.None
    assert miss.len() == 2
    assert miss[0] == 4

    let calls: u64 = 0
    let empty: Vec<u64> = []
    assert std__vec__IntoIter_T__peeking_next<u64>(mut empty, { (x: u64) -> bool => {
        calls += 1
        x == 0
    } }) == Option<u64>.None
    assert calls == 0
}
'''
            )
            native, check = run_native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative_port = root / "negative-port"
            shutil.copytree(port, negative_port, ignore=shutil.ignore_patterns("test-db", "check-db"))
            negative = negative_port / "vec_peeking_next_negative.blood"
            negative.write_text(
                "namespace baport\n"
                + r'''
test "affine vec items stay conservative" {
    let it: Vec<Vec<u8>> = [[1u8]]
    assert std__vec__IntoIter_T__peeking_next<Vec<u8>>(mut it, { (x: Vec<u8>) -> bool => true }) == Option<Vec<u8>>.None
}
'''
            )
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            bad = subprocess.run(
                ["blood", "--db", negative_port / "negative-db", "check", "--json", "--all-errors"],
                cwd=negative_port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(bad.returncode, 0, bad.stdout + bad.stderr)
            self.assertNotEqual(json.loads(bad.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
