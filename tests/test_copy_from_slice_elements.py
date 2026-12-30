"""Element semantics of copy_from_slice for Copy data."""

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
#[derive(Copy, Clone, Debug)]
pub struct Pair(pub u64, pub u64);

pub struct CustomClone(pub u64);
impl Copy for CustomClone {}
impl Clone for CustomClone {
    fn clone(&self) -> Self { CustomClone(self.0 + 1) }
}

pub fn copy_generic<T: Copy>(from: &[T], to: &mut [T]) {
    to.copy_from_slice(from)
}

pub fn copy_subslice<T: Copy>(from: &[T], to: &mut [T]) {
    to[1..3].copy_from_slice(from)
}

pub fn copy_pair(from: &[Pair], to: &mut [Pair]) {
    to.copy_from_slice(from)
}

pub fn copy_generic_caller(x: u64) -> u64 {
    let from = [x, x + 1];
    let mut to = [0u64; 2];
    copy_generic(&from, &mut to);
    to[0] + to[1]
}

pub fn copy_rows_generic<T: Copy + Default>(input: &[T], stride: usize, rows: usize) -> Vec<T> {
    let mut out = vec![T::default(); rows * stride];
    for dst in out.chunks_exact_mut(stride) {
        dst.copy_from_slice(&input[..stride]);
    }
    out
}

pub fn copy_rows_caller(x: u64) -> Vec<u64> {
    copy_rows_generic(&[x, x + 1], 2, 3)
}

pub fn copy_custom(from: &[CustomClone], to: &mut [CustomClone]) {
    to.copy_from_slice(from)
}

fn replace_then_fail(from: &[u64], to: &mut [u64]) -> Option<u64> {
    to.copy_from_slice(from);
    None
}

pub fn try_replace(from: &[u64], to: &mut [u64]) -> Option<u64> {
    let value = replace_then_fail(from, to)?;
    Some(value)
}

pub fn replace_on_return(from: &[u64], to: &mut [u64]) -> u64 {
    return { to.copy_from_slice(from); to[0] };
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CopyFromSliceElements(unittest.TestCase):
    def test_copy_elements_match_rust_and_custom_clone_stays_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            oracle = root / "oracle.rs"
            oracle.write_text('''include!("probe.rs");
fn main() {
    let mut to = [0u64, 0, 0];
    copy_generic(&[7u64, 8, 9], &mut to);
    println!("generic={:?}", to);
    let mismatch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        copy_generic(&[1u64], &mut to);
    }));
    assert!(mismatch.is_err());
    assert_eq!(to, [7u64, 8, 9]);
    let mut sub = [1u64, 0, 0, 4];
    copy_subslice(&[8u64, 9], &mut sub);
    println!("sub={:?}", sub);
    let mut pairs = [Pair(0, 0), Pair(0, 0)];
    copy_pair(&[Pair(3, 4), Pair(5, 6)], &mut pairs);
    println!("pair={:?}", pairs);
    println!("caller={:?}", copy_generic_caller(3));
    println!("directrows={:?}", copy_rows_generic(&[7u64, 8], 2, 3));
    println!("rows={:?}", copy_rows_caller(3));
    let mut failed = [0u64, 0];
    let result = try_replace(&[11, 12], &mut failed);
    println!("failed={:?}", failed);
    println!("result={:?}", result);
    let mut returned = [0u64, 0];
    let value = replace_on_return(&[13, 14], &mut returned);
    println!("returned={:?}", returned);
    println!("value={:?}", value);
}
''')
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stderr)
            rows = {}
            for line in oracle_run.stdout.splitlines():
                name, value = line.split("=", 1)
                rows[name] = value.strip()

            port = root / "port"
            translated = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "copy_generic",
                "copy_subslice",
                "copy_pair",
                "copy_generic_caller",
                "copy_rows_generic",
                "copy_rows_caller",
                "try_replace",
                "replace_on_return",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["copy_custom"]["todo"], "copy_from_slice element")

            generic = rows["generic"].strip("[]").split(", ")
            sub = rows["sub"].strip("[]").split(", ")
            failed = rows["failed"].strip("[]").split(", ")
            returned = rows["returned"].strip("[]").split(", ")
            pair_parts = rows["pair"].replace("Pair(", "").replace(")", "").strip("[]").split(", ")
            direct_row_parts = rows["directrows"].strip("[]").split(", ")
            row_parts = rows["rows"].strip("[]").split(", ")
            test = f'''namespace baport

impl BaTrait_std_default_Default for u64 {{
    fn default() -> u64 {{ 0u64 }}
}}

test "copy_from_slice Copy elements match Rust" {{
    let direct = [0u64, 0u64, 0u64]
    copy_generic<u64>([7u64, 8u64, 9u64], mut direct)
    assert direct == [{generic[0]}u64, {generic[1]}u64, {generic[2]}u64]
    let partial = [1u64, 0u64, 0u64, 4u64]
    copy_subslice<u64>([8u64, 9u64], mut partial)
    assert partial == [{sub[0]}u64, {sub[1]}u64, {sub[2]}u64, {sub[3]}u64]
    let pairs = [Pair {{ field0: 0u64, field1: 0u64 }}, Pair {{ field0: 0u64, field1: 0u64 }}]
    copy_pair([Pair {{ field0: 3u64, field1: 4u64 }}, Pair {{ field0: 5u64, field1: 6u64 }}], mut pairs)
    assert pairs[0].field0 == {pair_parts[0]}u64
    assert pairs[0].field1 == {pair_parts[1]}u64
    assert pairs[1].field0 == {pair_parts[2]}u64
    assert pairs[1].field1 == {pair_parts[3]}u64
    assert copy_generic_caller(3u64) == {rows['caller']}u64
    let specialized = [0u64, 0u64]
    copy_generic__u64([15u64, 16u64], mut specialized)
    assert specialized == [15u64, 16u64]
    let direct_rows = copy_rows_generic<u64>([7u64, 8u64], 2u64, 3u64)
    assert direct_rows.len() == {len(direct_row_parts)}u64
    assert direct_rows == [{", ".join(value + "u64" for value in direct_row_parts)}]
    let specialized_rows = copy_rows_generic__u64([7u64, 8u64], 2u64, 3u64)
    assert specialized_rows == direct_rows
    let rows = copy_rows_caller(3u64)
    assert rows.len() == {len(row_parts)}u64
    assert rows == [{", ".join(value + "u64" for value in row_parts)}]
    let failing = [0u64, 0u64]
    let result: Option<u64> = try_replace([11u64, 12u64], mut failing)
    assert failing == [{failed[0]}u64, {failed[1]}u64]
    assert result == Option<u64>.None
    let returned = [0u64, 0u64]
    assert replace_on_return([13u64, 14u64], mut returned) == {rows['value']}u64
    assert returned == [{returned[0]}u64, {returned[1]}u64]
}}
'''
            (port / "copy_elements_test.blood").write_text(test)
            (port / "unequal_test.blood").write_text("""namespace baport
test "mismatched source length" {
    let target = [7u64, 8u64, 9u64]
    copy_generic<u64>([1u64], mut target)
}
""")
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
                ["blood", "test", "copy_elements_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            mismatch = subprocess.run(
                ["blood", "test", "unequal_test.blood", "--engine", "native", "--db", root / "unequal.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = mismatch.stdout + mismatch.stderr
            self.assertNotEqual(mismatch.returncode, 0, output)
            self.assertIn("blood trap: assertion_failed in baport:baport.copy_generic", output)
            self.assertIn("picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
